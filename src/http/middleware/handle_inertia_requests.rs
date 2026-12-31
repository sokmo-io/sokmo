use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::actions::example_answers;
use crate::actions::health::{ChecksStopped, Unchecked};
use crate::actions::panel_updates;
use crate::http::resources::ProjectRef;
use crate::models::{PanelUpdate, Project, TeamOption, User, shown_teams};
use crate::support::first_run::FirstRun;
use crate::support::look::AccountLook;
use crate::support::status::{FleetCounts, Overall};

pub struct HandleInertiaRequests;

/// The browser says here which theme of which account it has: "user.at" (hooks/useAccountTheme.ts).
const LOOK: &str = "x-sokmo-look";

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        // Boxed, because every page runs on top of this and shares its stack.
        Box::pin(shared(request)).await
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}

async fn shared(request: &Request) -> laravel::Result<Props> {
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

    // The theme of the account, when the browser does not have it yet. A new document always gets it, because
    // resources/views/app.html paints with it.
    let known = request.header(LOOK).map(str::to_owned);
    let person = user.id;
    let look = inertia::lazy(async move || AccountLook::unless(person, known.as_deref()).await);
    let auth = Auth {
        user: Some(UserSummary {
            id: user.id,
            name: user.name.clone(),
            email: user.email.clone(),
        }),
    };
    // `current_team_id` can point at a team the person was taken out of.
    let team = user.teams().joined().find(user.current_team_id).await?;
    let Some(team) = team.filter(|team| team.join.role.can_view()) else {
        return Ok(props! {
            request_id => request.id(),
            auth,
            look => look,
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
        demo => Box::pin(example_answers::owner()).await?.is_some(),
        projects,
        panel_version => env!("CARGO_PKG_VERSION"),
        panel_updating => inertia::always(PanelUpdate::active().await?.is_some()),
        panel_release => {
            let user = user.clone();
            inertia::lazy(async move || panel_updates::announced(&user).await)
        },
        auth,
        look => look,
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
