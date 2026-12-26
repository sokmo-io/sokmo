use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};

use crate::models::User;
use crate::services::trusted_devices;

/// Ends sessions that were signed out from elsewhere, and signs a remembered browser back in. It
/// runs before the shared page props and the route's own checks, so both see the right user.
#[middleware]
pub async fn check_trusted_device(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    // Boxed, because every page runs on top of this and shares its stack.
    let change = Box::pin(sign_in_again(&auth, &request)).await?;
    let response = next.run(request).await;
    Ok(match change {
        Some(change) => change.apply(response),
        None => response,
    })
}

async fn sign_in_again(auth: &Auth<User>, request: &Request) -> laravel::Result<Option<trusted_devices::CookieChange>> {
    if let Some(user) = auth.user().await? {
        if Box::pin(trusted_devices::session_is_valid(request, &user)).await? {
            return Ok(None);
        }
        auth.logout_current_device().await?;
    }
    Box::pin(trusted_devices::resume(auth, request)).await
}
