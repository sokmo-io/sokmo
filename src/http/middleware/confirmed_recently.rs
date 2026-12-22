use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};

use crate::models::User;
use crate::services::confirmation;

/// Asks for the password, a code or a passkey again when the last time was too long ago.
#[middleware]
pub async fn require_confirmation(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(user) = auth.user().await? {
        confirmation::require(request.session()?, &user)?;
    }
    Ok(next.run(request).await)
}
