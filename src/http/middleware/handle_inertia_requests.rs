use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::models::{Server, ServerStatus, Site, SiteStatus, Team, TeamRole, User};
use crate::support::status::{FleetCounts, Overall};

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;

        let Some(user) = user else {
            return Ok(props! {
                auth => Auth { user: None },
                team => None::<TeamSummary>,
                teams => Vec::<TeamOption>::new(),
                fleet => Fleet { overall: Overall::Ok, counts: FleetCounts::default() },
            });
        };

        let team = Team::find(user.current_team_id).await?.map(|team| TeamSummary {
            id: team.public_id,
            name: team.name,
        });
        let teams: Vec<TeamOption> = user
            .teams()
            .joined()
            .query(|teams| teams.order_by(Team::name).order_by(Team::id))
            .get()
            .await?
            .into_iter()
            .map(|membership| TeamOption {
                id: membership.model.public_id,
                name: membership.model.name,
                role: membership.join.role,
            })
            .collect();
        let counts = FleetCounts::for_team(user.current_team_id).await?;
        let overall = counts.overall(user.current_team_id).await?;
        let palette = Palette::for_team(user.current_team_id).await?;

        Ok(props! {
            panel_version => env!("CARGO_PKG_VERSION"),
            auth => Auth { user: Some(UserSummary { id: user.id, name: user.name, email: user.email }) },
            team,
            teams,
            fleet => Fleet { overall, counts },
            palette,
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
    id: Uuid,
    name: String,
    domain: String,
    status: SiteStatus,
    server_name: String,
}

#[derive(Serialize)]
struct PaletteServer {
    id: Uuid,
    name: String,
    status: ServerStatus,
}

impl Palette {
    async fn for_team(team_id: u64) -> laravel::Result<Self> {
        let sites = Site::query()
            .filter(Site::team_id.eq(team_id))
            .with(Site::server)
            .order_by(Site::domain)
            .get()
            .await?
            .into_iter()
            .map(|site| PaletteSite {
                id: site.public_id,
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
            })
            .collect();

        Ok(Self { sites, servers })
    }
}
