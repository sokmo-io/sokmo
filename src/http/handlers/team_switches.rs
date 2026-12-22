use laravel::model::update;
use laravel::prelude::*;

use crate::http::handlers::overview;
use crate::models::{Team, TeamPolicy, User};

/// Makes `team` the one the user works in. Only teams the user belongs to; any other answers 404.
pub async fn store(
    history: laravel::inertia::Inertia,
    Authenticated(mut user): Authenticated<User>,
    team: Team,
) -> laravel::Result<Redirect> {
    user.authorize(TeamPolicy::switch, &team).await?;

    if user.current_team_id != team.id {
        update!(user {
            current_team_id: team.id,
            current_project_id: None::<u64>
        })
        .await?;
    }

    history.clear_history();
    Ok(redirect!(overview::show))
}
