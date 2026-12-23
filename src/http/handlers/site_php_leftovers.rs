use laravel::prelude::*;

use crate::actions::php_leftovers;
use crate::models::{Site, SitePolicy, User};

/// Removes the PHP version that a failed change of this site left on its server.
pub async fn destroy(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;
    Box::pin(php_leftovers::remove(&user, &site)).await?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}
