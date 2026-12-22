use laravel::auth::Auth;
use laravel::config::Section;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::config::sokmo::Sokmo;
use crate::models::User;

/// Where an owner or admin without two-factor sign-in may still go: the page that turns it on,
/// its form posts, the dialog those ask for, an invitation to another team, and the way out.
const ALLOWED: [&str; 6] = [
    "/invitation",
    "/settings/security",
    "/settings/two-factor",
    "/confirm",
    "/logout",
    "/two-factor-challenge",
];

/// Sends owners and admins who have not turned on two-factor sign-in to the security page, which
/// explains why, until they do. They can change servers, secrets and who has access, so a stolen
/// password alone must not be enough. Members with other roles are not asked.
#[middleware]
pub async fn require_two_factor(
    auth: Auth<User>,
    config: Section<Sokmo>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if !config.require_two_factor || ALLOWED.iter().any(|path| request.path().starts_with(path)) {
        return Ok(next.run(request).await);
    }
    let Some(user) = auth.user().await? else {
        return Ok(next.run(request).await);
    };
    if user.has_two_factor() {
        return Ok(next.run(request).await);
    }
    let manages = user
        .teams()
        .joined()
        .find(user.current_team_id)
        .await?
        .is_some_and(|membership| membership.join.role.can_manage());
    if !manages {
        return Ok(next.run(request).await);
    }

    // The security page says why in a banner; an error toast would make a normal step look like a
    // failure.
    Ok(Redirect::to("/settings/security").into_response())
}
