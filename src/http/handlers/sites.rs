use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::{Rule, Rules, invalid};
use serde::Serialize;
use serde_json::json;
use sokmo_engine::{SiteTarget, www_counterpart};

use crate::http::daily;
use crate::http::handlers::deployments::step_timeline;
use crate::http::resources::{PulseCheck, SiteDetail, pulse_strip, recent_checks, release_sha};
use crate::jobs::SetUpSite;
use crate::models::{
    AuditLog, DaemonKind, Deployment, DeploymentStatus, HealthCheck, PULSE_LENGTH, RELEASES_KEPT, Runtime, Server,
    ServerStatus, SetupStatus, Site, SitePolicy, SiteStatus, Team, Trigger, User,
};

/// The first port Sokmo hands out on a server; each new site takes the next free one...
const FIRST_PORT: i32 = 8001;
const DEPLOYMENTS_SHOWN: u64 = 20;

#[laravel::input(fills = Site)]
#[validate(authorize(SitePolicy::create), rules = Self::rules)]
pub struct NewSite {
    /// The server's public ID, as the form's select sends it.
    #[fill(skip)]
    pub server_id: Uuid,
    #[transform(lowercase)]
    #[validate(
        required,
        max_length(253),
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
            .message("Enter a domain without https:// or a path, like shop.example.com."),
        unique(Site::domain)
    )]
    pub domain: String,
    #[validate(required, max_length(200), regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z").message("Enter the repository as owner/name, like acme/shop."))]
    pub repository: String,
    #[validate(required, max_length(200), regex(r"\A[A-Za-z0-9._/-]+\z").message("Enter a branch name, like main."))]
    pub branch: String,
    #[validate(one_of([Runtime::Rust, Runtime::Go]))]
    pub runtime: Runtime,
    #[validate(required, max_length(64), regex(r"\A[A-Za-z0-9_-]+\z").message("Use letters, digits, dashes and underscores only."))]
    pub binary_name: String,
    /// The local port the app listens on. Without one, the server's next free port is taken...
    #[fill(skip)]
    #[validate(between(1024, 65535))]
    pub port: Option<i32>,
    #[fill(skip)]
    #[validate(max_length(200), regex(r"\A/[A-Za-z0-9/_.-]*\z").message("Enter a path that starts with /, like /up."))]
    pub health_path: Option<String>,
    /// Other domains that serve the same app, such as `shop.example.net`. No wildcards...
    #[serde(default)]
    #[transform(lowercase)]
    #[validate(
        max_items(20),
        distinct,
        each(
            max_length(253),
            regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
                .message("Enter each alias as a domain without https:// or a path, like shop.example.net.")
        )
    )]
    pub aliases: Vec<String>,
    /// Redirect `www.<domain>` to the domain (or the apex to a `www.` domain)...
    #[serde(default)]
    pub www_redirect: bool,
    /// How many queue worker processes run...
    #[serde(default = "one_worker")]
    #[validate(between(1, 8))]
    pub workers: i16,
    /// The queues the workers take jobs from, in priority order (`--queue=high,default`)...
    #[serde(default)]
    #[validate(
        max_items(10),
        distinct,
        each(
            max_length(64),
            regex(r"\A[A-Za-z0-9][A-Za-z0-9._-]*\z")
                .message("Use letters, digits, dots, dashes and underscores, like high or emails.")
        )
    )]
    pub queues: Vec<String>,
}

fn one_worker() -> i16 {
    1
}

/// The domains, workers and queues of a site that exists (`PUT /sites/{site}`)...
#[laravel::input(fills = Site)]
#[validate(authorize(SitePolicy::update, route))]
pub struct SiteSettings {
    #[fill(skip)]
    #[validate(between(1024, 65535))]
    pub port: Option<i32>,
    /// Other domains that serve the same app, such as `shop.example.net`. No wildcards...
    #[serde(default)]
    #[transform(lowercase)]
    #[validate(
        max_items(20),
        distinct,
        each(
            max_length(253),
            regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
                .message("Enter each alias as a domain without https:// or a path, like shop.example.net.")
        )
    )]
    pub aliases: Vec<String>,
    /// Redirect `www.<domain>` to the domain (or the apex to a `www.` domain)...
    #[serde(default)]
    pub www_redirect: bool,
    /// How many queue worker processes run...
    #[serde(default = "one_worker")]
    #[validate(between(1, 8))]
    pub workers: i16,
    /// The queues the workers take jobs from, in priority order (`--queue=high,default`)...
    #[serde(default)]
    #[validate(
        max_items(10),
        distinct,
        each(
            max_length(64),
            regex(r"\A[A-Za-z0-9][A-Za-z0-9._-]*\z")
                .message("Use letters, digits, dots, dashes and underscores, like high or emails.")
        )
    )]
    pub queues: Vec<String>,
}

impl NewSite {
    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let server_id = Server::query()
            .filter(Server::public_id.eq(self.server_id) & Server::team_id.eq(user.current_team_id))
            .value(Server::id)
            .await?
            .unwrap_or_default();

        Ok(rules
            .field(
                "server_id",
                [Rule::exists(Server::public_id).filter(Server::team_id.eq(user.current_team_id))],
            )
            .field("port", [Rule::unique(Site::port).filter(Site::server_id.eq(server_id))]))
    }
}

#[derive(Serialize)]
struct SiteRow {
    id: Uuid,
    domain: String,
    runtime: Runtime,
    server_name: String,
    status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_deploy_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_ms: Option<i32>,
    /// The last 24 health checks, oldest first.
    pulse: Vec<PulseCheck>,
}

#[derive(Serialize)]
struct ServerOption {
    id: Uuid,
    name: String,
    /// `provisioning`, `ready` or `failed`: a site on a server that is not ready waits for it...
    status: ServerStatus,
}

#[derive(Serialize)]
struct DeploymentRow {
    id: Uuid,
    sha: String,
    message: String,
    trigger: Trigger,
    actor: String,
    status: DeploymentStatus,
    cause: Option<String>,
    findings: Option<laravel::db::Json<Vec<sokmo_engine::Finding>>>,
    restored_healthy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct DaemonRow {
    kind: DaemonKind,
    unit_name: String,
    status: crate::models::DaemonStatus,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;

    let sites: Vec<SiteRow> = Site::query()
        .filter(Site::team_id.eq(team.id))
        .order_by(Site::domain)
        .with((
            Site::server,
            Site::current_release,
            Site::latest_check,
            Site::latest_deployment,
            recent_checks(),
        ))
        .get()
        .await?
        .into_iter()
        .map(|site| SiteRow {
            id: site.public_id,
            pulse: pulse_strip(&site),
            release_sha: release_sha(&site),
            last_deploy_at: site.latest_deployment.as_ref().map(|deployment| deployment.created_at),
            response_ms: site.latest_check.as_ref().and_then(|check| check.response_ms),
            domain: site.domain,
            runtime: site.runtime,
            server_name: site.server.name.clone(),
            status: site.status,
        })
        .collect();

    head::merge(Head::new().title("Sites"));

    Ok(inertia::render("Sites/Index", props! { sites }))
}

pub async fn create(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(SitePolicy::create, ()).await?;

    let servers: Vec<ServerOption> = Server::query()
        .filter(Server::team_id.eq(user.current_team_id))
        .order_by(Server::name)
        .get()
        .await?
        .into_iter()
        .map(|server| ServerOption {
            id: server.public_id,
            name: server.name,
            status: server.status,
        })
        .collect();

    head::merge(Head::new().title("New site"));

    Ok(inertia::render("Sites/Create", props! { servers }))
}

/// Records the site and its three units, then queues the setup that puts them, the Caddy block,
/// the timer and the database on the server...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewSite>,
) -> laravel::Result<Redirect> {
    let (site, server) = db::transaction(async |_| {
        // Lock the server row so two new sites cannot take the same port...
        let server = Server::query()
            .filter(Server::public_id.eq(input.server_id) & Server::team_id.eq(user.current_team_id))
            .lock_for_update()
            .first_or_fail()
            .await?;

        if server.status == ServerStatus::Waiting {
            invalid!(server_id => "This server is waiting for its key. Start setup first.");
        }
        if server.switching_agent {
            invalid!(server_id => "Wait for the server to finish switching to the agent.");
        }
        // The slug names the site's directory, units and database on the server, so two sites of a
        // server must not share one (`a-b.com` and `a.b.com` would).
        let slug = SiteTarget::slug_for_domain(&input.domain);
        let taken = Site::query()
            .filter(Site::server_id.eq(server.id))
            .pluck(Site::domain)
            .await?
            .iter()
            .any(|domain| SiteTarget::slug_for_domain(domain) == slug);
        if taken {
            invalid!(domain => "Another site on this server uses the same name on disk. Pick a different domain.");
        }
        check_hostnames(
            None,
            server.id,
            user.current_team_id,
            &input.domain,
            &input.aliases,
            input.www_redirect,
        )
        .await?;

        let port = match input.port {
            Some(port) => port,
            None => next_free_port(server.id).await?,
        };

        check_port(port)?;

        let site = create!(Site {
            team_id: user.current_team_id,
            server_id: server.id,
            port,
            health_path: input.health_path.as_deref().unwrap_or("/up"),
            ..&input
        })
        .await?;

        for kind in DaemonKind::ALL {
            create!(site.daemons() { kind, unit_name: kind.unit_name(&site.slug()) }).await?;
        }

        // Dispatched inside the transaction, it is pushed once the site is committed.
        SetUpSite { site: site.clone() }.dispatch().await?;

        Ok((site, server))
    })
    .await?;

    AuditLog::user(
        &user,
        "site.create",
        &site.domain,
        "succeeded",
        Some(json!({ "runtime": site.runtime })),
    )
    .await?;

    // A site on a server that is still provisioning is set up when provisioning ends.
    let message = if server.status == ServerStatus::Ready {
        format!(
            "Setting up services, Caddy, the scheduler and a database for {}.",
            site.domain
        )
    } else {
        format!(
            "{} is saved. It will be set up once {} is ready.",
            site.domain, server.name
        )
    };
    inertia::flash("success", message)?;

    Ok(redirect!(show, &site))
}

pub async fn show(Authenticated(user): Authenticated<User>, mut site: Site) -> laravel::Result<Page> {
    user.authorize(SitePolicy::view, &site).await?;

    site.load(SiteDetail::relations()).await?;

    let recent = site
        .deployments()
        .with(Deployment::release)
        .order_by(Deployment::created_at.desc())
        .order_by(Deployment::id.desc())
        .limit(DEPLOYMENTS_SHOWN)
        .get()
        .await?;
    let latest_steps = match recent.first() {
        Some(latest) => step_timeline(latest).await?,
        None => Vec::new(),
    };
    let deployments: Vec<DeploymentRow> = recent.into_iter().map(DeploymentRow::from).collect();
    let daemons: Vec<DaemonRow> = site
        .daemons()
        .order_by(crate::models::Daemon::id)
        .get()
        .await?
        .into_iter()
        .map(|daemon| DaemonRow {
            kind: daemon.kind,
            unit_name: daemon.unit_name,
            status: daemon.status,
        })
        .collect();
    let pulse: Vec<PulseCheck> = site
        .health_checks()
        .order_by(HealthCheck::checked_at.desc())
        .order_by(HealthCheck::id.desc())
        .limit(PULSE_LENGTH)
        .get()
        .await?
        .iter()
        .rev()
        .map(PulseCheck::from)
        .collect();
    let rollback_target = crate::actions::deployments::rollback_target(&site).await?.map(|r| {
        serde_json::json!({
            "release_id": r.id, "sha":r.sha, "message":r.message, "live_id":site.current_release_id
        })
    });
    let releases_kept = site.releases().count().await?.min(RELEASES_KEPT);
    let uptime_days = daily::uptime_days(site.id).await?;
    let can_manage = user.can(SitePolicy::update, &site).await?;
    let can_deploy = user.can(SitePolicy::deploy, &site).await?;
    let ssh_access = crate::http::handlers::site_ssh_keys::SshAccess::load(&site, can_manage).await?;

    head::merge(Head::new().title(&site.domain));

    Ok(inertia::render(
        "Sites/Show",
        props! {
            site => SiteDetail::from(&site),
            deployments,
            daemons,
            pulse,
            releases_kept,
            rollback_target,
            can_manage,
            can_deploy,
            uptime_days,
            latest_steps,
            ssh_access,
        },
    ))
}

/// Saves the site's aliases, www redirect, workers and queues, then queues the setup again so the
/// server's Caddy block and worker units follow...
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    Valid(input): Valid<SiteSettings>,
) -> laravel::Result<Redirect> {
    check_hostnames(
        Some(site.id),
        site.server_id,
        site.team_id,
        &site.domain,
        &input.aliases,
        input.www_redirect,
    )
    .await?;

    db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if server.switching_agent {
            invalid!(domain => "Wait for the server to finish switching to the agent.");
        }
        let port = input.port.unwrap_or(site.port);
        check_port(port)?;
        if Site::query()
            .filter(Site::server_id.eq(server.id) & Site::id.ne(site.id) & Site::port.eq(port))
            .exists()
            .await?
        {
            invalid!(port => "Another site on this server uses this port. Pick another.");
        }
        update!(site { port, ..&input }).await?;
        Ok(())
    })
    .await?;
    if site.setup_status != SetupStatus::Pending {
        SetUpSite { site: site.clone() }.dispatch().await?;
    }

    AuditLog::user(
        &user,
        "site.update",
        &site.domain,
        "succeeded",
        Some(json!({
            "port": site.port,
            "aliases": input.aliases,
            "www_redirect": input.www_redirect,
            "workers": input.workers,
            "queues": input.queues,
        })),
    )
    .await?;
    inertia::flash(
        "success",
        format!("Saved. Updating {} on its server: Caddy and the workers.", site.domain),
    )?;

    Ok(redirect!(show, &site))
}

/// Refuses host names a site cannot have: an alias that repeats the domain or the `www` redirect,
/// a redirect with no valid counterpart, or a name another site already answers on, on the same
/// server (Caddy would refuse two blocks for it) or in the same team.
async fn check_hostnames(
    site_id: Option<u64>,
    server_id: u64,
    team_id: u64,
    domain: &str,
    aliases: &[String],
    www_redirect: bool,
) -> laravel::Result<()> {
    if let Some(index) = aliases.iter().position(|alias| alias == domain) {
        invalid!(format!("aliases.{index}") => "This is the site's own domain.");
    }
    let redirect = www_redirect.then(|| www_counterpart(domain));
    if let Some(from) = &redirect {
        if sokmo_engine::target::validate_domain(from).is_err() {
            invalid!(www_redirect => format!("{domain} has no www counterpart to redirect."));
        }
        if aliases.contains(from) {
            invalid!(www_redirect => format!("{from} is an alias, so it cannot also redirect."));
        }
    }

    let mut others = Site::query().filter(Site::server_id.eq(server_id) | Site::team_id.eq(team_id));
    if let Some(id) = site_id {
        others = others.filter(Site::id.ne(id));
    }
    let used: Vec<String> = others.get().await?.iter().flat_map(Site::hostnames).collect();

    if site_id.is_none() && used.iter().any(|name| name == domain) {
        invalid!(domain => "Another site already answers on this domain.");
    }
    if let Some(index) = aliases.iter().position(|alias| used.contains(alias)) {
        invalid!(format!("aliases.{index}") => "Another site already answers on this domain.");
    }
    if let Some(from) = redirect.filter(|from| used.contains(from)) {
        invalid!(www_redirect => format!("Another site already answers on {from}."));
    }

    Ok(())
}

fn check_port(port: i32) -> laravel::Result<()> {
    let Ok(port) = u16::try_from(port) else {
        invalid!(port => "Pick a port between 1024 and 65535.");
    };
    if let Err(error) = sokmo_engine::agent::validate_port(port) {
        invalid!(port => format!("{error}. Pick another port."));
    }
    Ok(())
}

async fn next_free_port(server_id: u64) -> laravel::Result<i32> {
    let highest: Option<i32> = Site::query()
        .filter(Site::server_id.eq(server_id))
        .max(Site::port)
        .await?;

    let next = highest.map_or(FIRST_PORT, |highest| highest.max(FIRST_PORT - 1) + 1);

    Ok(next)
}

impl From<Deployment> for DeploymentRow {
    fn from(deployment: Deployment) -> Self {
        Self {
            id: deployment.public_id,
            duration_ms: deployment.duration_ms(),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.clone(),
            trigger: deployment.trigger,
            actor: deployment.actor,
            status: deployment.status,
            cause: deployment.cause,
            findings: deployment.findings,
            restored_healthy: deployment.restored_healthy,
            created_at: deployment.created_at,
        }
    }
}
