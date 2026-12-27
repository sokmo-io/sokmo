use laravel::config::Section;
use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use sokmo_engine::agent::{MIGRATE_LIVE_AGENT, SITE_ANSWER_AGENT};
use sokmo_engine::database::DatabaseKind;
use std::sync::Arc;

use sokmo_engine::{
    Cause, DeployOptions, DeployOutcome, DeployPlan, DomainProblem, HealthChecker, HealthError, HealthResponse,
    LiveRelease, PlannedStep, Release as EngineRelease, RollbackOutcome, RollbackPlan, run_deploy, run_rollback,
};

use crate::actions;
use crate::actions::deployments::DEPLOY_STEPS;
use crate::actions::domain_way::Way;
use crate::config::sokmo::Sokmo;
use crate::jobs::{FetchFavicon, NoteDeployChanges, ReadRelease};
use crate::models::{
    Deployment, DeploymentStatus, DeploymentStep, OUT_OF_REACH, Release, Runtime, Server, Site, SiteStatus, StepStatus,
};
use crate::services::commands::{self, Captured};
use crate::services::dns;
use crate::services::github::GitHub;
use crate::services::public_http::Resolver;
use crate::services::remote::{Connection, Remote};
use crate::services::step_log::{self, StepSink};
use crate::support::redact::Redactor;
use crate::support::writes::won;

/// Runs a queued deploy or rollback on the site's server with the `sokmo-engine` crate.
///
/// The engine streams each step's progress into `deployment_steps` while it runs. Afterwards the
/// site's current release and status follow from how the deploy ended.
#[derive(Queueable)]
pub struct RunDeployment {
    pub deployment: Deployment,
}

impl RunDeployment {
    /// Each step may use all of its own time. With both commands of the site that is 94 minutes, and more when it
    /// goes back after that. A deploy that ends here asks the server which release is live.
    pub const TIMEOUT_MINUTES: i64 = 95;
}

#[job(name = "deployments.run", queue = "high", tries = 1, timeout = RunDeployment::TIMEOUT_MINUTES.minutes())]
impl RunDeployment {
    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        github: Inject<GitHub>,
        resolver: Inject<Resolver>,
        dns: Inject<dyn dns::Resolver>,
        config: Section<Sokmo>,
    ) -> laravel::Result<()> {
        // Claim the deployment so a duplicate dispatch does nothing...
        let claim = laravel::str::uuid7();
        let now = laravel::now().timestamp();
        let claimed = update!(Deployment::query()
            .filter(Deployment::id.eq(self.deployment.id) & Deployment::status.eq(DeploymentStatus::Queued)) {
            status: DeploymentStatus::Running,
            claim_id: Some(claim),
            claimed_at: Some(now),
            // It began with the build when the server made the release.
            started_at: self.deployment.started_at.unwrap_or(now),
        })
        .await?;

        if !won(
            claimed,
            Deployment::query().filter(Deployment::claim_id.eq(claim) & Deployment::id.eq(self.deployment.id)),
        )
        .await?
        {
            return Ok(());
        }

        let mut deployment = Deployment::query()
            .with((Deployment::site.with(Site::server), Deployment::release))
            .find_or_fail(self.deployment.id)
            .await?;
        let mut site = Site::clone(&deployment.site);
        let mut server = Server::clone(&site.server);
        let mut release = Release::clone(&deployment.release);
        let resting_status = resting_status(&site);
        let unknown = site.release_unknown();

        update!(site {
            status: SiteStatus::Deploying
        })
        .await?;

        // The steps of a build come before the first one, and are done.
        let steps = deployment
            .steps()
            .filter(DeploymentStep::position.gt(0))
            .order_by(DeploymentStep::position)
            .get()
            .await?;
        let is_rollback = !steps.iter().any(|step| step.key == DEPLOY_STEPS[0].0);
        let mut sink = DeploymentSteps {
            deployment_id: deployment.id,
            release_id: release.id,
            steps,
            redactor: Redactor::for_deploy(&site, &deployment),
        };

        let own = deployment.build_commands.as_deref();
        let own = actions::deployments::own_commands(site.runtime, own);
        // Without migrations it does no harm to the two databases.
        let connection = if Box::pin(actions::restores::wait_for_switch(&site)).await? || is_rollback {
            remote.connect(&server).await
        } else {
            Err(laravel::Error::msg(
                "The database of this site is still being switched. Try again.",
            ))
        };
        let ready = match &connection {
            Err(error) => Err(error.to_string()),
            Ok(connection) => {
                let mut ready = Box::pin(actions::agent_updates::ready_to_deploy(connection, &mut server, &site)).await;
                if ready.is_ok() && !is_rollback && settings_changed(&site) {
                    ready = match live_release(&*remote, &server, &site, unknown).await {
                        Ok(live) if live == Some(release.id) => {
                            Box::pin(actions::agent_updates::ready_to_migrate_live(connection, &mut server)).await
                        }
                        other => other.map(|_| ()),
                    };
                }
                if ready.is_ok() && !is_rollback && own != (None, None) {
                    ready = Box::pin(actions::agent_updates::ready_for_commands(connection, &mut server)).await;
                }
                ready
            }
        };
        let connection = connection.map(|connection| connection.of_site(None, &site));
        let ready = ready.and(connection.as_ref().map_err(ToString::to_string));
        let mut options = Box::pin(options(&config, &server, &site, own, &*dns)).await;
        options.never_worked = actions::releases::never_worked(&site).await?;
        options.built_here = actions::server_builds::packed(deployment.id).await?;
        let health = SiteHealth {
            health: remote.health(),
            dns: &*dns,
            server: &server,
            site: &site,
        };
        let result = match ready {
            Err(error) => Err(error),
            Ok(connection) if is_rollback => {
                Box::pin(actions::restore_tests::make_way_for(&*remote, &site)).await;
                Box::pin(actions::site_protection::let_through(
                    connection, &server, &site, &release,
                ))
                .await;
                Box::pin(rollback(connection, &health, options, &site, &release, &mut sink)).await
            }
            Ok(connection) => match Box::pin(actions::backups::give_way(&*remote, &resolver, &site)).await? {
                Some(server) => Err(format!(
                    "Sokmo could not stop the backup on {server}. The migrations would wait for it and hold up the site. Try again."
                )),
                None => {
                    Box::pin(actions::restore_tests::make_way_for(&*remote, &site)).await;
                    Box::pin(actions::site_protection::let_through(
                        connection, &server, &site, &release,
                    ))
                    .await;
                    Box::pin(deploy(
                        connection,
                        &health,
                        &github,
                        options,
                        &site,
                        &mut release,
                        &mut sink,
                    ))
                    .await
                }
            },
        };
        // When the run got as far as restarting the units, read what they are now, so the site
        // page is not stale. A run that stopped earlier left them as they were.
        let restarted = sink
            .steps
            .iter()
            .any(|step| step.key == "restart" && !matches!(step.status, StepStatus::Pending | StepStatus::Skipped));
        if restarted
            && let Ok(connection) = &connection
            && let Err(error) = actions::sites::refresh_units(connection, &site).await
        {
            tracing::warn!(site_id = site.id, %error, "could not read unit states after the deploy");
        }
        let listed = match &connection {
            Ok(connection) if result.is_ok() => Box::pin(actions::releases::refresh(connection, &site)).await,
            _ => Err(laravel::Error::msg("The deploy did not come that far.")),
        };
        if let Err(error) = listed {
            tracing::warn!(site_id = site.id, %error, "could not read kept releases");
            actions::releases::read_soon(site.id).await;
        }
        // A deploy makes a key when the server has none, and a restored database cannot be read without it. One that
        // failed later may have used it in a migration. The panel can have an older one.
        if result.is_ok()
            && let Ok(connection) = &connection
            && let Err(error) = Box::pin(actions::environments::take_app_key(connection, &mut site.clone())).await
        {
            tracing::warn!(site_id = site.id, %error, "could not save the app key");
        }
        drop(connection);

        let (mut ending, stored) = match result {
            Ok(done) => done,
            Err(reason) => {
                let first = sink.steps.first().map(|step| step.key.clone()).unwrap_or_default();
                (Ending::failed(false, &reason, &first), sink.fail_all(&reason).await)
            }
        };

        let mut previous_release_id = deployment.previous_release_id;
        if let Live::Restored(folder) = &ending.live {
            previous_release_id = actions::releases::id_for_folder(&site, folder).await?;
            if previous_release_id.is_none() {
                ending.live = Live::Unknown;
            }
        }
        match ending.live {
            Live::New => {
                update!(site {
                    current_release: &release,
                    status: if ending.status == DeploymentStatus::Succeeded || ending.restored_healthy == Some(true) {
                        SiteStatus::Up
                    } else {
                        SiteStatus::Down
                    },
                    running_release: None::<String>,
                })
                .await?
            }
            Live::Restored(_) => {
                update!(site {
                    current_release_id: previous_release_id,
                    status: if ending.restored_healthy == Some(true) {
                        SiteStatus::Up
                    } else {
                        SiteStatus::Down
                    },
                    running_release: None::<String>,
                })
                .await?
            }
            Live::Previous => {
                let status = resting_status;
                update!(site { status }).await?
            }
            Live::Unknown => {
                update!(site {
                    current_release_id: None::<u64>,
                    status: SiteStatus::Down,
                    running_release: None::<String>,
                })
                .await?
            }
        };

        let works = ending.status == DeploymentStatus::Succeeded || ending.out_of_reach;
        if restarted && works && site.environment_status() == Some("saved") {
            update!(site {
                environment_restart: true,
                environment_changes: Vec::<String>::new(),
                environment_before: None::<String>,
            })
            .await?;
        }

        let cause = match ending.cause {
            Cause::Domain(_) if ending.out_of_reach => Some(OUT_OF_REACH.to_owned()),
            Cause::Server(_) => Some("server".to_owned()),
            Cause::App(_) => Some("app".to_owned()),
            Cause::Unknown
                if ending.status == DeploymentStatus::RolledBack && ending.restored_healthy == Some(true) =>
            {
                Some("app".to_owned())
            }
            // Not the app and not the server. The finding says it.
            Cause::Domain(_) | Cause::Unknown => None,
        };
        let known = cause.is_some() || matches!(ending.cause, Cause::Domain(_));
        let findings = known.then(|| ending.cause.findings().to_vec());
        update!(deployment {
            previous_release_id,
            status: ending.status,
            cause,
            findings,
            restored_healthy: ending.restored_healthy,
            finished_at: laravel::now()
        })
        .await?;

        if matches!(ending.live, Live::Unknown) {
            super::CheckLiveRelease::queue_for(deployment.id).await;
        }
        ending.reason = ending.reason.map(|reason| sink.redactor.redact(&reason));
        let stopped = actions::deploy_news::Stopped {
            step: ending.failed_step,
            reason: ending.reason,
        };
        // The minute's check tries it again.
        if let Err(error) = Box::pin(actions::deploy_news::tell(deployment.id, Some(stopped))).await {
            tracing::error!(deployment_id = deployment.id, %error, "could not tell how the deploy ended");
        }

        // A push that came meanwhile has its turn.
        actions::server_builds::go_on(site.id).await;

        // Also after a failed one: a PHP version that the app does not accept can be the reason.
        if !is_rollback {
            let reading = ReadRelease {
                site: site.clone(),
                release,
            };
            if let Err(error) = reading.dispatch().await {
                tracing::warn!(site_id = site.id, %error, "could not queue the reading of the release");
            }
        } else if let Err(error) = actions::site_protection::read_code(&site).await {
            tracing::warn!(site_id = site.id, %error, "could not queue the reading of the live release");
        }
        let site_id = site.id;
        if works {
            let deployment_id = deployment.id;
            if let Err(error) = (NoteDeployChanges { deployment_id }).dispatch().await {
                tracing::warn!(site_id, %error, "could not queue the list of what is new in the deploy");
            }
        }
        if ending.status == DeploymentStatus::Succeeded
            && let Err(error) = (FetchFavicon { site }).dispatch().await
        {
            tracing::warn!(site_id, %error, "could not queue the site favicon");
        }

        stored
    }
}

/// What a run left live, and how it ended.
struct Ending {
    status: DeploymentStatus,
    live: Live,
    failed_step: Option<String>,
    reason: Option<String>,
    cause: Cause,
    restored_healthy: Option<bool>,
    /// The release works and stays live, and visitors do not reach it.
    out_of_reach: bool,
}

enum Live {
    /// `current` points at this deployment's release.
    New,
    /// The engine left `current` untouched.
    Previous,
    Restored(String),
    /// The rollback itself failed: `current` may point at either release.
    Unknown,
}

impl From<LiveRelease> for Live {
    fn from(live: LiveRelease) -> Self {
        match live {
            LiveRelease::Unchanged => Self::Previous,
            LiveRelease::New => Self::New,
            LiveRelease::Unknown => Self::Unknown,
        }
    }
}

impl Ending {
    fn succeeded(is_rollback: bool) -> Self {
        Self {
            status: DeploymentStatus::Succeeded,
            live: Live::New,
            failed_step: None,
            reason: None,
            cause: Cause::Unknown,
            restored_healthy: is_rollback.then_some(true),
            out_of_reach: false,
        }
    }

    fn failed(switched: bool, reason: &str, step: &str) -> Self {
        Self {
            status: DeploymentStatus::Failed,
            live: if switched { Live::New } else { Live::Previous },
            failed_step: Some(step.to_owned()),
            reason: Some(reason.to_owned()),
            cause: Cause::Unknown,
            restored_healthy: None,
            out_of_reach: false,
        }
    }

    fn out_of_reach(step: &str, reason: &str, problem: DomainProblem) -> Self {
        Self {
            cause: Cause::Domain(problem),
            out_of_reach: true,
            ..Self::failed(true, reason, step)
        }
    }
}

type Run = Result<(Ending, laravel::Result<()>), String>;

async fn deploy(
    connection: &Connection,
    health: &dyn HealthChecker,
    github: &GitHub,
    options: DeployOptions,
    site: &Site,
    release: &mut Release,
    sink: &mut DeploymentSteps,
) -> Run {
    let target = site.target().map_err(|error| error.to_string())?;
    let cached = if release.kept_position.is_some() || release.build_id.is_none() {
        let output = look_for(connection, site, release).await?;
        if !output.succeeded {
            return Err("Could not check the release on the server.".to_owned());
        }
        output.lines == ["cached"]
    } else {
        false
    };
    let artifact_url = if cached || options.built_here.is_some() {
        None
    } else if release.built_here {
        return Err("This build is no longer on the server. Deploy again to build it once more.".to_owned());
    } else {
        let url = github
            .artifact_url(site, release)
            .await
            .map_err(|error| error.to_string())?;
        Some(url.expose().to_owned())
    };
    let engine_release = EngineRelease {
        sha: release.sha.clone(),
        build_id: release.build_id,
        artifact_url,
        artifact_sha256: release.artifact_digest.clone(),
    };
    let plan =
        DeployPlan::new(&connection.target, target, engine_release, options).map_err(|error| error.to_string())?;
    sink.plan(plan.steps()).await?;

    let (observer, events) = step_log::channel();
    let engine = async {
        let mut observer = observer;
        run_deploy(&plan, &*connection.runner, health, &mut observer).await
    };
    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));

    let ending = match outcome {
        DeployOutcome::Succeeded { .. } => Ending::succeeded(false),
        DeployOutcome::RolledBack {
            step,
            reason,
            cause,
            restored_healthy,
            restored,
        } => Ending {
            status: DeploymentStatus::RolledBack,
            live: Live::Restored(restored),
            failed_step: Some(step.to_owned()),
            reason: Some(reason),
            cause,
            restored_healthy: Some(restored_healthy),
            out_of_reach: false,
        },
        DeployOutcome::OutOfReach { step, reason, problem } => Ending::out_of_reach(step, &reason, problem),
        DeployOutcome::ServerProblem {
            step,
            reason,
            findings,
            live,
        } => Ending {
            live: live.into(),
            cause: Cause::Server(findings),
            ..Ending::failed(false, &reason, step)
        },
        DeployOutcome::Failed {
            step,
            reason,
            live,
            cause,
        } => Ending {
            cause,
            live: live.into(),
            ..Ending::failed(false, &reason, step)
        },
    };

    Ok((ending, stored))
}

/// Asks the server whether it has the whole release.
async fn look_for(connection: &Connection, site: &Site, release: &Release) -> Result<Captured, String> {
    let target = site.target().map_err(|error| error.to_string())?;
    let check = sokmo_engine::deploy::check_release(&connection.target, target, &release.folder())
        .map_err(|error| error.to_string())?;
    commands::capture_data(&*connection.runner, &check)
        .await
        .map_err(|error| error.to_string())
}

async fn rollback(
    connection: &Connection,
    health: &dyn HealthChecker,
    options: DeployOptions,
    site: &Site,
    release: &Release,
    sink: &mut DeploymentSteps,
) -> Run {
    // A server that does not answer must not count against the release: no step has begun yet. Anything
    // else that is wrong shows in the first step, with its output.
    let output = look_for(connection, site, release).await?;
    if output.disconnected {
        return Err(format!(
            "The server did not answer, so nothing was changed. {}",
            output.last_line()
        ));
    }
    let target = site.target().map_err(|error| error.to_string())?;
    let plan =
        RollbackPlan::new(&connection.target, target, &release.folder(), options).map_err(|error| error.to_string())?;
    sink.plan(plan.steps()).await?;

    let (observer, events) = step_log::channel();
    let engine = async {
        let mut observer = observer;
        run_rollback(&plan, &*connection.runner, health, &mut observer).await
    };
    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));

    let ending = match outcome {
        RollbackOutcome::Succeeded { .. } => Ending::succeeded(true),
        RollbackOutcome::OutOfReach { step, reason, problem } => Ending::out_of_reach(step, &reason, problem),
        RollbackOutcome::Failed {
            step,
            reason,
            switched,
            interrupted,
            cause,
            restored_healthy,
        } => {
            let mut ending = Ending::failed(switched, &reason, step);
            if interrupted {
                ending.live = Live::Unknown;
            }
            Ending {
                cause,
                restored_healthy,
                ..ending
            }
        }
    };

    Ok((ending, stored))
}

/// The health check of a deploy. It looks at the domain only after a check failed, because its record can have changed
/// since the deploy began.
struct SiteHealth<'a> {
    health: Arc<dyn HealthChecker>,
    dns: &'a dyn dns::Resolver,
    server: &'a Server,
    site: &'a Site,
}

#[async_trait::async_trait]
impl HealthChecker for SiteHealth<'_> {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        self.health.check(url).await
    }

    async fn domain_problem(&self) -> Option<DomainProblem> {
        let way = Way::look(self.site, &self.server.public_addresses(), self.dns).await;
        Some(way.ok()??.problem())
    }
}

/// Lets the engine ask the app itself, so that another server cannot answer for it. An older agent cannot.
async fn options(
    config: &Sokmo,
    server: &Server,
    site: &Site,
    (before_live, after_live): (Option<String>, Option<String>),
    dns: &dyn dns::Resolver,
) -> DeployOptions {
    let ask_app = actions::log_sources::has_agent(server, SITE_ANSWER_AGENT);
    let domain_elsewhere = ask_app
        && dns::status(dns, &site.domain, &server.public_addresses())
            .await
            .is_ok_and(|found| found.status == "elsewhere");
    DeployOptions {
        ask_app,
        try_release: actions::deployments::tries_first(server, site),
        domain_elsewhere,
        postgres_here: site.database == "local" && site.database_program() == DatabaseKind::Postgresql,
        before_live,
        after_live,
        ..config.deploy_options()
    }
}

/// The live release of a PHP site has a cached configuration from before the last change of `.env`.
fn settings_changed(site: &Site) -> bool {
    site.runtime == Runtime::Php && matches!(site.environment_status(), Some("saved" | "failed"))
}

/// Asks the server only when the panel does not know it and the agent is too old to migrate any release.
async fn live_release(remote: &dyn Remote, server: &Server, site: &Site, unknown: bool) -> Result<Option<u64>, String> {
    if !unknown || actions::log_sources::has_agent(server, MIGRATE_LIVE_AGENT) {
        return Ok(site.current_release_id);
    }
    match Box::pin(actions::releases::live(remote, site)).await {
        Ok(Some(live)) => Ok(live.release_id),
        _ => Err(
            "Sokmo could not read which build is live, and the settings changed since. Try again in a minute."
                .to_owned(),
        ),
    }
}

/// The status a site goes back to when a deploy leaves its current release serving...
fn resting_status(site: &Site) -> SiteStatus {
    match (site.status, site.current_release_id) {
        (SiteStatus::Deploying, Some(_)) => SiteStatus::Up,
        (SiteStatus::Deploying, None) => SiteStatus::Waiting,
        (status, _) => status,
    }
}

/// The deployment's step rows, updated as the engine reports.
struct DeploymentSteps {
    deployment_id: u64,
    release_id: u64,
    steps: Vec<DeploymentStep>,
    redactor: Redactor,
}

impl DeploymentSteps {
    fn step(&mut self, position: i16) -> Option<&mut DeploymentStep> {
        self.steps.iter_mut().find(|step| step.position == position)
    }

    /// Copies the engine's labels and commands onto the rows queued for this deployment. The agent can
    /// have another version by now, and then there is a step more or less. The engine reports to these
    /// rows, so without them nothing begins.
    async fn plan(&mut self, planned: &[PlannedStep]) -> Result<(), String> {
        match self.save_plan(planned).await {
            Ok(steps) => {
                self.steps = steps;
                Ok(())
            }
            Err(error) => {
                tracing::error!(deployment_id = self.deployment_id, %error, "could not save the steps");
                Err("Sokmo could not save the steps, so it did not begin. Try again.".to_owned())
            }
        }
    }

    async fn save_plan(&self, planned: &[PlannedStep]) -> laravel::Result<Vec<DeploymentStep>> {
        let deployment_id = self.deployment_id;
        laravel::db::transaction(async |_| {
            let mut steps = Vec::with_capacity(planned.len());
            for planned in planned {
                let position = i16::from(planned.position);
                let step = match self.steps.iter().find(|step| step.position == position) {
                    Some(queued) => {
                        let mut step = queued.clone();
                        update!(step {
                            key: planned.key,
                            label: planned.label,
                            command: &planned.command,
                        })
                        .await?;
                        step
                    }
                    None => {
                        create!(DeploymentStep {
                            deployment_id,
                            position,
                            key: planned.key,
                            label: planned.label,
                            command: &planned.command,
                        })
                        .await?
                    }
                };
                steps.push(step);
            }
            DeploymentStep::query()
                .filter(
                    DeploymentStep::deployment_id.eq(deployment_id)
                        & DeploymentStep::position.gt(i16::try_from(planned.len())?),
                )
                .delete()
                .await?;
            Ok(steps)
        })
        .await
    }

    /// Fails the first step with `reason` and skips the rest: nothing ran on the server.
    async fn fail_all(&mut self, reason: &str) -> laravel::Result<()> {
        let reason = self.redactor.redact(reason);
        for step in &mut self.steps {
            let (status, output) = if step.position == 1 {
                (StepStatus::Failed, format!("{reason}\n"))
            } else {
                (StepStatus::Skipped, "An earlier step failed.\n".to_owned())
            };
            update!(step {
                status,
                output,
                duration_ms: 0
            })
            .await?;
        }

        Ok(())
    }
}

impl StepSink for DeploymentSteps {
    async fn started(&mut self, position: i16, label: &str, command: &str) -> laravel::Result<()> {
        if let Some(step) = self.step(position) {
            update!(step {
                status: StepStatus::Running,
                label,
                command,
                output: "",
                started_at: laravel::now(),
            })
            .await?;
        }

        Ok(())
    }

    async fn output(&mut self, position: i16, output: &str) -> laravel::Result<()> {
        let output = self.redactor.redact(output);
        if let Some(step) = self.step(position) {
            update!(step { output }).await?;
        }

        Ok(())
    }

    async fn finished(
        &mut self,
        position: i16,
        status: StepStatus,
        output: &str,
        duration_ms: i32,
    ) -> laravel::Result<()> {
        let output = self.redactor.redact(output);
        if let Some(step) = self.step(position) {
            let finished_at = (status != StepStatus::Skipped).then(|| laravel::now().timestamp());
            update!(step {
                status,
                output,
                duration_ms,
                finished_at,
            })
            .await?;
        }

        Ok(())
    }

    async fn built_with(&mut self, version: &str) -> laravel::Result<()> {
        update!(Release::query().filter(Release::id.eq(self.release_id)) { built_with: version }).await?;
        Ok(())
    }
}
