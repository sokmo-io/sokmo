use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions;
use crate::actions::deploy_changes::GoingBack;
use crate::actions::deployments::{Actor, SiteBusy};
use crate::http::handlers::deployments;
use crate::models::{Release, Site, SitePolicy, User};

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct RollbackSite {
    #[validate(required, exists(Release::id, filter = Release::site_id.eq(route::<Site>())))]
    pub release_id: u64,
    pub sha: String,
    pub live_id: u64,
}

/// What goes away and what stays with the rollback that is on offer. The dialog asks when it opens.
pub async fn show(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Json<Option<GoingBack>>> {
    user.authorize(SitePolicy::deploy, &site).await?;
    let Some(release) = actions::deployments::rollback_target(&site).await? else {
        return Ok(Json(None));
    };
    Ok(Json(Some(Box::pin(GoingBack::to(&site, release.id)).await?)))
}

/// Switches the site back to a kept release. Migrations stay as they are, which the page warns about...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<RollbackSite>,
) -> laravel::Result<Redirect> {
    crate::actions::site_move::check(&site, "deploy").await?;
    let Some(release) = actions::deployments::rollback_target(&site).await? else {
        invalid!(release_id => "No previous healthy release is available.");
    };
    if release.id != input.release_id || release.sha != input.sha || site.current_release_id != Some(input.live_id) {
        invalid!(release_id => "The rollback target changed. Reload the site and review it again.");
    }

    let deployment = match actions::deployments::rollback(&site, &release, Actor::User(&user)).await {
        Err(error) if error.is::<SiteBusy>() || error.is::<actions::deployments::ReleaseChanged>() => {
            invalid!(deploy => error.to_string())
        }
        result => result?,
    };

    inertia::flash(
        "started",
        format!("Rolling back to {}. This page shows each step.", release.short_sha()),
    )?;

    Ok(redirect!(deployments::show, &deployment))
}
