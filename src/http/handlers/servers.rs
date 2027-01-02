use laravel::str::Uuid;
use std::collections::HashMap;
use std::net::IpAddr;

use laravel::config::Section;
use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::actions::server_pairs;
use crate::actions::server_removal::{self, LoginElsewhere};
use crate::config::sokmo::Sokmo;
use crate::http::changes::Changes;
use crate::http::handlers::projects::ProjectFilter;
use crate::http::resources::{MetricsSnapshot, ProjectRef, ServerCard, ServerReading, SiteCard};
use crate::http::server_contents::ServerLists;
use crate::models::{
    AuditLog, ConnectToken, Droplet, POSTGRES_DEFAULT, PostgresChoice, PostgresVersion, Project, Provider, Server,
    ServerDatabase, ServerPolicy, ServerRole, ServerStatus, Site, Team, User, WebServer,
};
use crate::services::remote::refused_address;
use crate::services::ssh_keys;

mod databases;
mod detail;
pub(super) mod setup;
mod tabs;

use detail::ServerDetail;
use tabs::{Open, ServerTab};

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
    #[fill(skip)]
    pub provider: String,
    #[validate(not_one_of([ServerRole::Unknown]))]
    #[serde(default)]
    pub role: ServerRole,
    #[fill(skip)]
    #[validate(not_one_of([WebServer::Unknown]))]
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

/// What people who do not manage servers read in place of the reason.
pub(super) const SETUP_REASON_HIDDEN: &str = "An owner or admin can see why.";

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

    let mut props = props! {
        postgres_versions => PostgresChoice::offered(),
        postgres_default => POSTGRES_DEFAULT,
        missing_address => crate::actions::connect::missing_address(),
        attempt => laravel::str::uuid(),
        pair_databases => server_pairs::choices(),
        pair_servers => super::server_pairs::own::choices(user.current_team_id).await?,
    };
    super::local_server::add_choice(&mut props, &user).await?;
    if !Server::in_project(user.current_team_id, None).exists().await? {
        props.insert("first_server", true);
    }
    Ok(inertia::render("Servers/Create", props))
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
            provider: Provider::choice(input.provider.clone())?,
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

        AuditLog::on_server(&user, &server, "server.create", "succeeded", None).await?;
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
    provider: Option<String>,
    #[validate(not_one_of([ServerRole::Unknown]))]
    role: Option<ServerRole>,
    #[validate(not_one_of([WebServer::Unknown]))]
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
        let mut current = Server::query().lock_for_update().find_or_fail(server.id).await?;
        if current.adding_root_key() {
            return Err(laravel::abort(423));
        }
        let status = current.known_status();
        let role = input.role.unwrap_or(current.role);
        if role != current.role && status != ServerStatus::Waiting {
            invalid!(role => "You can only change the role before setup starts.");
        }
        let web_server = input.web_server.unwrap_or(current.web_server).on(role);
        if web_server != current.web_server {
            crate::actions::site_move::check_server(current.id, "web_server").await?;
            if status != ServerStatus::Waiting {
                invalid!(web_server => "You can only pick the web server before setup starts.");
            }
        }
        let connection_changed =
            input.name != current.name || input.ip_address != current.ip_address || input.ssh_port != current.ssh_port;
        let provider_only = !connection_changed && input.provider.is_some();
        let role_only = !connection_changed && input.provider.is_none() && input.role.is_some();
        if status != ServerStatus::Waiting && !(status == ServerStatus::Ready && provider_only) {
            invalid!(server => "Setup has started. You can no longer edit this server.");
        }
        let has_droplet = Droplet::for_server(current.id).await?.is_some();
        if has_droplet
            && status == ServerStatus::Waiting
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
        if status == ServerStatus::Waiting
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
        let provider = input.provider.map(Provider::choice).transpose()?;
        current.set_provider(provider).await?;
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
            found: current.found.clone().filter(|_| current.ip_address == input.ip_address),
            ip_address: input.ip_address,
            ssh_port: input.ssh_port,
            host_key: current.host_key.clone().filter(|_| !other_machine),
            host_key_fingerprint: current.host_key_fingerprint.clone().filter(|_| !other_machine),
            host_key_trusted_at: current.host_key_trusted_at.filter(|_| !other_machine),
        })
        .await?;
        AuditLog::on_server(&user, &current, "server.update", "succeeded", None).await?;
        Ok(())
    })
    .await?;
    Ok(if server.known_status() == ServerStatus::Ready {
        redirect!(show, &server, "settings")
    } else {
        redirect!(show, &server)
    })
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

/// Asks who may see the page and which tab it is. Each tab reads its own part (`servers/`).
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut server: Server,
    Params(page): Params<ServerPage>,
    Query(question): Query<ServerQuestion>,
    config: Section<Sokmo>,
    request: Request,
) -> laravel::Result<Response> {
    if let Some(page) = super::team_switches::offer(&user, server.team_id, &request).await? {
        return Ok(page.into_response());
    }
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
    let can_manage = server.known() && user.can(ServerPolicy::provision, &server).await?;
    if page.tab == Some(ServerTab::Databases) && settled && question.add.is_some() && can_manage {
        lists.databases = true;
    }
    // An open page that asks again keeps its place: its last site may have gone a moment ago.
    let asks_again = settled && request.header("x-inertia-partial-component").is_some();
    if page.tab.is_some_and(|tab| !tab.is_there(settled, lists)) && !asks_again {
        return Ok(redirect!(show, &server).into_response());
    }
    let open = Open(settled.then(|| page.tab.unwrap_or(ServerTab::Overview)));
    server.load(Server::project).await?;
    if !can_manage {
        server.provision_error = server.provision_error.map(|_| SETUP_REASON_HIDDEN.to_owned());
    }
    head::merge(Head::new().title(open.title(&server.name)));

    // Read once, so that every part of the page speaks of the same moment.
    let latest = MetricsSnapshot::latest(server.id).await?;
    let added = ServerDatabase::on(server.id).await?;
    let programs = server.programs_with(added.as_ref());
    let mut found = props! {
        tab => open.0,
        lists,
        can_manage,
        metric_limits => server.metric_alerts.limits(config.disk_alert_percent),
        if let Some(latest) = &latest {
            reading => ServerReading::from(latest),
        }
    };
    found.extend(Box::pin(databases::props(&server, open, added, latest.as_ref(), can_manage)).await?);
    found.extend(Box::pin(tabs::reports(&user, &server, open, &programs, can_manage)).await?);
    found.extend(Box::pin(tabs::settings(&server, open, can_manage)).await?);
    found.extend(Box::pin(tabs::sites(&server, open, &request)).await?);
    found.extend(Box::pin(tabs::updates(&server, open, latest.as_ref())).await?);
    found.extend(Box::pin(tabs::overview(&server, open, latest, &request)).await?);
    let detail = Box::pin(ServerDetail::of(&user, server, open, programs, can_manage)).await?;
    found.insert("server", detail);

    Ok(inertia::render("Servers/Show", found).into_response())
}

#[laravel::input]
#[validate(authorize(ServerPolicy::delete, route))]
pub struct DeleteServer {
    pub confirmation: Option<String>,
    /// The logins on other servers that the dialog named. A page from before an update leaves them out.
    pub logins: Option<Vec<LoginElsewhere>>,
    pub installations: Option<Vec<String>>,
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
    let removed = Box::pin(server_removal::remove_confirmed(
        &user,
        &server,
        input.confirmation.as_deref(),
        input.logins.as_deref(),
        input.installations.as_deref().unwrap_or_default(),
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
