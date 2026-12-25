use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::actions::deployments::{self, Actor, NotSetUp, SiteBusy};
use crate::http::handlers;
use crate::models::{
    Deployment, DeploymentStatus, DeploymentStep, Release, Site, SitePolicy, StepStatus, Trigger, User,
};
use crate::services::github::{GitHub, GitHubError, LatestBuild, NotConnected, RepositoryLost};

/// Waiting builds that Deploy now compares with the branch, at most three questions each.
const COMPARED: usize = 5;
const ANOTHER_BRANCH: &str = "Somebody chose another branch meanwhile. Review the deploy again.";

#[laravel::query]
pub struct Preview {
    sha: Option<String>,
    release_id: Option<u64>,
}

/// What a deploy would take: a build Sokmo already knows, or one that is only on GitHub yet.
enum Found {
    Release(Release),
    Build(LatestBuild),
}

/// Deploy now offers only a commit that the branch has. The live release is on the server already, so it needs no
/// question.
async fn still_wanted(github: &GitHub, site: &Site, release: &Release) -> laravel::Result<bool> {
    Ok(site.current_release_id == Some(release.id) || github.on_branch(site, &release.sha).await?)
}

/// The release to offer, and those that the branch has no more.
async fn target(github: &GitHub, site: &Site) -> laravel::Result<(Option<Release>, Vec<u64>)> {
    let mut gone = Vec::new();
    while gone.len() < COMPARED {
        let Some(release) = deployments::deploy_target_without(site, &gone).await? else {
            break;
        };
        if still_wanted(github, site, &release).await? {
            return Ok((Some(release), gone));
        }
        gone.push(release.id);
    }
    Ok((None, gone))
}

fn could_not_check(error: &laravel::Error) -> String {
    if error.is::<RepositoryLost>() {
        error.to_string()
    } else if error.is::<NotConnected>() {
        format!("{error} Or choose a release under Deployments.")
    } else if GitHubError::is_temporary(error) {
        "GitHub does not answer at the moment. Try again in a minute, or choose a release under Deployments.".to_owned()
    } else {
        "Could not check builds. Check the GitHub App and repository access.".to_owned()
    }
}

/// Reading the plan must not create a release or change which releases can be restored.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    github: Inject<GitHub>,
    Query(input): Query<Preview>,
) -> laravel::Result<Json<Value>> {
    user.authorize(SitePolicy::deploy, &site).await?;
    if let Err(error) = deployments::check_set_up(&site) {
        return Ok(Json(json!({ "error": error.to_string() })));
    }
    site.load((Site::server, Site::current_release)).await?;
    let (release, gone) = if input.sha.is_some() || input.release_id.is_some() {
        let mut query = site.releases();
        if let Some(sha) = input.sha {
            query = query.filter(Release::sha.eq(sha));
        }
        if let Some(id) = input.release_id {
            query = query.filter(Release::id.eq(id));
        }
        // A person picked this one, and an old commit is fine then.
        (
            Some(query.order_by(Release::id.desc()).first_or_fail().await?),
            Vec::new(),
        )
    } else {
        match target(&github, &site).await {
            Ok(target) => target,
            Err(error) => return Ok(Json(json!({ "error": could_not_check(&error) }))),
        }
    };
    let found = match release {
        Some(release) => Found::Release(release),
        None => match github.latest_build(&site).await {
            Ok(Some(build)) => Found::Build(build),
            // Every build was tried and none is live: the newest one may work now, for example
            // after a missing extension was added. The review says that it failed.
            Ok(None) => {
                let tried = deployments::last_tried(&site).await?;
                let nothing = if tried.is_none() && gone.is_empty() {
                    format!("No successful build of {} yet.", site.branch)
                } else {
                    format!(
                        "The commit of the newest build is not on the branch {} any more. Push a commit, or choose a \
                         release under Deployments.",
                        site.branch
                    )
                };
                let wanted = match &tried {
                    Some(release) if !gone.contains(&release.id) => still_wanted(&github, &site, release).await,
                    _ => Ok(false),
                };
                match (tried, wanted) {
                    (Some(release), Ok(true)) => Found::Release(release),
                    (_, Ok(_)) => return Ok(Json(json!({ "error": nothing }))),
                    (_, Err(error)) => return Ok(Json(json!({ "error": could_not_check(&error) }))),
                }
            }
            Err(error) => return Ok(Json(json!({ "error": could_not_check(&error) }))),
        },
    };
    let release_id = match &found {
        Found::Release(release) => Some(release.id),
        Found::Build(_) => None,
    };
    let repeated = crate::actions::releases::repeated(&site).await?;
    let (sha, message, artifact_id, rolled_back_at, failed_at, failed_step) = match found {
        Found::Release(release) => {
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
            let failed_step = match &failed {
                Some(deployment) => {
                    deployment
                        .steps()
                        .filter(DeploymentStep::status.eq(StepStatus::Failed))
                        .order_by(DeploymentStep::position)
                        .first()
                        .await?
                }
                None => None,
            };
            let message = github.commit_message(&site, &release).await;
            (
                release.sha,
                message,
                release.build_id,
                rolled_back.map(|d| d.finished_at.unwrap_or(d.created_at)),
                failed.map(|d| d.finished_at.unwrap_or(d.created_at)),
                failed_step.map(|step| json!({ "key": step.key, "label": step.label })),
            )
        }
        Found::Build(build) => (build.sha, build.message, Some(build.artifact.id), None, None, None),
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
        "failed_step": failed_step,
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
    /// A person picked this release. Otherwise it is what Deploy now offered.
    pub chosen: Option<bool>,
    /// The one that the window showed.
    pub branch: Option<String>,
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
    if input.chosen != Some(true) && input.branch.as_ref() != Some(&site.branch) {
        invalid!(deploy => ANOTHER_BRANCH);
    }
    let query = site.releases().filter(Release::sha.eq(&input.sha));
    let mut verified = false;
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
            let build = match github.latest_build(&site).await {
                Ok(Some(build)) => build,
                Err(error) if error.is::<RepositoryLost>() => invalid!(deploy => error.to_string()),
                _ => invalid!(deploy => "No verified build found. Check GitHub and try again."),
            };
            if build.sha != input.sha || input.artifact_id.is_some_and(|id| build.artifact.id != id) {
                invalid!(deploy => "The newest build changed. Review the deploy again.");
            }
            verified = true;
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
    let chosen = input.chosen == Some(true) && !verified;
    if !verified && !chosen {
        match still_wanted(&github, &site, &release).await {
            Ok(true) => {}
            Ok(false) => invalid!(deploy => format!(
                "The commit {} is not on the branch {} any more. Review the deploy again.",
                release.short_sha(), site.branch
            )),
            Err(error) => invalid!(deploy => could_not_check(&error)),
        }
    }
    let actor = Actor::User(&user);
    let started = if chosen {
        deployments::deploy(&site, &release, Trigger::Manual, actor).await
    } else {
        deployments::deploy_suggested(&site, &release, actor).await
    };
    let deployment = match started {
        Err(error) if error.is::<deployments::NoLongerWanted>() => {
            invalid!(deploy => ANOTHER_BRANCH)
        }
        Err(error) if error.is::<SiteBusy>() || error.is::<NotSetUp>() || error.is::<deployments::ReleaseChanged>() => {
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
