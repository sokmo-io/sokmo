use laravel::prelude::*;

use crate::actions::metrics;
use crate::models::{Server, ServerPolicy, User};

/// The page shows that it runs, and then what came of it.
pub async fn store(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::provision, &server).await?;
    metrics::check_now(&server).await?;
    Ok(Redirect::back())
}
