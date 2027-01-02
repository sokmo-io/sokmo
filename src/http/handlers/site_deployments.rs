use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::actions::deployments::{self, Actor, NotSetUp, SiteBusy};
use crate::actions::server_builds::{self, Help};
use crate::actions::site_domains;
use crate::http::handlers;
use crate::jobs::CheckLiveRelease;
use crate::models::{
    BuildsOn, Deployment, DeploymentStatus, DeploymentStep, NextPush, OUT_OF_REACH, Release, Server, Site, SitePolicy,
    SiteStatus, StepStatus, Trigger, User,
};
use crate::services::dns;
use crate::services::github::{GitHub, GitHubError, LatestBuild, NotConnected, RepositoryLost};

/// Waiting builds that Deploy now compares with the branch, at most three questions each.
const COMPARED: usize = 5;
const ANOTHER_BRANCH: &str = "Somebody chose another branch meanwhile. Review the deploy again.";

#[laravel::query]
pub struct Preview {
    sha: Option<String>,
    release_id: Option<u64>,
}

/// What a deploy would take: a build Sokmo already knows, one that is only on GitHub yet, or a commit that
/// the server of the site builds.
enum Found {
    Release(Release),
    Build(LatestBuild),
    Commit(NextPush),
}

/// Deploy now offers only a commit that the branch has. The live release is on the server already, so it needs no
/// question.
async fn still_wanted(github: &GitHub, site: &Site, release: &Release) -> laravel::Result<bool> {
    Ok(site.current_release_id == Some(release.id) || github.on_branch(site, &release.sha).await?)
}

/// The release to offer, and those that the branch has no more.
pub(super) async fn target(github: &GitHub, site: &Site) -> laravel::Result<(Option<Release>, Vec<u64>)> {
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
    if let Err(error) = deployments::check_build_place(&site).and_then(|()| deployments::check_set_up(&site)) {
        return Ok(Json(json!({ "error": error.to_string() })));
    }
    site.load((Site::server, Site::current_release)).await?;
    let chosen = input.sha.is_some() || input.release_id.is_some();
    // Whatever is on offer below: the checks of the first day can have ended without an answer.
    if !chosen && site.release_unknown() {
        CheckLiveRelease::ask_again(&site).await?;
    }
    let head = if server_builds::builds_here(&site) && !chosen {
        match github.branch_head(&site).await {
            Ok(Some(head)) => Some(head),
            Ok(None) => return Ok(Json(json!({ "error": no_branch(&site) }))),
            Err(error) => return Ok(Json(json!({ "error": format!("Could not read the branch. {error}") }))),
        }
    } else {
        None
    };
    let (release, gone) = if head.is_some() {
        (None, Vec::new())
    } else if chosen {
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
    let found = match (release, head) {
        (_, Some(head)) => Found::Commit(head),
        (Some(release), None) => Found::Release(release),
        (None, None) => match github.latest_build(&site).await {
            Ok(Some(build)) if !deployments::is_old_code(&site, attempt_of(&build)).await? => Found::Build(build),
            // Every build was tried and none is live: the newest one may work now, for example
            // after a missing extension was added. The review says that it failed.
            Ok(old) => {
                let tried = deployments::last_tried(&site).await?;
                // The question to GitHub leaves out what the site has already.
                let before = match &tried {
                    Some(release) => deployments::is_before_live(&site, release).await?,
                    None => false,
                };
                let no_build = old.is_none() && tried.is_none() && gone.is_empty();
                let nothing = if old.is_some() || before {
                    "The newest build on GitHub is older than what is live or on its way. Push a commit, or choose a \
                     release under Deployments."
                        .to_owned()
                } else if no_build {
                    format!(
                        "Sokmo found no build of {} to deploy in the newest runs on GitHub. Look in the Actions tab \
                         of the repository.",
                        site.branch
                    )
                } else {
                    format!(
                        "The commit of the newest build is not on the branch {} any more. Push a commit, or choose a \
                         release under Deployments.",
                        site.branch
                    )
                };
                let wanted = match &tried {
                    Some(release) if !before && !gone.contains(&release.id) => {
                        still_wanted(&github, &site, release).await
                    }
                    _ => Ok(false),
                };
                match (tried, wanted) {
                    (Some(release), Ok(true)) => Found::Release(release),
                    (_, Ok(_)) => {
                        let can_manage = user.can(SitePolicy::update, &site).await?;
                        return Ok(Json(
                            json!({ "error": nothing, "no_build": no_build, "can_manage": can_manage }),
                        ));
                    }
                    (_, Err(error)) => return Ok(Json(json!({ "error": could_not_check(&error) }))),
                }
            }
            Err(error) => return Ok(Json(json!({ "error": could_not_check(&error) }))),
        },
    };
    preview_plan(&site, &github, found, chosen).await
}

async fn preview_plan(site: &Site, github: &GitHub, found: Found, chosen: bool) -> laravel::Result<Json<Value>> {
    let waits = match &found {
        Found::Release(release) => !chosen && deployments::waits_for_live(site, release).await?,
        Found::Build(_) => site.release_unknown(),
        Found::Commit(_) => false,
    };
    if waits {
        return Ok(Json(json!({ "error": deployments::LiveUnknown.to_string() })));
    }
    let release_id = match &found {
        Found::Release(release) => Some(release.id),
        Found::Build(_) | Found::Commit(_) => None,
    };
    let on_server = match &found {
        Found::Release(release) => release.is_gone(),
        Found::Build(_) => false,
        Found::Commit(_) => true,
    };
    let repeated = crate::actions::releases::repeated(site).await?;
    let prior = match &found {
        Found::Release(release) => Some(site.deployments().filter(Deployment::release_id.eq(release.id))),
        Found::Commit(commit) => {
            let of_commit = site.releases().filter(Release::sha.eq(&commit.sha));
            Some(
                site.deployments()
                    .filter(Deployment::release_id.is_in(of_commit.select_column(Release::id))),
            )
        }
        Found::Build(_) => None,
    };
    let (rolled_back_at, failed_at, failed_step) = match prior {
        Some(prior) => {
            let prior = prior.order_by(Deployment::id.desc());
            let rolled_back = prior
                .clone()
                .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
                .first()
                .await?;
            let failed = prior
                .filter(Deployment::status.eq(DeploymentStatus::Failed) & Deployment::build_stopped.eq(false))
                .filter(Deployment::cause.is_null() | Deployment::cause.ne(OUT_OF_REACH))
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
            (
                rolled_back.map(|d| d.finished_at.unwrap_or(d.created_at)),
                failed.map(|d| d.finished_at.unwrap_or(d.created_at)),
                failed_step.map(|step| json!({ "key": step.key, "label": step.label })),
            )
        }
        None => (None, None, None),
    };
    let (sha, message, artifact_id) = preview_commit(found, site, github, on_server).await;
    let live = site.current_release.as_ref().map(|r| &r.sha);
    Ok(Json(json!({
        "name": site.name,
        "site": site.domain,
        "health_path": site.health_path,
        "server": site.server.name,
        "branch": site.branch,
        "repository": site.repository,
        "sha": &sha,
        "message": message,
        "release_id": release_id,
        "artifact_id": artifact_id,
        "repeated": release_id.is_some_and(|id| repeated.contains(&id)),
        "live_id": site.current_release_id,
        "builds_on": if on_server { "server" } else { "github" },
        "tries_first": deployments::tries_first(&site.server, site),
        "redeploy": !on_server && release_id.is_some() && release_id == site.current_release_id,
        // A new release, which can differ from the live one: other commands, another PHP.
        "rebuild": on_server && live == Some(&sha),
        "live_sha": live,
        "release_unknown": site.release_unknown(),
        "rolled_back_at": rolled_back_at,
        "failed_at": failed_at,
        "failed_step": failed_step,
    })))
}

async fn preview_commit(found: Found, site: &Site, github: &GitHub, on_server: bool) -> (String, String, Option<u64>) {
    match found {
        Found::Release(release) => {
            let message = github.commit_message(site, &release).await;
            let artifact_id = release.build_id.filter(|_| !on_server);
            (release.sha, message, artifact_id)
        }
        Found::Build(build) => (build.sha, build.message, Some(build.artifact.id)),
        Found::Commit(commit) => (commit.sha, commit.message, None),
    }
}

pub mod domain {
    use super::*;

    /// Where the main domain leads, or null when nobody can say or it does not matter. An answer can take seconds,
    /// so the window asks for it beside the plan and does not wait.
    pub async fn show(
        Authenticated(user): Authenticated<User>,
        site: Site,
        resolver: Inject<dyn dns::Resolver>,
    ) -> laravel::Result<Json<Option<dns::DnsStatus>>> {
        user.authorize(SitePolicy::deploy, &site).await?;
        // A site that is up is reached, whatever stands in front of it.
        if site.status == SiteStatus::Up {
            return Ok(Json(None));
        }
        let server = Server::find_or_fail(site.server_id).await?.public_addresses();
        Ok(Json(match dns::status(&*resolver, &site.domain, &server).await {
            Ok(found) if found.status == "matches" => Some(found),
            Ok(found) => site_domains::leads_away(&site, found).await?,
            Err(_) => None,
        }))
    }
}

fn attempt_of(build: &LatestBuild) -> deployments::Build {
    deployments::Build {
        run_id: build.run_id,
        run_attempt: build.run_attempt,
        started_at: build.started_at,
        received_at: build.finished_at,
        found: None,
    }
}

fn no_branch(site: &Site) -> String {
    format!("{} has no branch {}.", site.repository, site.branch)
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
    /// As the review said it.
    #[validate(one_of([BuildsOn::Github, BuildsOn::Server]))]
    pub builds_on: Option<BuildsOn>,
}

async fn check_live(site: &mut Site, input: &DeploySite) -> laravel::Result<()> {
    crate::actions::site_move::check(site, "deploy").await?;
    if let Err(error) = deployments::check_build_place(site) {
        invalid!(deploy => error.to_string());
    }
    site.load(Site::current_release).await?;
    if site.current_release.as_ref().map(|r| &r.sha) != input.live_sha.as_ref()
        || (input.live_id.is_some() && site.current_release_id != input.live_id)
        || (input.live_id.is_none() && site.current_release.as_ref().is_some_and(|r| r.build_id.is_some()))
    {
        invalid!(deploy => "The live release changed. Review the deploy again.");
    }
    Ok(())
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    github: Inject<GitHub>,
    Valid(input): Valid<DeploySite>,
) -> laravel::Result<Redirect> {
    check_live(&mut site, &input).await?;
    if input.chosen != Some(true) && input.branch.as_ref() != Some(&site.branch) {
        invalid!(deploy => ANOTHER_BRANCH);
    }
    let changed = |builds_on| input.builds_on.is_some_and(|reviewed| reviewed != builds_on);
    let newest_commit = input.release_id.is_none() && input.artifact_id.is_none();
    if newest_commit && server_builds::builds_here(&site) {
        if changed(BuildsOn::Server) {
            invalid!(deploy => server_builds::SiteChanged.to_string());
        }
        let head = match github.branch_head(&site).await {
            Ok(Some(head)) => head,
            Ok(None) => invalid!(deploy => no_branch(&site)),
            Err(error) => invalid!(deploy => format!("Could not read the branch. {error}")),
        };
        if head.sha != input.sha {
            invalid!(deploy => "The branch has a newer commit. Review the deploy again.");
        }
        let begun = Box::pin(server_builds::deploy(&site, head, Trigger::Manual, Actor::User(&user))).await;
        return started(&input.sha[..7], begun);
    }
    if newest_commit && changed(BuildsOn::Github) {
        invalid!(deploy => server_builds::SiteChanged.to_string());
    }
    let query = site.releases().filter(Release::sha.eq(&input.sha));
    let mut verified = false;
    let release = if let Some(id) = input.release_id {
        let Some(release) = query.filter(Release::id.eq(id)).first().await? else {
            invalid!(deploy => "The build changed. Review the deploy again.");
        };
        release
    } else {
        // The server numbers its own builds, so such a number is never one of GitHub.
        let query = query.filter(Release::built_here.eq(false));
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
            let release = deployments::release_of(
                &site,
                &build.sha,
                &build.message,
                build.installation_id,
                attempt_of(&build),
                &build.artifact,
            );
            match Box::pin(release).await {
                Ok(release) => release,
                Err(error) => return started(&input.sha, Err(error)),
            }
        }
    };
    if changed(if release.is_gone() {
        BuildsOn::Server
    } else {
        BuildsOn::Github
    }) {
        invalid!(deploy => "The build changed. Review the deploy again.");
    }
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
    let begun = if release.is_gone() {
        Box::pin(server_builds::again(
            &site,
            &release,
            Trigger::Manual,
            actor,
            Help::Nothing,
        ))
        .await
    } else if chosen {
        Box::pin(deployments::deploy(&site, &release, Trigger::Manual, actor)).await
    } else {
        Box::pin(deployments::deploy_suggested(&site, &release, actor)).await
    };
    started(release.short_sha(), begun)
}

fn started(sha: &str, begun: laravel::Result<Deployment>) -> laravel::Result<Redirect> {
    let deployment = match begun {
        Err(error) if error.is::<deployments::NoLongerWanted>() || error.is::<deployments::NotForThisSite>() => {
            invalid!(deploy => ANOTHER_BRANCH)
        }
        Err(error)
            if error.is::<SiteBusy>()
                || error.is::<NotSetUp>()
                || error.is::<deployments::ReleaseChanged>()
                || error.is::<deployments::NewerBuildLive>()
                || error.is::<deployments::LiveUnknown>()
                || error.is::<server_builds::NewerCommit>()
                || error.is::<server_builds::SiteChanged>() =>
        {
            invalid!(deploy => error.to_string())
        }
        result => result?,
    };
    inertia::flash("started", format!("Deploying {sha}. This page shows each step."))?;
    Ok(redirect!(handlers::deployments::show, &deployment))
}
