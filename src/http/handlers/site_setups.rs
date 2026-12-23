use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::sites;
use crate::models::{Site, SitePolicy, User};

/// Runs the site setup again: after a failure, or to rewrite the units and the web server's file...
pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;

    retry(&user, site).await
}

pub(super) async fn retry(user: &User, site: Site) -> laravel::Result<Redirect> {
    let (id, domain) = (site.public_id, site.domain.clone());
    crate::actions::sites::retry_setup(user, site).await?;

    inertia::flash(
        "started",
        format!("Setting up {domain} again. This page shows each step."),
    )?;

    Ok(redirect!(sites::show, id))
}
