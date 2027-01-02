use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};
use laravel::inertia;
use laravel::prelude::*;
use serde_json::json;

use crate::actions::example_answers::owner;
use crate::models::User;
use crate::services::trusted_devices;

const OFF: &str = "This is off in the demo. On your own Sokmo it works.";

/// Opens a demo without a sign-in. Before Inertia, which puts the person in what every page gets.
#[middleware]
pub async fn open_demo(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    Box::pin(enter(&auth, &request)).await?;
    Ok(Box::pin(next.run(request)).await)
}

async fn enter(auth: &Auth<User>, request: &Request) -> laravel::Result<()> {
    if request.method().is_safe()
        && let Some(owner) = owner().await?
        && auth.user().await?.is_none()
    {
        trusted_devices::sign_in_for_demo(auth, request, &owner).await?;
    }
    Ok(())
}

/// The preview of a status page is sent as a form, but only draws what the form says.
const DRAWS_ONLY: &str = "/status-pages/preview";

/// Nothing that a browser sends to a demo changes anything. After Inertia, which carries the note.
#[middleware]
pub async fn only_look(request: Request, next: Next) -> laravel::Result<Response> {
    match Box::pin(refuse(&request)).await? {
        Some(response) => Ok(response),
        None => Ok(Box::pin(next.run(request)).await),
    }
}

async fn refuse(request: &Request) -> laravel::Result<Option<Response>> {
    if request.method().is_safe() || request.uri().path() == DRAWS_ONLY || owner().await?.is_none() {
        return Ok(None);
    }
    if request.expects_json() {
        return Ok(Some(Json(json!({ "message": OFF })).with_status(403).into_response()));
    }
    inertia::flash("info", OFF)?;
    // The page opens again, because a plain way back means "saved" to a form.
    let page = request.header("referer").unwrap_or("/");
    Ok(Some(inertia::location(page)?.into_response()))
}
