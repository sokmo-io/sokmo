use laravel::auth::Auth;
use laravel::db;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::actions::team_members;
use crate::http::handlers::{overview, teams};
use crate::models::User;

/// How exact "last active" on the Team page is.
const ACTIVE_EVERY_MINUTES: i64 = 5;

/// Where someone in no team may still go: the page that says so, the way out, a new team, and an
/// invitation to one.
fn is_open(request: &Request) -> bool {
    let path = request.path();
    path == "/no-team"
        || path == "/logout"
        || path == "/invitation"
        || path.starts_with("/invitation/")
        || (path == "/teams" && *request.method() == http::Method::POST)
}

/// Someone who left their current team, or was taken out of it, goes to another of their teams, or
/// to the page that says they have none. So a page never opens for a team the person is not in.
#[middleware]
pub async fn require_team(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    // Boxed, because every page runs on top of this and shares its stack.
    match Box::pin(turn_away(&auth, &request)).await? {
        Some(response) => Ok(response),
        None => Ok(Box::pin(next.run(request)).await),
    }
}

async fn turn_away(auth: &Auth<User>, request: &Request) -> laravel::Result<Option<Response>> {
    let Some(user) = auth.user().await? else {
        return Ok(None);
    };
    let Some(membership) = user.teams().joined().find(user.current_team_id).await? else {
        if is_open(request) {
            return Ok(None);
        }
        let moved = team_members::move_on(&user, user.current_team_id).await?;
        if request.expects_json() {
            return Err(laravel::abort_with(403, "You are not in this team."));
        }
        return Ok(Some(if moved {
            redirect!(overview::show).into_response()
        } else {
            redirect!(teams::missing::show).into_response()
        }));
    };

    let now = laravel::now();
    let due = now.minus(ACTIVE_EVERY_MINUTES.minutes()).timestamp();
    if membership.join.last_active_at.is_none_or(|last| last <= due) {
        let (now, id) = (now.timestamp(), membership.join.public_id);
        db::query!("UPDATE team_user SET last_active_at = {now} WHERE public_id = {id}")
            .update()
            .await?;
    }
    Ok(None)
}
