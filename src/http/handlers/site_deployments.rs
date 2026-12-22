use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::actions::deployments::{self, Actor, SiteBusy};
use crate::http::handlers;
use crate::models::{Deployment, DeploymentStatus, Release, SetupStatus, Site, SitePolicy, Trigger, User};
use crate::services::github::GitHub;

#[laravel::query]
pub struct Preview {
    sha: Option<String>,
    release_id: Option<u64>,
}

/// Reading the plan must not create a release or change which releases can be restored.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    github: Inject<GitHub>,
    Query(input): Query<Preview>,
) -> laravel::Result<Json<Value>> {
    user.authorize(SitePolicy::deploy, &site).await?;
    // A live site keeps its releases while new settings are set up.
    let waiting = match site.setup_status {
        SetupStatus::Failed if site.current_release_id.is_none() => {
            Some("The setup of this site failed. Fix it on the site page, then deploy.")
        }
        SetupStatus::Pending | SetupStatus::Running if site.current_release_id.is_none() => {
            Some("This site is still being set up. Deploy when that is done.")
        }
        _ => None,
    };
    if let Some(error) = waiting {
        return Ok(Json(json!({ "error": error })));
    }
    site.load((Site::server, Site::current_release)).await?;
    let release = if let Some(sha) = input.sha {
        let mut query = site.releases().filter(Release::sha.eq(sha));
        if let Some(id) = input.release_id {
            query = query.filter(Release::id.eq(id));
        }
        Some(query.order_by(Release::id.desc()).first_or_fail().await?)
    } else {
        deployments::deploy_target(&site).await?
    };
    let release_id = release.as_ref().map(|r| r.id);
    let repeated = crate::actions::releases::repeated(&site).await?;
    let (sha, message, artifact_id, rolled_back_at, failed_at) = match release {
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
                release.build_id,
                rolled_back.map(|d| d.finished_at.unwrap_or(d.created_at)),
                failed.map(|d| d.finished_at.unwrap_or(d.created_at)),
            )
        }
        None => match github.latest_build(&site).await {
            Ok(Some(build)) => (build.sha, build.message, Some(build.artifact.id), None, None),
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
        "name": site.name,
        "site": site.domain,
        "server": site.server.name,
        "branch": site.branch,
        "sha": sha,
        "message": message,
        "release_id": release_id,
        "artifact_id": artifact_id,
        "repeated": release_id.is_some_and(|id| repeated.contains(&id)),
        "live_id": site.current_release_id,
        "redeploy": release_id.is_some() && release_id == site.current_release_id,
        "live_sha": live,
        "release_unknown": site.release_unknown(),
        "rolled_back_at": rolled_back_at,
        "failed_at": failed_at,
    })))
}

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct DeploySite {
    #[transform(lowercase)]
    #[validate(required, regex(r"\A[0-9a-f]{40}\z"))]
    pub sha: String,
    pub live_sha: Option<String>,
    pub live_id: Option<u64>,
    pub release_id: Option<u64>,
    pub artifact_id: Option<u64>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    github: Inject<GitHub>,
    Valid(input): Valid<DeploySite>,
) -> laravel::Result<Redirect> {
    site.load(Site::current_release).await?;
    if site.current_release.as_ref().map(|r| &r.sha) != input.live_sha.as_ref()
        || (input.live_id.is_some() && site.current_release_id != input.live_id)
        || (input.live_id.is_none() && site.current_release.as_ref().is_some_and(|r| r.build_id.is_some()))
    {
        invalid!(deploy => "The live release changed. Review the deploy again.");
    }
    let query = site.releases().filter(Release::sha.eq(&input.sha));
    let release = if let Some(id) = input.release_id {
        let Some(release) = query.filter(Release::id.eq(id)).first().await? else {
            invalid!(deploy => "The build changed. Review the deploy again.");
        };
        release
    } else {
        let mut matches = match input.artifact_id {
            Some(id) => query.filter(Release::build_id.eq(id)),
            None => query,
        }
        .limit(2)
        .get()
        .await?;
        if matches.len() > 1 {
            invalid!(deploy => "Choose a build from Deployments.");
        }
        if let Some(release) = matches.pop() {
            release
        } else {
            let Ok(Some(build)) = github.latest_build(&site).await else {
                invalid!(deploy => "No verified build found. Check GitHub and try again.");
            };
            if build.sha != input.sha || input.artifact_id.is_some_and(|id| build.artifact.id != id) {
                invalid!(deploy => "The newest build changed. Review the deploy again.");
            }
            Release::for_artifact(
                &site,
                &build.sha,
                &build.message,
                build.installation_id,
                build.run_id,
                &build.artifact,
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
    inertia::flash(
        "started",
        format!("Deploying {}. This page shows each step.", release.short_sha()),
    )?;
    Ok(redirect!(handlers::deployments::show, &deployment))
}
