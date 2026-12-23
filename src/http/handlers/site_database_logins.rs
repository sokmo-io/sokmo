use laravel::prelude::*;

use crate::actions::database_logins::{self, LoginUse};
use crate::models::{Site, SitePolicy, User};

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct Look {
    #[validate(required)]
    purpose: LoginUse,
}

/// The only answer of the panel that holds the password of a database.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<Look>,
) -> laravel::Result<Response> {
    let Some(login) = database_logins::app_login(&user, &site, input.purpose).await? else {
        return Ok("This site has no database login that Sokmo can read."
            .with_status(404)
            .with_header("cache-control", "no-store"));
    };
    Ok(Json(login).with_header("cache-control", "no-store"))
}
