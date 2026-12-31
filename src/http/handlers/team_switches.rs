use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use serde_json::json;

use crate::http::handlers::overview;
use crate::models::{Team, TeamPolicy, User};

/// A page can offer a switch. The record itself still needs its usual policy after the switch.
pub(super) async fn offer(user: &User, team_id: u64, request: &Request) -> laravel::Result<Option<Page>> {
    if user.current_team_id == team_id || request.method() != http::Method::GET || request.wants_json() {
        return Ok(None);
    }
    let member = user.teams().joined().find(team_id).await?;
    let team = member.filter(|member| member.join.role.can_view()).or_abort(404)?.model;
    head::merge(Head::new().title("Another team"));
    Ok(Some(inertia::render(
        "Error",
        props! { other_team => json!({ "id": team.public_id, "name": team.name }) },
    )))
}

/// Makes `team` the one the user works in. Only teams the user belongs to; any other answers 404.
pub async fn store(
    history: laravel::inertia::Inertia,
    Authenticated(mut user): Authenticated<User>,
    team: Team,
) -> laravel::Result<Redirect> {
    user.authorize(TeamPolicy::switch, &team).await?;

    if user.current_team_id != team.id {
        update!(user {
            current_team_id: team.id
        })
        .await?;
    }

    history.clear_history();
    Ok(redirect!(overview::show))
}
