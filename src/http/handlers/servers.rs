use laravel::str::Uuid;
use std::collections::HashMap;
use std::net::IpAddr;

use laravel::config::Section;
use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::actions::database_answers::StoppedDatabase;
use crate::actions::droplets::STALLED_MINUTES;
use crate::actions::found_programs::FoundRow;
use crate::actions::server_changes::ServerInstalls;
use crate::actions::server_removal::{self, LoginElsewhere};
use crate::actions::updates::ServerUpdates;
use crate::actions::{connect, server_pairs};
use crate::config::sokmo::Sokmo;
use crate::http::changes::Changes;
use crate::http::checks::AnswerTimes;
use crate::http::daily;
use crate::http::disk::DiskOutlook;
use crate::http::handlers::backups::ServerBackups;
use crate::http::handlers::projects::ProjectFilter;
use crate::http::handlers::server_composers::ComposerOfServer;
use crate::http::handlers::server_visitors::ServerVisitors;
use crate::http::handlers::sites::site_rows;
use crate::http::outages::OutageRow;
use crate::http::resources::{
    MetricsSnapshot, MetricsWeek, ProjectRef, ServerCard, ServerMetrics, ServerReading, SiteCard, SiteState,
    response_ms, show_unchecked,
};
use crate::http::server_contents::{ServerContents, ServerLists};
use crate::http::server_logs::ServerLogs;
use crate::http::server_programs::ServerPrograms;
use crate::http::server_security::{self, SecurityReport};
use crate::http::server_tuning::TuningReport;
use crate::models::{
    AuditLog, ConnectToken, Droplet, DropletProblem, DropletState, KeptDatabase, OpenDatabaseLogin, POSTGRES_DEFAULT,
    PROVISION_STEPS, PostgresChoice, PostgresVersion, Project, Provider, Server, ServerDatabase, ServerPolicy,
    ServerProgram, ServerRole, ServerStatus, SetupStatus, Site, SshKey, StepStatus, Team, User, WebServer,
};
use crate::services::digitalocean::SCOPES;
use crate::services::remote::refused_address;
use crate::services::ssh_keys;

#[laravel::input(fills = Server)]
#[validate(authorize(ServerPolicy::create))]
pub struct NewServer {
    #[fill(skip)]
    pub project_id: Option<Uuid>,
    #[validate(required, max_length(64), regex(r"\A[a-z0-9][a-z0-9-]*\z").message("Use lowercase letters, digits and dashes, like sg-prod-1."))]
    pub name: String,
    pub ip_address: IpAddr,
    #[serde(default = "default_ssh_port")]
    #[validate(between(1, 65535))]
    pub ssh_port: i32,
    pub provider: Provider,
    #[serde(default)]
    pub role: ServerRole,
    #[fill(skip)]
    #[serde(default = "WebServer::suggested")]
    pub web_server: WebServer,
    #[fill(skip)]
    #[validate(max_length(64))]
    pub size_label: Option<String>,
    /// The PostgreSQL major version to install. Without one, [`POSTGRES_DEFAULT`].
    #[fill(skip)]
    #[validate(PostgresVersion)]
    pub postgres_version: Option<i16>,
}

fn default_ssh_port() -> i32 {
    22
}

#[derive(Serialize)]
struct ConnectionState {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    found_keys: Vec<connect::ReportedRootKey>,
    expires_at: Timestamp,
    reported: bool,
    active: bool,
    host_changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmation: Option<serde_json::Value>,
    failures: Vec<String>,
    checks: Vec<(&'static str, StepStatus)>,
}

#[derive(Serialize)]
struct RootKeyRow {
    /// Only for a key that the person saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<Uuid>,
    name: String,
    fingerprint: String,
    on_root: bool,
    signed_in: bool,
}

/// What people who do not manage servers read in place of the reason.
pub(super) const SETUP_REASON_HIDDEN: &str = "An owner or admin can see why.";

/// The droplet Sokmo creates or created for this server.
#[derive(Serialize)]
struct DropletDetail {
    state: DropletState,
    problem: Option<DropletProblem>,
    message: Option<&'static str>,
    detail: Option<String>,
    region: String,
    size: String,
    price_monthly: String,
    ip_address: Option<IpAddr>,
    tag: String,
    /// Its page at DigitalOcean, or the list of droplets.
    url: String,
    /// DigitalOcean named it, so there is one.
    created: bool,
    /// The number of the droplet at `url` that only looks like this server, so a person says what it is.
    similar: Option<i64>,
    /// It exists at DigitalOcean, or might.
    may_still_run: bool,
    /// The droplet should have reported by now.
    stalled: bool,
    /// What a new token needs, when only a new token helps.
    #[serde(skip_serializing_if = "Option::is_none")]
    scopes: Option<[&'static str; SCOPES.len()]>,
}

impl From<Droplet> for DropletDetail {
    fn from(droplet: Droplet) -> Self {
        let since = laravel::now().minus(STALLED_MINUTES.minutes()).timestamp();
        Self {
            message: droplet.problem.map(DropletProblem::message),
            tag: droplet.tag(),
            url: droplet.url(),
            created: droplet.is_named(),
            similar: droplet.similar(),
            may_still_run: droplet.may_still_run(),
            scopes: droplet.problem.filter(|problem| problem.needs_token()).map(|_| SCOPES),
            stalled: matches!(droplet.state, DropletState::Created | DropletState::Active)
                && droplet.sent_at.is_some_and(|sent| sent < since),
            state: droplet.state,
            problem: droplet.problem,
            detail: droplet.detail,
            region: droplet.region_name,
            size: droplet.size,
            price_monthly: droplet.price_monthly,
            ip_address: droplet.ip_address,
        }
    }
}

/// What ran on the server before Sokmo.
#[derive(Serialize)]
struct FoundDetail {
    programs: Vec<FoundRow>,
    /// Setup waits until somebody says what happens to them.
    asks: bool,
}

#[derive(Serialize)]
struct ServerDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<FoundDetail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    droplet: Option<DropletDetail>,
    project_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_key_choices: Option<Vec<RootKeyRow>>,
    connection: Option<ConnectionState>,
    id: Uuid,
    name: String,
    ip_address: IpAddr,
    second_ip_address: Option<IpAddr>,
    /// `null` when the panel cannot tell.
    second_ip_answers: Option<bool>,
    ssh_port: i32,
    provider: Provider,
    role: ServerRole,
    /// `null` on a server without sites.
    web_server: Option<WebServer>,
    size_label: String,
    status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    os_version: Option<String>,
    region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unreachable_since: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metrics_error: Option<String>,
    open_alerts: Vec<&'static str>,
    provision_step: i16,
    /// The database programs it has or is getting, PostgreSQL first.
    programs: Vec<ServerProgram>,
    /// The line to add to `root`'s `authorized_keys` before provisioning starts...
    #[serde(skip_serializing_if = "Option::is_none")]
    public_key: Option<String>,
    /// Whether provisioning has run at least once...
    provision_started: bool,
    /// Its setup has a place in the queue and no worker has taken it yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    setup_waits: bool,
    console_access: bool,
    /// Setup starts by itself once an owner signed in with a key.
    waits_for_sign_in: bool,
    /// An owner's key is on root and somebody signed in with it, perhaps the key of another owner.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    access_proven: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    provision_error: Option<String>,
    ssh_user: String,
    switching_agent: bool,
    agent_error: Option<String>,
    /// The sokmo-agent version the server last reported.
    agent_version: Option<String>,
    /// Why the last agent update failed.
    agent_update_error: Option<String>,
    /// Its agent speaks a newer protocol than this panel.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    agent_too_new: bool,
    tuning_error: Option<String>,
    /// The oldest agent this panel works with, such as 0.3.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_required: Option<String>,
    reboot_window: bool,
    postgres_restart_pending: bool,
    /// The pinned SSH host key's `SHA256:...` fingerprint, once Sokmo has connected...
    #[serde(skip_serializing_if = "Option::is_none")]
    host_key_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_key_trusted_at: Option<Timestamp>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct ProvisionStepRow {
    position: i16,
    label: String,
    status: StepStatus,
    /// Only while it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i32>,
    /// What the step printed. It can name programs, addresses and settings of the server, so only people
    /// who manage servers get it.
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    /// The server restarts in this step, or did.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    restarts: bool,
}

/// The sites on one server of a long list.
#[derive(Serialize)]
struct SitesOnServer {
    total: i64,
    down: i64,
}

/// How many sites each server of the team has, by its public ID. A server without any is left out.
async fn sites_by_server(team_id: u64) -> laravel::Result<HashMap<Uuid, SitesOnServer>> {
    let team_id = i64::try_from(team_id)?;
    let rows: Vec<(Uuid, i64, i64)> = db::query!(
        "SELECT h.public_id, count(*), count(*) FILTER (WHERE s.status = 'down')
         FROM sites s JOIN servers h ON h.id = s.server_id WHERE s.team_id = {team_id} GROUP BY h.public_id"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, total, down)| (id, SitesOnServer { total, down }))
        .collect())
}

/// Up to this many servers are cards that show their sites. More are a table that counts them.
const CARDS_TO: usize = 12;

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(filter): Query<ProjectFilter>,
    request: Request,
) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let project = Project::chosen(team.id, filter.project).await?;
    let project_id = project.as_ref().map(|project| project.id);
    let changes = Changes::asked_by(&request);
    let mut servers = Box::pin(ServerCard::with_marks(team.id, Server::in_project(team.id, project_id))).await?;
    head::merge(Head::new().title("Servers"));
    if servers.len() > CARDS_TO {
        for server in &mut servers {
            server.hosted = None;
        }
        return Ok(inertia::render(
            "Servers/Index",
            props! {
                project => project.as_ref().map(ProjectRef::from),
                servers,
                site_counts => sites_by_server(team.id).await?,
            },
        ));
    }
    // Every site on these servers, whichever project it is in.
    let on_servers = Site::in_project(team.id, None)
        .filter(Site::server_id.is_in(Server::in_project(team.id, project_id).select_column(Server::id)));
    let changed = changes.of(team.id, on_servers.clone()).await?;
    let sites = Box::pin(SiteCard::list(changed)).await?;
    let sites_total = if changes.is_partial() {
        on_servers.count().await?
    } else {
        sites.len() as u64
    };

    Ok(inertia::render(
        "Servers/Index",
        props! {
            project => project.as_ref().map(ProjectRef::from),
            servers, sites_total,
            site_counts => None::<()>,
            sites => changes.prop(sites),
            read_at => changes.read_at,
        },
    ))
}

pub async fn create(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(ServerPolicy::create, ()).await?;

    head::merge(Head::new().title("Add a server"));

    Ok(inertia::render(
        "Servers/Create",
        props! {
            postgres_versions => PostgresChoice::offered(),
            postgres_default => POSTGRES_DEFAULT,
            missing_address => crate::actions::connect::missing_address(),
            attempt => laravel::str::uuid(),
            pair_databases => server_pairs::choices(),
            pair_servers => super::server_pairs::own::choices(user.current_team_id).await?,
        },
    ))
}

/// Records the server with its own SSH key pair. Provisioning starts from the server page once the
/// public key is in `root`'s `authorized_keys`...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewServer>,
) -> laravel::Result<Redirect> {
    if let Some(problem) = refused_address(input.ip_address) {
        invalid!(ip_address => problem);
    }
    let project = Project::resolve(user.current_team_id, input.project_id).await?;
    let keys = ssh_keys::generate(&format!("sokmo@{}", input.name))?;
    let server = db::transaction(async |_| {
        let server = create!(Server {
            team_id: user.current_team_id,
            project_id: project.id,
            size_label: input.size_label.as_deref().unwrap_or_default(),
            ssh_private_key: &keys.private_key,
            ssh_public_key: &keys.public_key,
            web_server: input.web_server.on(input.role),
            postgres_version: input.postgres_version.unwrap_or(POSTGRES_DEFAULT),
            ..&input
        })
        .await?;

        AuditLog::user(&user, "server.create", &server.name, "succeeded", None).await?;
        Ok(server)
    })
    .await?;

    inertia::flash(
        "success",
        format!(
            "{} is on the list. Verify the host fingerprint and add Sokmo’s key to root’s authorized_keys before setup.",
            server.name
        ),
    )?;

    Ok(redirect!(show, &server))
}

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct EditServer {
    provider: Option<Provider>,
    role: Option<ServerRole>,
    web_server: Option<WebServer>,
    #[validate(required, max_length(64), regex(r"\A[a-z0-9][a-z0-9-]*\z").message("Use lowercase letters, digits and dashes."))]
    name: String,
    ip_address: IpAddr,
    #[validate(between(1, 65535))]
    ssh_port: i32,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<EditServer>,
) -> laravel::Result<Redirect> {
    laravel::db::transaction(async |_| {
        let mut current = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if current.adding_root_key() {
            return Err(laravel::abort(423));
        }
        let role = input.role.unwrap_or(current.role);
        if role != current.role && current.status != ServerStatus::Waiting {
            invalid!(role => "You can only change the role before setup starts.");
        }
        let web_server = input.web_server.unwrap_or(current.web_server).on(role);
        if web_server != current.web_server && current.status != ServerStatus::Waiting {
            invalid!(web_server => "You can only pick the web server before setup starts.");
        }
        let connection_changed =
            input.name != current.name || input.ip_address != current.ip_address || input.ssh_port != current.ssh_port;
        let provider_only = !connection_changed && input.provider.is_some();
        let role_only = !connection_changed && input.provider.is_none() && input.role.is_some();
        if current.status != ServerStatus::Waiting && !(current.status == ServerStatus::Ready && provider_only) {
            invalid!(server => "Setup has started. You can no longer edit this server.");
        }
        let has_droplet = Droplet::for_server(current.id).await?.is_some();
        if has_droplet
            && current.status == ServerStatus::Waiting
            && (input.ip_address != current.ip_address || input.ssh_port != current.ssh_port)
        {
            invalid!(ip_address => "The address comes from DigitalOcean. You can’t change it here.");
        }
        if input.ip_address.is_unspecified() && !role_only && !has_droplet {
            invalid!(ip_address => "Enter the server’s IP address.");
        }
        let other_machine = input.ip_address != current.ip_address || input.ssh_port != current.ssh_port;
        if other_machine && let Some(problem) = refused_address(input.ip_address) {
            invalid!(ip_address => problem);
        }
        // A droplet runs its command by itself, so editing must not take that command away.
        if current.status == ServerStatus::Waiting
            && !role_only
            && !has_droplet
            && let Some(mut token) = ConnectToken::for_server(current.id).await?
        {
            if provider_only {
                update!(token { detect_provider: false }).await?;
            } else if token.report.is_none() || (other_machine && !token.passed()) {
                token.delete().await?;
            } else {
                update!(token {
                    used_at: token.used_at.or_else(|| Some(laravel::now().timestamp())),
                    detect_provider: token.detect_provider && input.provider.is_none(),
                    use_hostname: token.use_hostname && input.name == current.name
                })
                .await?;
            }
        }
        update!(current {
            name: &input.name,
            role,
            web_server,
            private_ip_address: current
                .private_ip_address
                .filter(|_| current.ip_address == input.ip_address),
            // Another address can be another machine. The server names its second one again.
            second_ip_address: current
                .second_ip_address
                .filter(|_| current.ip_address == input.ip_address),
            second_ip_answers: current
                .second_ip_answers
                .filter(|_| current.ip_address == input.ip_address),
            second_ip_checked_at: current
                .second_ip_checked_at
                .filter(|_| current.ip_address == input.ip_address),
            provider: input.provider.unwrap_or(current.provider),
            found: current.found.clone().filter(|_| current.ip_address == input.ip_address),
            ip_address: input.ip_address,
            ssh_port: input.ssh_port,
            host_key: current.host_key.clone().filter(|_| !other_machine),
            host_key_fingerprint: current.host_key_fingerprint.clone().filter(|_| !other_machine),
            host_key_trusted_at: current.host_key_trusted_at.filter(|_| !other_machine),
        })
        .await?;
        AuditLog::user(&user, "server.update", &current.name, "succeeded", None).await?;
        Ok(())
    })
    .await?;
    Ok(if server.status == ServerStatus::Ready {
        redirect!(show, &server, "settings")
    } else {
        redirect!(show, &server)
    })
}

/// A part of the server page with an address of its own. The page itself is the overview.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerTab {
    #[serde(skip_deserializing)]
    Overview,
    Sites,
    Databases,
    Backups,
    Access,
    Security,
    Updates,
    Tuning,
    Logs,
    Settings,
}

#[derive(Deserialize)]
pub struct ServerPage {
    tab: Option<ServerTab>,
}

/// `?add=mysql` opens the question for it, also on a server that has no database to list yet.
#[laravel::query]
pub struct ServerQuestion {
    pub add: Option<String>,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut server: Server,
    Params(page): Params<ServerPage>,
    Query(question): Query<ServerQuestion>,
    config: Section<Sokmo>,
    request: Request,
) -> laravel::Result<Response> {
    user.authorize(ServerPolicy::view, &server).await?;
    if page.tab == Some(ServerTab::Logs) {
        user.authorize(ServerPolicy::provision, &server).await?;
    }
    // Until the server is set up and its host key is known, there is one page with one thing to do.
    let settled = server.settled();
    let mut lists = if settled {
        ServerLists::of(&server).await?
    } else {
        ServerLists::default()
    };
    let can_manage = user.can(ServerPolicy::provision, &server).await?;
    if page.tab == Some(ServerTab::Databases) && settled && question.add.is_some() && can_manage {
        lists.databases = true;
    }
    let missing = match page.tab {
        Some(ServerTab::Sites) => !lists.sites,
        Some(ServerTab::Databases) => !lists.databases,
        Some(ServerTab::Backups) => !lists.backups,
        Some(_) => !settled,
        None => false,
    };
    // An open page that asks again keeps its place: its last site may have gone a moment ago.
    let asks_again = settled && request.header("x-inertia-partial-component").is_some();
    if missing && !asks_again {
        return Ok(redirect!(show, &server).into_response());
    }
    let tab = settled.then(|| page.tab.unwrap_or(ServerTab::Overview));
    let on = |tabs: &[ServerTab]| tab.is_none_or(|tab| tabs.contains(&tab));
    server.load(Server::project).await?;

    let id = server.id;
    let sites = Site::query().filter(Site::server_id.eq(id));
    let rows = if on(&[ServerTab::Settings]) {
        server
            .provision_steps()
            .order_by(crate::models::ProvisionStep::position)
            .get()
            .await?
    } else {
        Vec::new()
    };
    let provision_started = server.status != ServerStatus::Waiting;
    let setup_waits = server.setup_waits();
    if !can_manage {
        server.provision_error = server.provision_error.map(|_| SETUP_REASON_HIDDEN.to_owned());
    }
    let steps = if !rows.is_empty() {
        rows.into_iter()
            .map(|step| ProvisionStepRow {
                position: step.position,
                label: step.label,
                // The step that failed is the first one of the retry.
                status: match step.status {
                    StepStatus::Failed if setup_waits => StepStatus::Pending,
                    status => status,
                },
                started_at: step.started_at.filter(|_| step.status == StepStatus::Running),
                duration_ms: step.duration_ms,
                output: can_manage.then_some(step.output),
                restarts: step.restarts,
            })
            .collect()
    } else {
        provision_steps(&server)
    };

    let metrics = if on(&[ServerTab::Overview]) {
        ServerMetrics::for_server(id).await?
    } else {
        None
    };
    let latest = MetricsSnapshot::latest(id).await?;
    let reading = latest.as_ref().map(ServerReading::from);
    let added = ServerDatabase::on(id).await?;
    let programs = server.programs_with(added.as_ref());
    let database_programs = if tab == Some(ServerTab::Databases) {
        Some(Box::pin(ServerPrograms::of(&server, added, latest.as_ref(), can_manage)).await?)
    } else {
        None
    };
    let snapshot = latest.filter(|_| tab == Some(ServerTab::Updates));
    let disk = if server.status == ServerStatus::Ready {
        DiskOutlook::for_server(id).await?
    } else {
        None
    };
    let stopped = StoppedDatabase::on(id).await?;
    let updates = if server.status == ServerStatus::Ready {
        Some(Box::pin(ServerUpdates::for_server(&server)).await?)
    } else {
        None
    };
    let installs = if tab == Some(ServerTab::Updates) {
        Some(Box::pin(ServerInstalls::for_server(&server)).await?)
    } else {
        None
    };

    let token = if server.status != ServerStatus::Ready {
        ConnectToken::for_server(server.id).await?
    } else {
        None
    };
    let root_key_choices: Option<Vec<RootKeyRow>> = if server.status == ServerStatus::Waiting
        && server.provision_step < 4
        && !server.console_access
        && server.ssh_user == "root"
        && !server.ip_address.is_unspecified()
        && user.can(ServerPolicy::add_root_key, &server).await?
    {
        let keys = SshKey::query()
            .filter(SshKey::user_id.eq(user.id))
            .order_by(SshKey::id)
            .get()
            .await?;
        let reported = token
            .as_ref()
            .map(|token| connect::claimable_keys(&server, token))
            .unwrap_or_default();
        // Picked on this page by this person. The other ones are among the saved keys.
        let claimed: Vec<_> = reported
            .into_iter()
            .filter(|found| server.claimed_by(user.id, &found.fingerprint))
            .filter(|found| !keys.iter().any(|key| key.fingerprint == found.fingerprint))
            .map(|found| RootKeyRow {
                id: None,
                name: found.name(&server),
                on_root: true,
                signed_in: token.as_ref().is_some_and(|token| token.signed_in(&found.fingerprint)),
                fingerprint: found.fingerprint,
            })
            .collect();
        Some(
            keys.into_iter()
                .map(|key| RootKeyRow {
                    on_root: server.has_root_key(token.as_ref(), &key.fingerprint),
                    signed_in: token.as_ref().is_some_and(|token| token.signed_in(&key.fingerprint)),
                    id: Some(key.public_id),
                    name: key.name,
                    fingerprint: key.fingerprint,
                })
                .chain(claimed)
                .collect(),
        )
    } else {
        None
    };
    let confirmation = if let Some(value) = token.as_ref().and_then(ConnectToken::question) {
        Some(if user.can(ServerPolicy::confirm_report, &server).await? {
            value
        } else {
            serde_json::json!({})
        })
    } else {
        None
    };
    let waits_for_sign_in = connect::waits_for_sign_in(&server, token.as_ref()).await?;
    let access_proven = connect::access_proven(&server, token.as_ref()).await?;
    let connection = token.map(|token| ConnectionState {
        found_keys: if root_key_choices
            .as_ref()
            .is_some_and(|keys| !keys.iter().any(|key| key.on_root))
        {
            connect::claimable_keys(&server, &token)
        } else {
            Vec::new()
        },
        expires_at: token.expires_at,
        reported: token.report.is_some(),
        confirmation,
        active: token.used_at.is_none() && token.expires_at > laravel::now().timestamp(),
        host_changed: token.report.as_ref().is_some_and(|r| r["host_changed"] == true),
        checks: token.checks(),
        failures: token.failures(),
    });
    let mut databases = Vec::new();
    let mut hosted_names = std::collections::HashSet::new();
    let keeps = server.role == ServerRole::Database;
    if on(&[ServerTab::Databases]) || (keeps && on(&[ServerTab::Overview, ServerTab::Settings])) {
        let here = if keeps {
            server.hosted_databases()
        } else {
            Site::query().filter(Site::server_id.eq(id) & Site::database_server_id.is_null() & Site::databases.exists())
        };
        let mut hosted = here
            .filter(Site::team_id.eq(server.team_id))
            .with(Site::server)
            .order_by(Site::name)
            .get()
            .await?;
        Site::load_latest_check(&mut hosted).await?;
        show_unchecked(&mut hosted).await?;
        for site in hosted {
            let name = site.database_name();
            databases.push(serde_json::json!({
                "name": name, "site_id": site.public_id, "site_name": site.name,
                "kind": site.database_program(),
                "status": site.status,
                "response_ms": response_ms(&site),
                "app_server": site.server.name, "app_server_id": site.server.public_id,
                "network": site.database_network
            }));
            hosted_names.insert(name);
        }
    }
    let kept_databases = if on(&[ServerTab::Databases]) {
        // A setup that failed can leave one, and its site is still there to use it.
        let unfinished: std::collections::HashSet<_> = Site::query()
            .filter(Site::database_server_id.eq(id) & Site::setup_status.ne(SetupStatus::Ok))
            .get()
            .await?
            .iter()
            .map(Site::database_name)
            .collect();
        let kept = KeptDatabase::query()
            .filter(KeptDatabase::server_id.eq(id))
            .order_by(KeptDatabase::id.desc())
            .get()
            .await?;
        kept.iter()
            .filter(|kept| !unfinished.contains(&kept.name))
            .map(|kept| {
                serde_json::json!({
                    "name": kept.name, "kind": kept.kind, "domain": kept.domain, "kept_at": kept.created_at,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let open_logins: Vec<_> = if on(&[ServerTab::Databases]) {
        let open = OpenDatabaseLogin::query()
            .filter(OpenDatabaseLogin::server_id.eq(id))
            .order_by(OpenDatabaseLogin::id.desc())
            .get()
            .await?;
        open.iter()
            .map(|login| serde_json::json!({ "name": login.database.name, "domain": login.domain }))
            .collect()
    } else {
        Vec::new()
    };
    let outage = if on(&[ServerTab::Overview]) {
        OutageRow::for_server(server.team_id, id).await?
    } else {
        None
    };
    // Only a server that keeps databases for others can say how large they are.
    let database_server = (keeps && !hosted_names.is_empty()).then(|| server.clone());
    let backups = if tab == Some(ServerTab::Backups) {
        Some(Box::pin(ServerBackups::of(&user, &server)).await?)
    } else {
        None
    };
    let security = if tab == Some(ServerTab::Security) {
        Some(Box::pin(SecurityReport::of(&server, can_manage)).await?)
    } else {
        None
    };
    let security_count = match &security {
        Some(report) => report.known_count(),
        None if settled => server_security::count_of(&server).await?,
        None => None,
    };
    let tuning = if tab == Some(ServerTab::Tuning) {
        Some(Box::pin(TuningReport::of(&server)).await?)
    } else {
        None
    };
    let logs = if tab == Some(ServerTab::Logs) {
        Some(ServerLogs::of(&server, &programs).await?)
    } else {
        None
    };
    // The same rows as in the list of all sites, and as there a poll gets only what changed.
    let changes = Changes::asked_by(&request);
    let rows = if tab == Some(ServerTab::Sites) {
        let here = HashMap::from([(id, server.clone())]);
        let changed = changes.of(server.team_id, sites.clone()).await?;
        let changed = changed.order_by(Site::domain).get().await?;
        let total = if changes.is_partial() {
            sites.clone().count().await?
        } else {
            changed.len() as u64
        };
        Some((site_rows(changed, &here).await?, total))
    } else {
        None
    };
    let required = if on(&[ServerTab::Access]) {
        Some(server.required_agent().await?)
    } else {
        None
    };
    // The dialog that removes the server says what stays at the provider.
    let droplet = if on(&[ServerTab::Settings]) {
        Droplet::for_server(id).await?.map(DropletDetail::from)
    } else {
        None
    };
    let visitors = if on(&[ServerTab::Settings]) {
        ServerVisitors::of(&server).await?
    } else {
        None
    };
    let logins_elsewhere = if on(&[ServerTab::Settings]) {
        server_removal::logins_elsewhere(&server).await?
    } else {
        Vec::new()
    };
    let carrier = server.clone();
    let trends = tab == Some(ServerTab::Overview) && server.role != ServerRole::Database;
    let (team_id, now) = (server.team_id, daily::local_now(&request));
    head::merge(Head::new().title(match tab {
        Some(ServerTab::Sites) => format!("Sites on {}", server.name),
        Some(ServerTab::Databases) => format!("Databases on {}", server.name),
        Some(ServerTab::Backups) => format!("Backups of {}", server.name),
        Some(ServerTab::Access) => format!("Access to {}", server.name),
        Some(ServerTab::Security) => format!("Security of {}", server.name),
        Some(ServerTab::Updates) => format!("Updates of {}", server.name),
        Some(ServerTab::Tuning) => format!("Tuning of {}", server.name),
        Some(ServerTab::Logs) => format!("Logs of {}", server.name),
        Some(ServerTab::Settings) => format!("Settings of {}", server.name),
        _ => server.name.clone(),
    }));

    Ok(inertia::render(
        "Servers/Show",
        props! {
            metric_limits => server.metric_alerts.limits(config.disk_alert_percent),
            server => ServerDetail::new(server, required, provision_started, (connection, waits_for_sign_in, access_proven), root_key_choices, droplet, programs),
            tab,
            if on(&[ServerTab::Settings]) {
                steps,
                visitors,
                logins_elsewhere,
            }
            lists,
            if let Some((rows, total)) = rows {
                sites => changes.prop(rows),
                sites_total => total,
                read_at => changes.read_at,
            } else if on(&[ServerTab::Overview]) {
                sites => inertia::lazy(async move || SiteCard::list(sites).await),
            } else {
                sites => inertia::lazy(async move || SiteState::list(sites).await),
            }
            if trends {
                answer_times => inertia::lazy(async move || AnswerTimes::of(team_id, None, Some(id)).await),
                deploys_per_day => inertia::lazy(async move || daily::deploys_per_day(team_id, None, Some(id), &now).await),
            }
            if tab == Some(ServerTab::Overview) {
                contents => inertia::lazy(async move || ServerContents::of(&carrier).await),
            }
            databases,
            if !kept_databases.is_empty() {
                kept_databases,
            }
            if !open_logins.is_empty() {
                open_logins,
            }
            if let Some(database_programs) = database_programs {
                database_programs,
            }
            if let Some(backups) = backups {
                backups,
            }
            if let Some(logs) = logs {
                logs,
            }
            if let Some(tuning) = tuning {
                tuning,
            }
            security_count,
            if let Some(security) = security {
                security,
            }
            if let Some(host) = database_server {
                database_sizes => inertia::optional(async move || {
                    let mut sizes = crate::actions::databases::sizes(&host).await.unwrap_or_default();
                    sizes.retain(|name, _| hosted_names.contains(name));
                    if let Err(error) = crate::actions::database_sizes::keep(&host, &sizes).await {
                        tracing::warn!(server_id = host.id, %error, "could not remember the sizes of the databases");
                    }
                    sizes
                }),
            }
            if let Some(metrics) = &metrics {
                metrics,
                metrics_week => inertia::optional(async move || MetricsWeek::load(id).await),
            }
            if let Some(snapshot) = &snapshot {
                snapshot,
            }
            if let Some(disk) = &disk {
                disk,
            }
            stopped,
            if let Some(updates) = &updates {
                updates,
            }
            if let Some(installs) = &installs {
                installs,
            }
            composer => inertia::lazy(async move || {
                if tab != Some(ServerTab::Updates) {
                    return Ok(None);
                }
                ComposerOfServer::load(id).await
            }),
            if let Some(reading) = &reading {
                reading,
            }
            can_manage,
            outage,
        },
    )
    .into_response())
}

/// The steps before provisioning first runs: the first `provision_step` are done, the rest wait...
fn provision_steps(server: &Server) -> Vec<ProvisionStepRow> {
    let count = if server.status == ServerStatus::Ready && server.ssh_user == "root" {
        7
    } else {
        PROVISION_STEPS.len()
    };
    let role = server.role.provisioning();
    let steps = role.steps(server.web_server.engine());
    let next = i16::from(role.progress(server.provision_step.clamp(0, 8) as u8)) + 1;
    steps[..count]
        .iter()
        .zip(1..)
        .map(|((key, label), position)| {
            let status = match server.status {
                _ if !role.needs(key) => StepStatus::Skipped,
                ServerStatus::Ready => StepStatus::Ok,
                _ if position <= server.provision_step => StepStatus::Ok,
                ServerStatus::Failed if position == next => StepStatus::Failed,
                ServerStatus::Provisioning if position == next && !server.setup_waits() => StepStatus::Running,
                _ => StepStatus::Pending,
            };

            ProvisionStepRow {
                position,
                label: (*label).to_owned(),
                status,
                started_at: None,
                duration_ms: None,
                output: None,
                restarts: false,
            }
        })
        .collect()
}

impl ServerDetail {
    fn new(
        server: Server,
        required: Option<(u64, u64, u64)>,
        provision_started: bool,
        (connection, waits_for_sign_in, access_proven): (Option<ConnectionState>, bool, bool),
        root_key_choices: Option<Vec<RootKeyRow>>,
        droplet: Option<DropletDetail>,
        programs: Vec<ServerProgram>,
    ) -> Self {
        let setup_waits = server.setup_waits();
        let agent_too_new = server.newer_agent().is_some();
        let programs_there = if server.status == ServerStatus::Ready {
            Vec::new()
        } else {
            server.found_rows()
        };
        Self {
            found: (!programs_there.is_empty()).then(|| FoundDetail {
                asks: server.needs_an_answer(),
                programs: programs_there,
            }),
            droplet,
            project_id: server.project.public_id,
            open_alerts: server.metric_alerts.open(),
            unreachable_since: server.unreachable_since(),
            metrics_error: server.unreachable_since().and(server.metrics_error),
            root_key_choices,
            connection,
            public_key: server.ssh_public_key,
            provision_started,
            setup_waits,
            console_access: server.console_access,
            waits_for_sign_in,
            access_proven,
            provision_error: server.provision_error,
            ssh_user: server.ssh_user,
            switching_agent: server.switching_agent,
            agent_too_new,
            agent_error: server.agent_error,
            agent_version: server.agent_version,
            os_version: server.os_version,
            region: server.region,
            agent_update_error: server.agent_update_error,
            tuning_error: server.tuning_error,
            reboot_window: server.reboot_window,
            postgres_restart_pending: server.postgres_restart_pending,
            agent_required: required.map(|(major, minor, patch)| format!("{major}.{minor}.{patch}")),
            host_key_fingerprint: server.host_key_fingerprint,
            host_key_trusted_at: server.host_key_trusted_at,
            id: server.public_id,
            name: server.name,
            ip_address: server.ip_address,
            second_ip_address: server.second_ip_address,
            second_ip_answers: server.second_ip_answers,
            ssh_port: server.ssh_port,
            provider: server.provider,
            role: server.role,
            web_server: server.role.can_create_site().then_some(server.web_server),
            size_label: server.size_label,
            status: server.status,
            provision_step: server.provision_step,
            programs,
            created_at: server.created_at,
        }
    }
}

#[laravel::input]
#[validate(authorize(ServerPolicy::delete, route))]
pub struct DeleteServer {
    pub confirmation: Option<String>,
    /// The logins on other servers that the dialog named. A page from before an update leaves them out.
    pub logins: Option<Vec<LoginElsewhere>>,
}

/// Takes the server off the panel: its provisioning record, metrics and SSH key go with it. The
/// machine itself is not touched, so it keeps running until it is deleted at its provider.
pub async fn destroy(
    server: Server,
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<DeleteServer>,
) -> laravel::Result<Redirect> {
    let droplet = Droplet::for_server(server.id)
        .await?
        .is_some_and(|droplet| droplet.may_still_run());
    let removed = Box::pin(server_removal::remove(
        &user,
        &server,
        input.confirmation.as_deref(),
        input.logins.as_deref(),
    ))
    .await?;
    let name = &server.name;
    let message = match removed {
        0 if droplet => format!(
            "{name} is off the panel. Its droplet is not deleted: DigitalOcean bills you until you delete it there."
        ),
        0 if server.unreachable_since().is_none() => format!(
            "{name} is off the panel. The server itself still runs: delete it at its provider if you are done with it."
        ),
        0 => format!("{name} is off the panel."),
        1 => format!("{name} and its site are off the panel."),
        sites => format!("{name} and its {sites} sites are off the panel."),
    };
    inertia::flash("success", message)?;

    Ok(redirect!(index))
}
