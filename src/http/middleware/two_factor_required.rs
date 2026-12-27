use laravel::auth::Auth;
use laravel::config::Section;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::config::sokmo::Sokmo;
use crate::models::User;
use crate::services::wanted_page;

/// Where an owner or admin without two-factor sign-in may still go: the page that turns it on,
/// its form posts, the dialog those ask for, an invitation to another team, a link that opens an account again,
/// and the way out.
const ALLOWED: [&str; 7] = [
    "/invitation",
    "/rescue",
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
    let open = !config.require_two_factor || ALLOWED.iter().any(|path| request.path().starts_with(path));
    // Boxed, because every page runs on top of this and shares its stack.
    if open || !Box::pin(has_to_turn_it_on(&auth)).await? {
        return Ok(next.run(request).await);
    }

    if let Some(user) = auth.user().await? {
        wanted_page::remember(&request, user.id)?;
    }
    // A form there that was refused can come by here on its way back, with the reason.
    request.session()?.reflash();
    // The security page is one step then, and says why; an error toast would make a normal step
    // look like a failure.
    Ok(Redirect::to("/settings/security").into_response())
}

async fn has_to_turn_it_on(auth: &Auth<User>) -> laravel::Result<bool> {
    let Some(user) = auth.user().await?.filter(|user| !user.has_two_factor()) else {
        return Ok(false);
    };
    let membership = user.teams().joined().find(user.current_team_id).await?;
    Ok(membership.is_some_and(|membership| membership.join.role.can_manage()))
}
