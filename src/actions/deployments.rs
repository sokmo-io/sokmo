use laravel::db::Builder;
use laravel::model::{create, update};
use laravel::time::{Timestamp, ToSpan};
use laravel::{cache, db};
use serde_json::json;
use sokmo_engine::trial::TRY_RELEASE_AGENT;

use crate::jobs::RunDeployment;
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, DeploymentStep, Release, Runtime, Server, ServerStatus,
    SetupStatus, Site, StepStatus, Trigger, User,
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

/// Whether a release of this site has to answer on its server before visitors get it. Only the agent can
/// run a second PHP for that.
pub fn tries_first(server: &Server, site: &Site) -> bool {
    site.runtime == Runtime::Php && super::log_sources::has_agent(server, TRY_RELEASE_AGENT)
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

/// The site already serves a newer build of its branch, so this one would put old code back.
#[derive(Debug, thiserror::Error)]
#[error("A newer build is live already.")]
pub struct NewerBuildLive;

/// Somebody chose another branch while GitHub answered about this build. Or the panel found the build by asking, and
/// meanwhile somebody deployed it, went back, or chose a branch.
#[derive(Debug, thiserror::Error)]
#[error("Somebody chose another release or branch after this build.")]
pub struct NoLongerWanted;

/// Why the site cannot have its first deploy yet. A live site keeps its releases while new settings
/// are set up.
pub fn check_set_up(site: &Site) -> Result<(), NotSetUp> {
    if site.current_release_id.is_some() {
        return Ok(());
    }
    match site.setup_status {
        SetupStatus::Ok => Ok(()),
        SetupStatus::Failed => Err(NotSetUp(
            "The setup of this site failed. Fix it on the site page, then deploy.",
        )),
        SetupStatus::Pending | SetupStatus::Running => {
            Err(NotSetUp("This site is still being set up. Deploy when that is done."))
        }
    }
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
/// because a newer build was live already is never tried, and a person has to choose it.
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
        .select_column(Deployment::release_id);
    // After the site changed to another branch, the old one's builds are only for going back.
    let of_branch = || {
        site.releases()
            .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
    };
    let went_live = site
        .deployments()
        .filter(Deployment::status.eq(DeploymentStatus::Succeeded))
        .select_column(Deployment::release_id);
    let newest_live = of_branch()
        .filter(Release::id.is_in(went_live) & Release::github_run_id.is_not_null())
        .order_by(Release::github_run_id.desc())
        .first()
        .await?
        .and_then(|release| release.github_run_id);
    let mut eligible = of_branch().filter(Release::id.is_not_in(unavailable) & Release::id.is_not_in(gone.to_vec()));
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

/// The newest build of the site's branch that was deployed, whatever became of it.
pub async fn last_tried(site: &Site) -> laravel::Result<Option<Release>> {
    let tried = site.deployments().select_column(Deployment::release_id);
    site.releases()
        .filter(Release::id.is_in(tried))
        .filter(Release::branch.eq(site.branch.as_str()) | Release::branch.is_null())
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

/// The releases a rollback can go to, newest first: those on the server, other than the live one, whose
/// last deploy here succeeded.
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
        .filter(Deployment::id.is_in(last_attempts) & Deployment::status.eq(DeploymentStatus::Succeeded))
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
         WHERE away.site_id = {site_id} AND away.status = 'succeeded' AND away.previous_release_id IS NOT NULL
           AND EXISTS (SELECT 1 FROM deployment_steps WHERE deployment_id = away.id)
           AND NOT EXISTS (SELECT 1 FROM deployment_steps WHERE deployment_id = away.id AND key = {download})
           AND NOT EXISTS (
               SELECT 1 FROM deployments back
               WHERE back.site_id = away.site_id AND back.release_id = away.previous_release_id
                 AND back.status = 'succeeded' AND back.id > away.id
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

/// Whether a newer build of the site's branch went live, so that this one came too late. A person who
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
    let mut deployed = site
        .deployments()
        .filter(Deployment::release_id.is_in(newer) & Deployment::status.eq(DeploymentStatus::Succeeded));
    if build.run_attempt > 1 {
        let Some(received_at) = build.received_at else {
            return Ok(false);
        };
        deployed = deployed.filter(Deployment::finished_at.ge(received_at));
    }
    deployed.exists().await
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
        .filter(Deployment::status.eq(DeploymentStatus::Succeeded))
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

async fn record_queued(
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
    site.deployments()
        .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
        .exists()
        .await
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
    db::transaction(async |_| {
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

        // Site setup shares the lock: it writes the units and `.env` a deploy relies on.
        let busy = server.status != ServerStatus::Ready
            || server.switching_agent
            || locked.environment_pending_at.is_some()
            || locked.removing()
            || locked.setup_status == SetupStatus::Running
            || super::php_versions::site_busy(&locked).await?;

        if busy {
            return Err(SiteBusy::Work.into());
        }

        if let Operation::Deploy(Some(build)) = operation
            && newer_build_deployed(&locked, build).await?
        {
            return Err(NewerBuildLive.into());
        }
        // The build was compared with the branch from before.
        if matches!(operation, Operation::Deploy(Some(_)) | Operation::Suggested) && locked.branch != site.branch {
            return Err(NoLongerWanted.into());
        }
        // Nobody chose this build, so what a person did since it was found goes first.
        if let Operation::Deploy(Some(Build { found: Some(found), .. })) = operation
            && (found.made_at <= locked.builds_since
                || started_again_since(&locked, found).await?
                || locked
                    .deployments()
                    .filter(Deployment::release_id.eq(release.id))
                    .exists()
                    .await?)
        {
            return Err(NoLongerWanted.into());
        }
        // Its migrations would run in the database that the site is about to leave. A rollback has none.
        if !matches!(operation, Operation::Rollback) && super::restores::switching(&locked).await? {
            return Err(SiteBusy::Switch.into());
        }

        check_set_up(&locked)?;

        if locked.current_release_id != site.current_release_id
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
            trigger,
            github_run_id: build.map(|build| build.run_id),
            github_run_attempt: build.map(|build| build.run_attempt),
            actor: actor.name(),
        })
        .await?;

        let (action, mut steps, trial) = match operation {
            Operation::Deploy(_) | Operation::Suggested => ("deploy", DEPLOY_STEPS.to_vec(), TRY_NEW),
            Operation::Rollback => ("rollback", ROLLBACK_STEPS.to_vec(), TRY_CHOSEN),
        };
        if tries_first(&server, &locked) {
            let switch = steps.iter().position(|(key, _)| *key == "switch").unwrap_or_default();
            steps.insert(switch, trial);
        }
        // The commands are filled in when the job builds the engine's plan...
        for (position, (key, label)) in (1..).zip(steps) {
            create!(deployment.steps() {
                position,
                key,
                label,
                command: "",
            })
            .await?;
        }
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
    })
    .await
}
