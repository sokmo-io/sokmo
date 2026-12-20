use laravel::container::Inject;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions;
use crate::actions::deployments::{Actor, SiteBusy};
use crate::http::handlers::deployments;
use crate::models::{Release, Site, SitePolicy, Trigger, User};
use crate::services::github::GitHub;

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
    github: Inject<GitHub>,
    Valid(input): Valid<DeploySite>,
) -> laravel::Result<Redirect> {
    let release = match input.sha {
        Some(sha) => release_for(&site, sha).await?,
        None => match site.current_release_id {
            Some(id) => Release::find_or_fail(id).await?,
            None => latest_build(&site, &github).await?,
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

/// A site that has shipped nothing yet deploys the newest build of its branch, so a site added
/// after its last push does not wait for the next one.
async fn latest_build(site: &Site, github: &GitHub) -> laravel::Result<Release> {
    let build = match github.latest_build(site).await {
        Ok(Some(build)) => build,
        Ok(None) => invalid!(deploy => format!(
            "No build of {} yet. Push to {} and Sokmo deploys it when the Sokmo build workflow succeeds.",
            site.branch, site.branch
        )),
        Err(error) => invalid!(deploy => error.to_string()),
    };

    let mut release = Release::first_or_create(
        Release::site_id.eq(site.id) & Release::sha.eq(&build.sha),
        create!(Release {
            path: format!("{}/releases/{}", site.base_dir(), build.sha),
            message: format!("Latest build of {}", site.branch),
            ..
        }),
    )
    .await?;
    update!(release {
        github_installation_id: Some(build.installation_id),
        github_run_id: Some(build.run_id),
        github_artifact_id: Some(build.artifact.id),
        artifact_digest: crate::models::artifact_digest(&build.artifact),
        artifact_size_bytes: i64::try_from(build.artifact.size_in_bytes).ok(),
    })
    .await?;

    Ok(release)
}
