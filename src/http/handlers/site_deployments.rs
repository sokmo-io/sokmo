use laravel::container::Inject;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::actions::deployments::{self, Actor, SiteBusy};
use crate::http::handlers;
use crate::models::{Release, Site, SitePolicy, Trigger, User};
use crate::services::github::GitHub;

#[laravel::query]
pub struct Preview {
    sha: Option<String>,
}

/// Reading the plan must not create a release or change which releases can be restored.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    github: Inject<GitHub>,
    Query(input): Query<Preview>,
) -> laravel::Result<Json<Value>> {
    user.authorize(SitePolicy::deploy, &site).await?;
    site.load((Site::server, Site::current_release)).await?;
    let release = if let Some(sha) = input.sha {
        Some(site.releases().filter(Release::sha.eq(sha)).first_or_fail().await?)
    } else {
        site.releases()
            .filter(Release::github_artifact_id.is_not_null() | Release::github_run_id.is_not_null())
            .order_by(Release::created_at.desc())
            .order_by(Release::id.desc())
            .first()
            .await?
            .or_else(|| site.current_release.as_ref().cloned())
    };
    let (sha, message) = match release {
        Some(release) => (release.sha, release.message),
        None => match github.latest_build(&site).await {
            Ok(Some(build)) => (build.sha, build.message),
            Ok(None) => {
                return Ok(Json(
                    json!({"error":format!("No successful build of {} yet.",site.branch)}),
                ));
            }
            Err(_) => {
                return Ok(Json(
                    json!({"error":"Could not check builds. Check the GitHub App and repository access."}),
                ));
            }
        },
    };
    let live = site.current_release.as_ref().map(|r| &r.sha);
    Ok(Json(
        json!({"site":site.domain,"server":site.server.name,"branch":site.branch,"sha":sha,"message":message,"redeploy":live==Some(&sha),"live_sha":live}),
    ))
}

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct DeploySite {
    #[transform(lowercase)]
    #[validate(required, regex(r"\A[0-9a-f]{40}\z"))]
    pub sha: String,
    pub live_sha: Option<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    github: Inject<GitHub>,
    Valid(input): Valid<DeploySite>,
) -> laravel::Result<Redirect> {
    site.load(Site::current_release).await?;
    if site.current_release.as_ref().map(|r| &r.sha) != input.live_sha.as_ref() {
        invalid!(deploy => "The live release changed. Review the deploy again.");
    }
    let release = match site.releases().filter(Release::sha.eq(&input.sha)).first().await? {
        Some(release) => release,
        None => {
            let Ok(Some(build)) = github.latest_build(&site).await else {
                invalid!(deploy => "No verified build found. Check GitHub and try again.");
            };
            if build.sha != input.sha {
                invalid!(deploy => "The newest build changed. Review the deploy again.");
            }
            Release::first_or_create(
                Release::site_id.eq(site.id) & Release::sha.eq(&build.sha),
                create!(Release {
                    path: format!("{}/releases/{}", site.base_dir(), build.sha),
                    message: &build.message,
                    github_installation_id: Some(build.installation_id),
                    github_run_id: Some(build.run_id),
                    github_artifact_id: Some(build.artifact.id),
                    artifact_digest: crate::models::artifact_digest(&build.artifact),
                    artifact_size_bytes: i64::try_from(build.artifact.size_in_bytes).ok(),
                    ..
                }),
            )
            .await?
        }
    };
    let deployment = match deployments::deploy(&site, &release, Trigger::Manual, Actor::User(&user)).await {
        Err(error) if error.is::<SiteBusy>() || error.is::<deployments::ReleaseChanged>() => {
            invalid!(deploy => error.to_string())
        }
        result => result?,
    };
    inertia::flash("success", format!("Deploying {}.", release.short_sha()))?;
    Ok(redirect!(handlers::deployments::show, &deployment))
}
