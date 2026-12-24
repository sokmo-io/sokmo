use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::actions::health::{ChecksStopped, Unchecked};
use crate::actions::panel_updates;
use crate::http::resources::ProjectRef;
use crate::models::{PanelUpdate, Project, TeamOption, User, shown_teams};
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
                fleet => Fleet { overall: Overall::Ok, counts: FleetCounts::default(), checks_stopped: None },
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
                fleet => Fleet { overall: Overall::Ok, counts: FleetCounts::default(), checks_stopped: None },
            });
        };
        let team_id = team.model.id;
        let member = user.clone();
        let projects = Project::for_team(team_id).order_by(Project::name).get().await?;
        let projects: Vec<_> = projects.iter().map(ProjectRef::from).collect();

        Ok(props! {
            request_id => request.id(),
            projects,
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
            teams => inertia::lazy(async move || shown_teams(user.id).await),
            fleet => inertia::lazy(async move || {
                let counts = FleetCounts::for_team(team_id).await?;
                let overall = counts.overall(team_id).await?;
                let checks_stopped = Unchecked::of_team(team_id).await?.stopped(team_id).await?;
                Ok::<_, laravel::Error>(Fleet { overall, counts, checks_stopped })
            }),
            first_run => inertia::lazy(async move || FirstRun::for_member(&member, &team.join).await),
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

/// The fleet at a glance, for the header dot, the sidebar and the overview headline. `overall`
/// is worked out from `counts`, so the two never disagree.
#[derive(Serialize)]
struct Fleet {
    overall: Overall,
    counts: FleetCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks_stopped: Option<ChecksStopped>,
}
