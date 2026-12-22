use laravel::container::Inject;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::actions::deployments::{self, Actor, SiteBusy};
use crate::http::handlers;
use crate::models::{Deployment, DeploymentStatus, Release, Site, SitePolicy, Trigger, User};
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
        deployments::deploy_target(&site).await?
    };
    let (sha, message, rolled_back_at, failed_at) = match release {
        Some(release) => {
            let prior = site
                .deployments()
                .filter(Deployment::release_id.eq(release.id))
                .order_by(Deployment::id.desc());
            let rolled_back = prior
                .clone()
                .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
                .first()
                .await?;
            let failed = prior
                .filter(Deployment::status.eq(DeploymentStatus::Failed))
                .first()
                .await?;
            let message = github.commit_message(&site, &release).await;
            (
                release.sha,
                message,
                rolled_back.map(|d| d.finished_at.unwrap_or(d.created_at)),
                failed.map(|d| d.finished_at.unwrap_or(d.created_at)),
            )
        }
        None => match github.latest_build(&site).await {
            Ok(Some(build)) => (build.sha, build.message, None, None),
            Ok(None) if site.deployments().exists().await? => {
                return Ok(Json(
                    json!({"error":"No healthy or untried build yet. Choose a commit from Deployments to retry."}),
                ));
            }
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
    Ok(Json(json!({
        "name":site.name,"site":site.domain,"server":site.server.name,"branch":site.branch,
        "sha":sha,"message":message,"redeploy":live==Some(&sha),"live_sha":live,"release_unknown":site.release_unknown(),
        "rolled_back_at":rolled_back_at,"failed_at":failed_at
    })))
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
