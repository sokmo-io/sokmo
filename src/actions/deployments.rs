use laravel::db::Builder;
use laravel::model::{create, update};
use laravel::time::{Timestamp, ToSpan};
use laravel::{cache, db};
use serde_json::json;
use sokmo_engine::trial::TRY_RELEASE_AGENT;

use crate::jobs::RunDeployment;
use crate::models::{
    ActorType, AuditLog, BuildCommands, Deployment, DeploymentStatus, DeploymentStep, OUT_OF_REACH, Release, Runtime,
    Server, ServerStatus, SetupStatus, Site, SiteSetup, StepStatus, Trigger, User,
};

/// The steps of a deploy as `(key, label)`, in the engine's order (`sokmo_engine::DeployPlan`). A site that
/// [`tries_first`] has [`TRY_NEW`] before the switch...
pub const DEPLOY_STEPS: [(&str, &str); 8] = [
    ("download", "Download the release"),
    ("link_shared", "Link .env and storage"),
    ("migrate", "Run migrations"),
    ("switch", "Switch to the new release"),
    ("restart", "Restart the app and workers"),
    ("schedule_interrupt", "Interrupt the scheduler"),
    ("health_check", "Check the site is up"),
    (ROLLBACK_IF_FAILED, "Roll back if anything failed"),
];

/// The release answers beside the live one first, in a deploy and in a rollback...
pub const TRY_NEW: (&str, &str) = ("try_release", "Try the new release");
pub const TRY_CHOSEN: (&str, &str) = ("try_release", "Try the chosen release");

/// The commands that somebody wrote for the site, see [`own_commands`]...
pub const BEFORE_LIVE: (&str, &str) = ("before_live", "Run your command before going live");
pub const AFTER_LIVE: (&str, &str) = ("after_live", "Run your command after going live");

/// The steps of a rollback to a kept release (`sokmo_engine::RollbackPlan`). A site that [`tries_first`]
/// has [`TRY_CHOSEN`] before the switch...
pub const ROLLBACK_STEPS: [(&str, &str); 4] = [
    ("switch", "Switch to the chosen release"),
    ("restart", "Restart the app and workers"),
    ("schedule_interrupt", "Interrupt the scheduler"),
    ("health_check", "Check the site is up"),
];

/// The key of the deploy step that only runs when a step after the switch failed...
pub const ROLLBACK_IF_FAILED: &str = "rollback";

/// A deploy fetches a release; a rollback uses one that the server still has. Every run has its steps from the
/// moment it is queued, so one without any says nothing about a rollback, and counts as a deploy.
pub fn is_rollback(steps: &[DeploymentStep]) -> bool {
    !steps.is_empty() && !steps.iter().any(|step| step.key == DEPLOY_STEPS[0].0)
}

/// Whether a release of this site has to answer on its server before visitors get it. Only the agent can
/// run a second PHP for that.
pub fn tries_first(server: &Server, site: &Site) -> bool {
    site.runtime == Runtime::Php && super::log_sources::has_agent(server, TRY_RELEASE_AGENT)
}

/// The steps of a deploy of this site, in the engine's order.
fn deploy_steps(server: &Server, site: &Site) -> Vec<(&'static str, &'static str)> {
    let mut steps = with_trial(DEPLOY_STEPS.to_vec(), TRY_NEW, server, site);
    let mut insert = |before: &str, step| {
        let at = steps.iter().position(|(key, _)| *key == before).unwrap_or(steps.len());
        steps.insert(at, step);
    };
    let (before_live, after_live) = own_commands(site.runtime, site.build_commands.as_deref());
    if before_live.is_some() {
        insert(
            if tries_first(server, site) { TRY_NEW.0 } else { "switch" },
            BEFORE_LIVE,
        );
    }
    if after_live.is_some() {
        insert(ROLLBACK_IF_FAILED, AFTER_LIVE);
    }
    steps
}

fn with_trial(
    mut steps: Vec<(&'static str, &'static str)>,
    trial: (&'static str, &'static str),
    server: &Server,
    site: &Site,
) -> Vec<(&'static str, &'static str)> {
    if tries_first(server, site) {
        let switch = steps.iter().position(|(key, _)| *key == "switch").unwrap_or_default();
        steps.insert(switch, trial);
    }
    steps
}

/// The commands that somebody wrote for before and after a release goes live.
pub fn own_commands(runtime: Runtime, own: Option<&BuildCommands>) -> (Option<String>, Option<String>) {
    match own {
        Some(own) if runtime == Runtime::Php => (own.before_live.clone(), own.after_live.clone()),
        _ => (None, None),
    }
}

/// Who asked for a deploy or rollback. It names the deployment's actor...
#[derive(Clone, Copy)]
pub enum Actor<'a> {
    /// A person in the panel. Their request is written to the audit log here.
    User(&'a User),
    /// An agent's access token, by name. The MCP server writes its own audit entry for the call.
    Agent(&'a str),
    /// A GitHub webhook delivery.
    GitHub,
}

impl Actor<'_> {
    pub fn name(&self) -> &str {
        match self {
            Actor::User(user) => &user.name,
            Actor::Agent(name) => name,
            Actor::GitHub => "GitHub",
        }
    }
}

/// The site already has a deploy queued or running; only one runs at a time...
#[derive(Debug, thiserror::Error)]
pub enum SiteBusy {
    #[error("A deploy, setup or command is in progress for this site. Wait for it to finish.")]
    Work,
    #[error("The database of this site is being switched. Try again when that is done.")]
    Switch,
}

/// The site has no release yet and its first setup is not done, so a deploy has nothing to run on.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotSetUp(&'static str);

/// This one would put old code back. The newer build is live, or was before somebody went back, or is on its way.
#[derive(Debug, thiserror::Error)]
#[error("A newer build was deployed already, or is on its way. To deploy this one, start its run again on GitHub.")]
pub struct NewerBuildLive;

/// The site changed after the caller had read it, so a build of GitHub is not for it any more.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotForThisSite(pub &'static str);

impl NotForThisSite {
    pub const SERVER_BUILDS: &str = "The server of the site builds it now.";
    pub const OTHER_BRANCH: &str = "The site deploys another branch now.";
}

/// The server did not say yet which release is live, so Deploy now offers no new build. A saved build does not say when
/// its run began, so nobody can compare it with what is perhaps live.
#[derive(Debug, thiserror::Error)]
#[error(
    "Sokmo is still asking the server which release is live, so it does not know yet whether the newest build is newer. \
     Try again in a few minutes, or choose a release under Deployments."
)]
pub struct LiveUnknown;

/// The server of the site built what went live, and nobody knows whether this run began before that.
#[derive(Debug, thiserror::Error)]
#[error(
    "This may be older than what the server built last, because its start time is missing. Press Deploy now to deploy \
     it."
)]
pub struct AgeUnknown;

/// Somebody chose another branch while a person looked at this build. Or the panel found the build by asking, and
/// meanwhile somebody deployed it or went back.
#[derive(Debug, thiserror::Error)]
#[error("Somebody chose another release or branch after this build.")]
pub struct NoLongerWanted;

/// Why the site cannot have its first deploy yet. A live site keeps its releases while new settings
/// are set up.
pub fn check_set_up(site: impl Into<SiteSetup>) -> Result<(), NotSetUp> {
    let site = site.into();
    match site.setup_status {
        _ if site.removal_begun == Some(true) => Err(NotSetUp(Site::FINISH_REMOVAL)),
        _ if site.current_release_id.is_some() => Ok(()),
        SetupStatus::Ok => login_reason(site).map_or(Ok(()), |reason| Err(NotSetUp(reason))),
        SetupStatus::Failed => Err(NotSetUp(
            "The setup of this site failed. Fix it on the site page, then deploy.",
        )),
        SetupStatus::Pending | SetupStatus::Running => {
            Err(NotSetUp("This site is still being set up. Deploy when that is done."))
        }
    }
}

/// Why a site whose setup ended well needs another one: a deletion closed the login of its database and then stopped.
pub fn login_reason(site: impl Into<SiteSetup>) -> Option<&'static str> {
    let site = site.into();
    site.login_missing().then_some(if site.database_login_unsure {
        "Sokmo cannot confirm that this site can use its database. Run its setup again on the site page, then deploy."
    } else {
        "This site has no database until its setup runs again. Run it on the site page, then deploy."
    })
}

#[derive(Debug, thiserror::Error)]
#[error("The release changed. Reload the site and review the target again.")]
pub struct ReleaseChanged;

/// A rollback runs no migrations and stays also when the health check fails, so it goes only to a
/// release that worked.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RollbackRefused(String);

/// A release is eligible until tried, then only if its latest attempt succeeded here. One that was skipped
/// because of a newer build is never tried, and a person has to start its run again.
pub async fn deploy_target(site: &Site) -> laravel::Result<Option<Release>> {
    deploy_target_without(site, &[]).await
}

/// [`deploy_target`], when the branch has lost the commits of these releases.
pub async fn deploy_target_without(site: &Site, gone: &[u64]) -> laravel::Result<Option<Release>> {
    let latest = site
        .deployments()
        .group_by([Deployment::release_id])
        .select_column(Deployment::id.max());
    let unavailable = site
        .deployments()
        .filter(Deployment::id.is_in(latest) & Deployment::status.ne(DeploymentStatus::Succeeded))
        .filter(Deployment::cause.is_null() | Deployment::cause.ne(OUT_OF_REACH))
        .select_column(Deployment::release_id);
    // After the site changed to another branch, the old one's builds are only for going back.
    let of_branch = || {
        site.releases()
            .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
            .filter(on_offer())
    };
    let went_live = site
        .deployments()
        .filter(went_live(site))
        .select_column(Deployment::release_id);
    let newest_live = of_branch()
        .filter(Release::id.is_in(went_live) & Release::github_run_id.is_not_null())
        .order_by(Release::github_run_id.desc())
        .first()
        .await?
        .and_then(|release| release.github_run_id);
    let tried = site.deployments().select_column(Deployment::release_id);
    let mut eligible = of_branch()
        .filter(Release::id.is_not_in(unavailable) & Release::id.is_not_in(gone.to_vec()))
        .filter(Release::outdated.eq(false) | Release::id.is_in(tried));
    if let Some(live) = live_of_branch(site).await? {
        let mut newer = Release::id.ge(live.id);
        if let Some(run) = live.github_run_id {
            newer |= Release::github_run_id.gt(run);
        }
        eligible = eligible.filter(newer);
    }
    if let Some(newest_live) = newest_live {
        let tried = site.deployments().select_column(Deployment::release_id);
        eligible = eligible.filter(
            Release::id.is_in(tried) | Release::github_run_id.is_null() | Release::github_run_id.ge(newest_live),
        );
    }

    let newest = eligible
        .order_by(Release::created_at.desc())
        .order_by(Release::id.desc());
    let build = newest
        .clone()
        .filter(Release::github_artifact_id.is_not_null() | Release::github_run_id.is_not_null())
        .first()
        .await?;
    if build.is_some() {
        return Ok(build);
    }
    // Legacy releases may still need their artifact IDs resolved through GitHub.
    newest.first().await
}

/// GitHub has no copy of what a server built, so it is there only while the server keeps it.
fn on_offer() -> db::Condition {
    Release::built_here.eq(false) | Release::kept_position.is_not_null()
}

/// The deploys whose release went live. One that failed after its switch because of the server, or because visitors do
/// not reach it, stays live and says so itself. The live release counts whatever became of its deploy, and so does one that a later deploy found live. That is
/// saved when the later one is queued, so it is there also when a worker died.
pub(super) fn went_live(site: &Site) -> db::Condition {
    let went_live = Deployment::worked()
        | db::raw!(
            "(deployments.status = 'failed' AND deployments.cause = 'server' AND EXISTS (
                SELECT 1 FROM deployment_steps AS step
                WHERE step.deployment_id = deployments.id AND step.key = 'switch' AND step.status = 'ok'))"
        )
        | db::raw!(
            "EXISTS (SELECT 1 FROM deployments AS later
                     WHERE later.previous_release_id = deployments.release_id AND later.id > deployments.id)"
        );
    match site.current_release_id {
        Some(live) => went_live | Deployment::release_id.eq(live),
        None => went_live,
    }
}

/// The live release, when it is of the branch of now and Sokmo knows who built it. What was built before it is old code.
/// Two builds of GitHub have runs to compare, because the message about the newer one can come first. Two attempts of
/// one run have only the order in which they came.
async fn live_of_branch(site: &Site) -> laravel::Result<Option<Release>> {
    let Some(live) = site.current_release_id else {
        return Ok(None);
    };
    site.releases()
        .filter(Release::id.eq(live))
        .filter(Release::built_here.eq(true) | Release::github_run_id.is_not_null())
        .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
        .first()
        .await
}

/// Whether this release was built before the live one of the branch. Sokmo can hear of an old run only after the newer
/// code went live, and marks its release then.
pub async fn is_before_live(site: &Site, release: &Release) -> laravel::Result<bool> {
    let Some(live) = live_of_branch(site).await?.filter(|live| live.id != release.id) else {
        return Ok(false);
    };
    let older_run = live.github_run_id.is_none() || release.github_run_id <= live.github_run_id;
    Ok(older_run && (release.id < live.id || release.outdated))
}

/// The newest build of the site's branch that was deployed, whatever became of it.
pub async fn last_tried(site: &Site) -> laravel::Result<Option<Release>> {
    let tried = site.deployments().select_column(Deployment::release_id);
    site.releases()
        .filter(Release::id.is_in(tried))
        .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
        .filter(on_offer())
        .order_by(Release::created_at.desc())
        .order_by(Release::id.desc())
        .first()
        .await
}

/// The deploys and rollbacks of a site that did something on its server. One that failed before its first
/// step says nothing about its release: the server did not answer, or no worker took the job. What a lost
/// worker did is not known, so that counts. The clean-up of old deploys (`retention.rs`) has the same rule.
fn began(site: &Site) -> Builder<Deployment> {
    site.deployments().filter(db::raw!(
        "NOT (deployments.status = 'failed' AND (
            SELECT bool_and(step.started_at IS NULL AND (step.status = 'skipped'
                       OR step.status = 'failed' AND step.duration_ms IS NOT DISTINCT FROM 0))
                   AND (deployments.started_at IS NULL OR bool_or(step.status = 'failed'))
            FROM deployment_steps AS step WHERE step.deployment_id = deployments.id
        ) IS TRUE)"
    ))
}

/// The deploys that can have changed what is live: [`began`], without those that ended before their switch and those
/// whose build somebody stopped. Only a worker that came to the end of a step saves how long it took, so a lost one
/// still counts.
fn may_have_switched(site: &Site) -> Builder<Deployment> {
    began(site).filter(Deployment::build_stopped.eq(false)).filter(db::raw!(
        "NOT (deployments.status = 'failed' AND EXISTS (
            SELECT 1 FROM deployment_steps AS step
            JOIN deployment_steps AS later ON later.deployment_id = step.deployment_id AND later.position > step.position
            WHERE step.deployment_id = deployments.id AND step.status = 'failed' AND step.duration_ms IS NOT NULL
              AND later.key = 'switch'
        ))"
    ))
}

/// The releases a rollback can go to, newest first: those on the server, other than the live one, whose
/// last deploy here worked.
pub async fn rollback_choices(site: &Site) -> laravel::Result<Vec<Release>> {
    choices_of(site, super::releases::kept(site).await?).await
}

async fn choices_of(site: &Site, mut candidates: Vec<Release>) -> laravel::Result<Vec<Release>> {
    candidates.retain(|release| Some(release.id) != site.current_release_id);
    if candidates.is_empty() {
        return Ok(candidates);
    }
    let last_attempts = began(site)
        .filter(Deployment::release_id.is_in(candidates.iter().map(|r| r.id).collect::<Vec<_>>()))
        .group_by([Deployment::release_id])
        .select_column(Deployment::id.max());
    let healthy = site
        .deployments()
        .filter(Deployment::id.is_in(last_attempts) & Deployment::worked())
        .pluck(Deployment::release_id)
        .await?;
    candidates.retain(|release| healthy.contains(&release.id));
    Ok(candidates)
}

/// The rollback on offer: the newest choice, but never one that a rollback just left. Rolling back twice
/// must not bring the bad release back.
pub async fn rollback_target(site: &Site) -> laravel::Result<Option<Release>> {
    if site.current_release_id.is_none() {
        return Ok(None);
    }
    target_of(site, rollback_choices(site).await?).await
}

/// [`rollback_target`] for the page of a site. The rollback itself looks again.
pub async fn rollback_on_page(site: &Site) -> laravel::Result<Option<Release>> {
    if site.current_release_id.is_none() {
        return Ok(None);
    }
    let kept = super::releases::kept_on_page(site.id).await?;
    target_of(site, choices_of(site, kept.to_vec()).await?).await
}

async fn target_of(site: &Site, choices: Vec<Release>) -> laravel::Result<Option<Release>> {
    if choices.is_empty() {
        return Ok(None);
    }
    let left = left_by_rollback(site).await?;
    Ok(choices.into_iter().find(|release| !left.contains(&release.id)))
}

async fn why_no_rollback(site: &Site, release: &Release) -> laravel::Result<RollbackRefused> {
    let last = began(site)
        .filter(Deployment::release_id.eq(release.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let Some(last) = last else {
        return Ok(RollbackRefused(
            "This release was never deployed on this site. Deploy it instead.".to_owned(),
        ));
    };
    let step = last
        .steps()
        .filter(DeploymentStep::status.eq(StepStatus::Failed))
        .order_by(DeploymentStep::position)
        .value(DeploymentStep::label)
        .await?;
    Ok(RollbackRefused(match step {
        Some(step) => format!("The deploy of this release failed at: {step}. Deploy it again instead."),
        None => "The last deploy of this release did not succeed. Deploy it again instead.".to_owned(),
    }))
}

/// The releases a rollback replaced, until a deploy puts them live again.
async fn left_by_rollback(site: &Site) -> laravel::Result<Vec<u64>> {
    let site_id = i64::try_from(site.id)?;
    let download = DEPLOY_STEPS[0].0;
    let rows: Vec<(i64,)> = db::query!(
        "SELECT DISTINCT away.previous_release_id FROM deployments away
         WHERE away.site_id = {site_id} AND (away.status = 'succeeded' OR away.cause = {OUT_OF_REACH})
           AND away.previous_release_id IS NOT NULL
           AND EXISTS (SELECT 1 FROM deployment_steps WHERE deployment_id = away.id)
           AND NOT EXISTS (SELECT 1 FROM deployment_steps WHERE deployment_id = away.id AND key = {download})
           AND NOT EXISTS (
               SELECT 1 FROM deployments back
               WHERE back.site_id = away.site_id AND back.release_id = away.previous_release_id
                 AND (back.status = 'succeeded' OR back.cause = {OUT_OF_REACH}) AND back.id > away.id
           )"
    )
    .select_as()
    .await?;
    Ok(rows.into_iter().map(|(id,)| id.cast_unsigned()).collect())
}

/// One attempt of a GitHub Actions run. A re-run by the user is a new attempt, so a new build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    pub run_id: u64,
    pub run_attempt: u64,
    /// When this attempt began, if GitHub said it.
    pub started_at: Option<Timestamp>,
    /// When GitHub's message about it arrived, if known.
    pub received_at: Option<Timestamp>,
    /// The panel found it by asking, without a message. See [`super::missed_builds`].
    pub found: Option<FoundBuild>,
}

/// What the panel saw when it found a build by asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FoundBuild {
    pub artifact_id: u64,
    pub made_at: Timestamp,
}

#[derive(Clone, Copy)]
enum Operation {
    Deploy(Option<Build>),
    /// A build that Sokmo offered and a person confirmed. It is for the branch that both saw.
    Suggested,
    Rollback,
}

/// Queues a deploy of the release. Fails with [`SiteBusy`] while another deploy of the site is queued or running...
pub async fn deploy(site: &Site, release: &Release, trigger: Trigger, actor: Actor<'_>) -> laravel::Result<Deployment> {
    let previous = replaced_release(site, release).await?;

    start(
        site,
        release,
        previous.as_ref(),
        trigger,
        actor,
        Operation::Deploy(None),
    )
    .await
}

/// Like [`deploy`], for the build that Deploy now offered. Fails with [`NoLongerWanted`] when somebody chose another
/// branch since `site` was read.
pub async fn deploy_suggested(site: &Site, release: &Release, actor: Actor<'_>) -> laravel::Result<Deployment> {
    let previous = replaced_release(site, release).await?;

    start(
        site,
        release,
        previous.as_ref(),
        Trigger::Manual,
        actor,
        Operation::Suggested,
    )
    .await
}

/// Like [`deploy`], for a GitHub build. A build the site already deployed returns that deployment.
pub async fn deploy_build(site: &Site, release: &Release, build: Build) -> laravel::Result<Deployment> {
    let previous = replaced_release(site, release).await?;
    let operation = Operation::Deploy(Some(build));

    start(
        site,
        release,
        previous.as_ref(),
        Trigger::Push,
        Actor::GitHub,
        operation,
    )
    .await
}

/// The deployment the build already started on the site. While it is still queued its job is sent
/// again, in case it never reached the queue; `RunDeployment` ignores a second copy.
pub async fn resume_build(site: &Site, build: Build) -> laravel::Result<Option<Deployment>> {
    let started = site
        .deployments()
        .filter(Deployment::github_run_id.eq(build.run_id) & Deployment::github_run_attempt.eq(build.run_attempt))
        .first()
        .await?;
    if let Some(deployment) = &started
        && deployment.status == DeploymentStatus::Queued
    {
        RunDeployment {
            deployment: deployment.clone(),
        }
        .dispatch()
        .await?;
    }

    Ok(started)
}

/// Whether a newer build of the site's branch went live or is on its way, so that this one came too late. A person who
/// starts an old build again on GitHub wants it: then only what went live after that counts, also when its
/// deploy had begun before.
async fn newer_build_deployed(site: &Site, build: Build) -> laravel::Result<bool> {
    // GitHub gives the job of an earlier attempt the artifact of the last one, which had its turn.
    let next_attempt = site
        .deployments()
        .filter(Deployment::github_run_id.eq(build.run_id) & Deployment::github_run_attempt.gt(build.run_attempt));
    if next_attempt.exists().await? {
        return Ok(true);
    }
    let newer = site
        .releases()
        .filter(Release::github_run_id.gt(build.run_id))
        .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
        .select_column(Release::id);
    let mut went_live = went_live(site);
    if build.run_attempt > 1 {
        let Some(received_at) = build.received_at else {
            return Ok(false);
        };
        went_live &= Deployment::finished_at.ge(received_at);
    }
    may_have_switched(site)
        .filter(Deployment::release_id.is_in(newer))
        .filter(went_live | is_active())
        .exists()
        .await
}

/// Whether what the site's server built after this run began went live, or is on its way. A release of the server has
/// no run to compare with. When nobody knows when the run began, such as one that a panel from before queued, every
/// release of the server counts: a person can still deploy the run.
async fn server_built_since(site: &Site, build: Build) -> laravel::Result<bool> {
    let mut newer = site
        .releases()
        .filter(Release::built_here.eq(true) & Release::branch.eq(site.branch.as_str()));
    if let Some(started_at) = build.started_at {
        newer = newer.filter(Release::created_at.ge(started_at));
    }
    site.deployments()
        .filter(Deployment::release_id.is_in(newer.select_column(Release::id)))
        .filter(went_live(site) | is_active())
        .exists()
        .await
}

/// Whether the last deploy may have put newer code live. The server did not say yet which release is live, so the build
/// waits for that. Its job has an end, and says then that the build was not deployed.
async fn may_be_older(site: &Site, build: Build) -> laravel::Result<bool> {
    if !site.release_unknown() {
        return Ok(false);
    }
    let last = may_have_switched(site).order_by(Deployment::id.desc()).first().await?;
    let perhaps = Site {
        current_release_id: last.map(|last| last.release_id),
        ..site.clone()
    };
    Ok(newer_build_deployed(&perhaps, build).await?
        || server_built_since(&perhaps, build).await?
        || match build.found {
            Some(found) => started_again_since(&perhaps, found).await?,
            None => false,
        })
}

/// The live release. While nobody knows which one it is: the last that surely went live, and the one of the last deploy
/// that can have changed that.
pub async fn perhaps_live(site: &Site) -> laravel::Result<Vec<Release>> {
    let ids = if let Some(live) = site.current_release_id {
        vec![live]
    } else if site.release_unknown() {
        let before = site.deployments().filter(went_live(site));
        let before = before.order_by(Deployment::id.desc()).first().await?;
        let last = may_have_switched(site).order_by(Deployment::id.desc()).first().await?;
        before.into_iter().chain(last).map(|deploy| deploy.release_id).collect()
    } else {
        return Ok(Vec::new());
    };
    site.releases().filter(Release::id.is_in(ids)).get().await
}

/// Whether Deploy now may not offer this build: newer code is live, or on its way. One whose age nobody knows may be
/// offered, and its reason says so.
pub async fn is_old_code(site: &Site, build: Build) -> laravel::Result<bool> {
    Ok(newer_build_deployed(site, build).await?
        || (build.started_at.is_some() && server_built_since(site, build).await?))
}

/// Whether Deploy now has to wait for the server before it offers this release. One that was deployed before is no new
/// build: a person sees what became of it.
pub async fn waits_for_live(site: &Site, release: &Release) -> laravel::Result<bool> {
    Ok(site.release_unknown() && !was_tried(site, release).await?)
}

/// The release of a GitHub build. Its row and the answer whether it is old code are saved together, so nobody is
/// offered one before that is decided. Each try of its job decides again, until a deploy of it begins. Fails with
/// [`NotForThisSite`] when somebody chose another branch since `site` was read.
pub async fn release_of(
    site: &Site,
    sha: &str,
    message: &str,
    installation_id: u64,
    build: Build,
    artifact: &sokmo_github::Artifact,
) -> laravel::Result<Release> {
    db::transaction(async |_| {
        let locked = Site::query().lock_for_update().find_or_fail(site.id).await?;
        if locked.branch != site.branch {
            return Err(NotForThisSite(NotForThisSite::OTHER_BRANCH).into());
        }
        let mut release = Release::for_artifact(
            site,
            sha,
            message,
            installation_id,
            build.run_id,
            build.started_at,
            artifact,
        )
        .await?;
        // Only what is known. What is perhaps live is asked again each time.
        let outdated = is_old_code(&locked, build).await?;
        if release.outdated != outdated && !was_tried(&locked, &release).await? {
            update!(release { outdated }).await?;
        }
        Ok(release)
    })
    .await
}

async fn was_tried(site: &Site, release: &Release) -> laravel::Result<bool> {
    site.deployments()
        .filter(Deployment::release_id.eq(release.id))
        .exists()
        .await
}

/// Whether a run that a person started again was built after this one, and went live.
async fn started_again_since(site: &Site, found: FoundBuild) -> laravel::Result<bool> {
    let later = site
        .releases()
        .filter(Release::github_artifact_id.gt(found.artifact_id))
        .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
        .select_column(Release::id);
    site.deployments()
        .filter(Deployment::release_id.is_in(later) & Deployment::github_run_attempt.gt(1_u64))
        .filter(went_live(site))
        .exists()
        .await
}

async fn replaced_release(site: &Site, release: &Release) -> laravel::Result<Option<Release>> {
    match site.current_release_id {
        Some(id) if id != release.id => Release::find(id).await,
        _ => Ok(None),
    }
}

/// Queues a switch back to a kept release. Migrations are not reversed...
pub async fn rollback(site: &Site, release: &Release, actor: Actor<'_>) -> laravel::Result<Deployment> {
    let previous = match site.current_release_id {
        Some(id) => Release::find(id).await?,
        None => None,
    };
    let trigger = match actor {
        Actor::Agent(_) => Trigger::Mcp,
        Actor::User(_) | Actor::GitHub => Trigger::Manual,
    };

    start(site, release, previous.as_ref(), trigger, actor, Operation::Rollback).await
}

pub(super) async fn record_queued(
    site: &Site,
    release: &Release,
    deployment: &Deployment,
    actor: Actor<'_>,
    action: &str,
    found: bool,
) -> laravel::Result<()> {
    let mut meta = json!({ "sha": release.sha, "deployment_id": deployment.id });
    if found {
        meta["reason"] = "Sokmo found this build when it asked GitHub for builds that did not go live.".into();
    }

    match actor {
        Actor::User(user) => {
            AuditLog::user(user, action, &site.domain, "queued", Some(meta)).await?;
        }
        Actor::GitHub => {
            create!(AuditLog {
                team_id: site.team_id,
                actor_type: ActorType::Github,
                actor_name: "GitHub",
                action,
                target: &site.domain,
                result: "queued",
                meta,
            })
            .await?;
        }
        Actor::Agent(_) => {}
    }

    Ok(())
}

// A command holds this through SSH. Deploys hold it only until the queued row is visible.
pub(super) fn release_lock(site: &Site) -> laravel::Result<cache::Lock> {
    cache::lock(&format!("site:release:{}", site.public_id), 2.minutes())
}

/// The same lock, for as long as the restarts of the web server and the workers may take.
pub(crate) fn restart_lock(site: &Site) -> laravel::Result<cache::Lock> {
    cache::lock(&format!("site:release:{}", site.public_id), 7.minutes())
}

pub(crate) async fn active(site: &Site) -> laravel::Result<bool> {
    site.deployments().filter(is_active()).exists().await
}

pub(super) fn is_active() -> db::Condition {
    Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running])
}

/// Whether something else than a deploy holds the site. Its setup shares the lock: it writes the units and
/// `.env` a deploy relies on.
pub(super) fn site_taken(server: &Server, site: &Site) -> bool {
    server.status != ServerStatus::Ready
        || server.switching_agent
        || site.environment_pending_at.is_some()
        || site.removing()
        || site.setup_status == SetupStatus::Running
}

/// The rows for the steps of a deploy, from 1 on.
pub(super) async fn add_steps(server: &Server, site: &Site, deployment: &Deployment) -> laravel::Result<()> {
    save_steps(deployment, deploy_steps(server, site)).await
}

/// The commands are filled in when the job builds the engine's plan.
async fn save_steps(deployment: &Deployment, steps: Vec<(&str, &str)>) -> laravel::Result<()> {
    for (position, (key, label)) in (1..).zip(steps) {
        create!(deployment.steps() {
            position,
            key,
            label,
            command: "",
        })
        .await?;
    }
    Ok(())
}

async fn start(
    site: &Site,
    release: &Release,
    previous: Option<&Release>,
    trigger: Trigger,
    actor: Actor<'_>,
    operation: Operation,
) -> laravel::Result<Deployment> {
    // Boxed: the lock and the transaction together overflow a worker's stack in debug builds.
    Box::pin(
        release_lock(site)?.get(async || Box::pin(enqueue(site, release, previous, trigger, actor, operation)).await),
    )
    .await?
    .ok_or_else(|| SiteBusy::Work.into())
}

async fn enqueue(
    site: &Site,
    release: &Release,
    previous: Option<&Release>,
    trigger: Trigger,
    actor: Actor<'_>,
    operation: Operation,
) -> laravel::Result<Deployment> {
    // Boxed, as in `start`.
    let work = Box::pin(async {
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Lock the site so two clicks cannot queue two deploys at once...
        let mut locked = Site::query()
            .filter(Site::id.eq(site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;

        if let Operation::Deploy(Some(build)) = operation
            && let Some(started) = resume_build(&locked, build).await?
        {
            return Ok(started);
        }

        if matches!(operation, Operation::Deploy(Some(_))) {
            if super::server_builds::builds_here(&locked) {
                return Err(NotForThisSite(NotForThisSite::SERVER_BUILDS).into());
            }
            if locked.branch != site.branch {
                return Err(NotForThisSite(NotForThisSite::OTHER_BRANCH).into());
            }
        }

        if site_taken(&server, &locked) || super::php_versions::site_busy(&locked).await? {
            return Err(SiteBusy::Work.into());
        }

        if let Operation::Deploy(Some(build)) = operation {
            if newer_build_deployed(&locked, build).await? {
                return Err(NewerBuildLive.into());
            }
            if server_built_since(&locked, build).await? {
                return Err(match build.started_at {
                    Some(_) => NewerBuildLive.into(),
                    None => AgeUnknown.into(),
                });
            }
        }
        // Nobody chose this build, so what a person did since it was found goes first.
        if let Operation::Deploy(Some(Build { found: Some(found), .. })) = operation
            && (found.made_at <= locked.builds_since
                || started_again_since(&locked, found).await?
                || was_tried(&locked, release).await?)
        {
            return Err(NoLongerWanted.into());
        }
        // Only after the reasons that no answer of the server changes.
        if let Operation::Deploy(Some(build)) = operation
            && may_be_older(&locked, build).await?
        {
            return Err(SiteBusy::Work.into());
        }
        // The build was compared with the branch from before, and its job can have found out since that it is old.
        if matches!(operation, Operation::Suggested) {
            if locked.branch != site.branch {
                return Err(NoLongerWanted.into());
            }
            if Release::find_or_fail(release.id).await?.outdated && !was_tried(&locked, release).await? {
                return Err(NewerBuildLive.into());
            }
            if waits_for_live(&locked, release).await? {
                return Err(LiveUnknown.into());
            }
        }
        // Its migrations would run in the database that the site is about to leave. A rollback has none.
        if !matches!(operation, Operation::Rollback) && super::restores::switching(&locked).await? {
            return Err(SiteBusy::Switch.into());
        }

        check_set_up(&locked)?;

        // Its server removed it meanwhile, and only a new build brings it back.
        let gone = release.built_here && !matches!(operation, Operation::Rollback) && {
            let now = Release::find_or_fail(release.id).await?;
            now.is_gone()
        };
        if gone
            || locked.current_release_id != site.current_release_id
            || (matches!(operation, Operation::Rollback)
                && (locked.current_release_id == Some(release.id)
                    || !locked
                        .releases()
                        .filter(Release::id.eq(release.id) & Release::kept_position.is_not_null())
                        .exists()
                        .await?))
            || (matches!(actor, Actor::User(_))
                && matches!(operation, Operation::Rollback)
                && rollback_target(&locked)
                    .await?
                    .is_none_or(|r| r.id != release.id || r.sha != release.sha))
        {
            return Err(ReleaseChanged.into());
        }
        if matches!(operation, Operation::Rollback)
            && !rollback_choices(&locked)
                .await?
                .iter()
                .any(|choice| choice.id == release.id)
        {
            return Err(why_no_rollback(&locked, release).await?.into());
        }

        let build = match operation {
            Operation::Deploy(build) => build,
            Operation::Suggested => None,
            Operation::Rollback => {
                // What was built before this would put back what the person leaves.
                update!(locked {
                    builds_since: laravel::now()
                })
                .await?;
                None
            }
        };
        let deployment = create!(Deployment {
            team_id: site.team_id,
            site,
            release,
            previous_release_id: previous.map(|previous| previous.id),
            was_live: locked.current_release_id == Some(release.id),
            trigger,
            github_run_id: build.map(|build| build.run_id),
            github_run_attempt: build.map(|build| build.run_attempt),
            build_commands: match operation {
                Operation::Deploy(_) | Operation::Suggested => locked.build_commands.as_deref().cloned(),
                Operation::Rollback => None,
            },
            actor: actor.name(),
        })
        .await?;

        let (action, steps) = match operation {
            Operation::Deploy(_) | Operation::Suggested => ("deploy", deploy_steps(&server, &locked)),
            Operation::Rollback => (
                "rollback",
                with_trial(ROLLBACK_STEPS.to_vec(), TRY_CHOSEN, &server, &locked),
            ),
        };
        save_steps(&deployment, steps).await?;
        record_queued(
            site,
            release,
            &deployment,
            actor,
            action,
            build.is_some_and(|build| build.found.is_some()),
        )
        .await?;

        RunDeployment {
            deployment: deployment.clone(),
        }
        .dispatch()
        .await?;

        Ok(deployment)
    });
    db::transaction(async move |_| work.await).await
}
