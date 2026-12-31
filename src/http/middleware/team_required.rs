use laravel::auth::Auth;
use laravel::db;
use laravel::http::{Next, Request, Response, middleware};
use laravel::inertia;
use laravel::prelude::*;
use serde_json::json;

use crate::actions::team_members;
use crate::http::handlers::{overview, teams};
use crate::models::{Team, User};

/// How exact "last active" on the Team page is.
const ACTIVE_EVERY_MINUTES: i64 = 5;

/// Where someone in no team may still go: the page that says so, the way out, a new team, an
/// invitation to one, and a link that opens an account again.
fn is_open(request: &Request) -> bool {
    let path = request.path();
    path == "/no-team"
        || path == "/logout"
        || path.starts_with("/rescue")
        || path == "/invitation"
        || path.starts_with("/invitation/")
        || (path == "/teams" && *request.method() == http::Method::POST)
}

/// The team on screen when the page asks for an update or sends a change.
const SHOWN: &str = "x-sokmo-team";

/// What belongs to the person and not to a team: signing in and out, the profile, and the teams themselves.
fn is_personal(path: &str) -> bool {
    path == "/logout"
        || path == "/teams"
        || [
            "/teams/",
            "/invitation",
            "/rescue",
            "/confirm",
            "/oauth/",
            "/settings/profile",
            "/settings/appearance",
            "/settings/password",
            "/settings/two-factor",
            "/settings/security",
            "/settings/ssh-keys",
        ]
        .iter()
        .any(|start| path.starts_with(start))
}

/// A page of the panel from before it said which team it shows. Only pages send these headers.
fn from_older_page(request: &Request) -> bool {
    ["x-inertia", "x-requested-with"]
        .iter()
        .any(|header| request.header(*header).is_some())
}

/// Such a page knows this answer: it asks whether it may load again, and until then keeps what was typed.
fn load_again() -> Response {
    Json(json!({ "message": "This page is from before the last update of Sokmo. Load it again." }))
        .with_status(419)
        .with_header("x-csrf-error", "token-mismatch")
        .into_response()
}

/// The person switched to another team somewhere else, and this page still shows the old one. What it sends
/// would land in the wrong team, so nothing runs and the panel opens again in the team of now.
async fn other_team(user: &User, now: &Team, request: &Request) -> laravel::Result<Option<Response>> {
    if request.method() == http::Method::GET
        && request.header("x-inertia").is_some()
        && request.header("x-sokmo-poll") == Some("true")
        && let Some(shown) = request.header(SHOWN)
        && shown != now.public_id.to_string()
    {
        inertia::clear_history()?;
        return Ok(Some(inertia::location("/")?.into_response()));
    }
    if request.method().is_safe() || is_personal(request.path()) {
        return Ok(None);
    }
    let Some(shown) = request.header(SHOWN) else {
        return Ok(from_older_page(request).then(load_again));
    };
    if shown == now.public_id.to_string() {
        return Ok(None);
    }
    let teams = user.teams().joined().get().await?;
    let back = teams
        .iter()
        .find(|team| team.model.public_id.to_string() == shown)
        .map(|team| format!(" Switch back to {} to do this.", team.model.name))
        .unwrap_or_default();
    let message = format!("Nothing was changed: you work in {} now.{back}", now.name);
    inertia::flash("info", &message)?;
    inertia::clear_history()?;
    Ok(Some(
        Json(json!({ "message": message }))
            .with_status(409)
            .with_header("x-inertia-location", "/")
            .into_response(),
    ))
}

/// Someone who is no longer in their current team, or whose role there only a newer panel knows, goes to another of
/// their teams, or to the page that says they have none.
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
    let membership = user.teams().joined().find(user.current_team_id).await?;
    let Some(membership) = membership.filter(|membership| membership.join.role.can_view()) else {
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
    Box::pin(other_team(&user, &membership.model, request)).await
}
