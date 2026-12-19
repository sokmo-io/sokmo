use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions;
use crate::actions::deployments::{Actor, SiteBusy};
use crate::http::handlers::deployments;
use crate::models::{Release, Site, SitePolicy, Trigger, User};

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct DeploySite {
    /// A commit to deploy. Without one, the current release is deployed again...
    #[transform(lowercase)]
    #[validate(regex(r"\A[0-9a-f]{40}\z"))]
    pub sha: Option<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<DeploySite>,
) -> laravel::Result<Redirect> {
    let release = match input.sha {
        Some(sha) => release_for(&site, sha).await?,
        None => match site.current_release_id {
            Some(id) => Release::find_or_fail(id).await?,
            None => invalid!(sha => "This site has no release yet. Give the full commit SHA to deploy."),
        },
    };

    let deployment = match actions::deployments::deploy(&site, &release, Trigger::Manual, Actor::User(&user)).await {
        Err(error) if error.is::<SiteBusy>() => invalid!(deploy => error.to_string()),
        result => result?,
    };

    inertia::flash("success", format!("Deploying {}.", release.short_sha()))?;

    Ok(redirect!(deployments::show, &deployment))
}

async fn release_for(site: &Site, sha: String) -> laravel::Result<Release> {
    Release::first_or_create(
        Release::site_id.eq(site.id) & Release::sha.eq(&sha),
        create!(Release {
            path: format!("{}/releases/{sha}", site.base_dir()),
            message: "Deployed by hand from the panel",
            ..
        }),
    )
    .await
}
