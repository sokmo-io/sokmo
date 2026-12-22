use laravel::prelude::*;

use crate::actions::status_domains;
use crate::models::{StatusPage, StatusPagePolicy, User};

pub async fn store(Authenticated(user): Authenticated<User>, status_page: StatusPage) -> laravel::Result<Redirect> {
    user.authorize(StatusPagePolicy::update, &status_page).await?;
    if status_page.domain.is_none() {
        return Err(laravel::abort(404));
    }
    status_domains::check_soon(&status_page).await;
    Ok(Redirect::back())
}
