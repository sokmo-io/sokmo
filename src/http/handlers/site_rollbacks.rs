use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions;
use crate::actions::deployments::{Actor, SiteBusy};
use crate::http::handlers::deployments;
use crate::models::{RELEASES_KEPT, Release, Site, SitePolicy, User};

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct RollbackSite {
    /// A kept release to switch to. Without one, the release before the current one is used...
    #[validate(exists(Release::id, filter = Release::site_id.eq(route::<Site>())))]
    pub release_id: Option<u64>,
}

/// Switches the site back to a kept release. Migrations stay as they are, which the page warns about...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<RollbackSite>,
) -> laravel::Result<Redirect> {
    let kept = site
        .releases()
        .order_by(Release::created_at.desc())
        .order_by(Release::id.desc())
        .limit(RELEASES_KEPT)
        .get()
        .await?;

    let release = match input.release_id {
        Some(id) => kept.into_iter().find(|release| release.id == id),
        None => previous_release(&site, kept),
    };

    let Some(release) = release else {
        invalid!(release_id => "There is no earlier release kept on the server to roll back to.");
    };

    if site.current_release_id == Some(release.id) {
        invalid!(release_id => "The site is already serving that release.");
    }

    let deployment = match actions::deployments::rollback(&site, &release, Actor::User(&user)).await {
        Err(error) if error.is::<SiteBusy>() => invalid!(deploy => error.to_string()),
        result => result?,
    };

    inertia::flash("success", format!("Rolling back to {}.", release.short_sha()))?;

    Ok(redirect!(deployments::show, &deployment))
}

/// The newest kept release older than the one the site serves...
fn previous_release(site: &Site, kept: Vec<Release>) -> Option<Release> {
    let current = site.current_release_id?;

    kept.into_iter().skip_while(|release| release.id != current).nth(1)
}
