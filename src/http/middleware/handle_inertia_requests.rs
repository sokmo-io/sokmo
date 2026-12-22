use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::actions::panel_updates;
use crate::http::resources::release_sha;
use crate::models::{PanelUpdate, Project, Runtime, Server, ServerStatus, Site, SiteStatus, Team, TeamRole, User};
use crate::support::first_run::FirstRun;
use crate::support::status::{FleetCounts, Overall};

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;

        let Some(user) = user else {
            return Ok(props! {
                request_id => request.id(),
                auth => Auth { user: None },
                team => None::<TeamSummary>,
                teams => Vec::<TeamOption>::new(),
                fleet => Fleet { overall: Overall::Ok, counts: FleetCounts::default() },
            });
        };

        let auth = Auth {
            user: Some(UserSummary {
                id: user.id,
                name: user.name.clone(),
                email: user.email.clone(),
            }),
        };
        // `current_team_id` can point at a team the person was taken out of.
        let Some(team) = user.teams().joined().find(user.current_team_id).await? else {
            return Ok(props! {
                request_id => request.id(),
                auth,
                team => None::<TeamSummary>,
                teams => Vec::<TeamOption>::new(),
                fleet => Fleet { overall: Overall::Ok, counts: FleetCounts::default() },
            });
        };
        let team_id = team.model.id;
        let member = user.clone();
        let projects = Project::for_team(team_id).order_by(Project::name).get().await?;
        let current_project = projects
            .iter()
            .find(|p| Some(p.id) == user.current_project_id)
            .map(|p| p.public_id);
        let projects = projects
            .into_iter()
            .map(|p| serde_json::json!({"id":p.public_id,"name":p.name}))
            .collect::<Vec<_>>();

        Ok(props! {
            request_id => request.id(),
            projects, current_project,
            panel_version => env!("CARGO_PKG_VERSION"),
            panel_updating => inertia::always(PanelUpdate::active().await?.is_some()),
            panel_release => {
                let user = user.clone();
                inertia::lazy(async move || panel_updates::announced(&user).await)
            },
            auth,
            team => TeamSummary {
                id: team.model.public_id,
                name: team.model.name.clone(),
            },
            teams => inertia::lazy(async move || {
                let memberships = user.teams().joined()
                    .query(|teams| teams.order_by(Team::name).order_by(Team::id))
                    .get().await?;
                Ok::<_, laravel::Error>(memberships.into_iter().map(|membership| TeamOption {
                    id: membership.model.public_id,
                    name: membership.model.name,
                    role: membership.join.role,
                }).collect::<Vec<_>>())
            }),
            fleet => inertia::lazy(async move || {
                let counts = FleetCounts::for_team(team_id).await?;
                let overall = counts.overall(team_id).await?;
                Ok::<_, laravel::Error>(Fleet { overall, counts })
            }),
            first_run => inertia::lazy(async move || FirstRun::for_member(&member, &team.join).await),
            palette => inertia::lazy(async move || Palette::for_team(team_id).await),
        })
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}

#[derive(Serialize)]
struct Auth {
    user: Option<UserSummary>,
}

#[derive(Serialize)]
struct UserSummary {
    id: u64,
    name: String,
    email: String,
}

#[derive(Serialize)]
struct TeamSummary {
    id: Uuid,
    name: String,
}

/// A team the user belongs to, for the team switcher.
#[derive(Serialize)]
struct TeamOption {
    id: Uuid,
    name: String,
    role: TeamRole,
}

/// The fleet at a glance, for the header dot, the sidebar and the overview headline. `overall`
/// is worked out from `counts`, so the two never disagree.
#[derive(Serialize)]
struct Fleet {
    overall: Overall,
    counts: FleetCounts,
}

/// What the Cmd+K palette can jump to: the current team's sites and servers...
#[derive(Serialize)]
struct Palette {
    sites: Vec<PaletteSite>,
    servers: Vec<PaletteServer>,
}

#[derive(Serialize)]
struct PaletteSite {
    project_id: Uuid,
    id: Uuid,
    name: String,
    domain: String,
    runtime: Runtime,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
    status: SiteStatus,
    server_name: String,
    release_sha: Option<String>,
}

#[derive(Serialize)]
struct PaletteServer {
    id: Uuid,
    name: String,
    status: ServerStatus,
    ip_address: String,
    ssh_port: i32,
}

impl Palette {
    async fn for_team(team_id: u64) -> laravel::Result<Self> {
        let sites = Site::query()
            .filter(Site::team_id.eq(team_id))
            .with((
                Site::server.with(Server::project),
                Site::favicon_version,
                Site::current_release,
            ))
            .order_by(Site::domain)
            .get()
            .await?
            .into_iter()
            .map(|site| PaletteSite {
                project_id: site.server.project.public_id,
                runtime: site.runtime,
                favicon_url: site.favicon_url(),
                id: site.public_id,
                release_sha: release_sha(&site),
                server_name: site.server.name.clone(),
                name: site.name,
                domain: site.domain,
                status: site.status,
            })
            .collect();
        let servers = Server::query()
            .filter(Server::team_id.eq(team_id))
            .order_by(Server::name)
            .get()
            .await?
            .into_iter()
            .map(|server| PaletteServer {
                id: server.public_id,
                name: server.name,
                status: server.status,
                ip_address: if server.ip_address.is_unspecified() {
                    String::new()
                } else {
                    server.ip_address.to_string()
                },
                ssh_port: server.ssh_port,
            })
            .collect();

        Ok(Self { sites, servers })
    }
}
