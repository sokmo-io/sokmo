use laravel::config::Section;
use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use serde_json::json;
use sokmo_engine::{
    DeployOutcome, DeployPlan, HealthChecker, LiveRelease, PlannedStep, Release as EngineRelease, RollbackOutcome,
    RollbackPlan, run_deploy, run_rollback,
};

use crate::actions;
use crate::actions::deployments::{DEPLOY_STEPS, ROLLBACK_IF_FAILED};
use crate::config::sokmo::Sokmo;
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, DeploymentStep, Release, Server, Site, SiteStatus, StepStatus,
};
use crate::notifications;
use crate::services::github::GitHub;
use crate::services::remote::{Connection, Remote};
use crate::services::step_log::{self, StepSink};
use crate::support::redact::Redactor;

/// Runs a queued deploy or rollback on the site's server with the `sokmo-engine` crate.
///
/// The engine streams each step's progress into `deployment_steps` while it runs. Afterwards the
/// site's current release and status follow from how the deploy ended.
#[derive(Queueable)]
pub struct RunDeployment {
    pub deployment: Deployment,
}

#[job(name = "deployments.run", tries = 1, timeout = 40.minutes())]
impl RunDeployment {
    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        github: Inject<GitHub>,
        config: Section<Sokmo>,
    ) -> laravel::Result<()> {
        // Claim the deployment so a duplicate dispatch does nothing...
        let claimed = update!(Deployment::query()
            .filter(Deployment::id.eq(self.deployment.id) & Deployment::status.eq(DeploymentStatus::Queued)) {
            status: DeploymentStatus::Running,
            started_at: laravel::now(),
        })
        .await?;

        if claimed == 0 {
            return Ok(());
        }

        let mut deployment = Deployment::query()
            .with((Deployment::site.with(Site::server), Deployment::release))
            .find_or_fail(self.deployment.id)
            .await?;
        let mut site = Site::clone(&deployment.site);
        let server = Server::clone(&site.server);
        let mut release = Release::clone(&deployment.release);
        let resting_status = resting_status(&site);

        update!(site {
            status: SiteStatus::Deploying
        })
        .await?;

        let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
        let is_rollback = !steps.iter().any(|step| step.key == DEPLOY_STEPS[0].0);
        let mut sink = DeploymentSteps {
            steps,
            redactor: Redactor::for_site(&site),
        };

        let connection = remote.connect(&server).await;
        let result = match &connection {
            Err(error) => Err(error.to_string()),
            Ok(connection) if is_rollback => rollback(connection, &*remote, &config, &site, &release, &mut sink).await,
            Ok(connection) => deploy(connection, &*remote, &github, &config, &site, &mut release, &mut sink).await,
        };
        // When the run got as far as restarting the units, read what they are now, so the site
        // page is not stale. A run that stopped earlier left them as they were.
        let restarted = sink
            .steps
            .iter()
            .any(|step| step.key == "restart" && !matches!(step.status, StepStatus::Pending | StepStatus::Skipped));
        if restarted
            && let Ok(connection) = &connection
            && let Err(error) = actions::sites::refresh_units(&*connection.runner, &site).await
        {
            tracing::warn!(site_id = site.id, %error, "could not read unit states after the deploy");
        }
        drop(connection);

        let (ending, stored) = match result {
            Ok(done) => done,
            Err(reason) => {
                let first = sink.steps.first().map(|step| step.key.clone()).unwrap_or_default();
                (Ending::failed(false, &reason, &first), sink.fail_all(&reason).await)
            }
        };

        match ending.live {
            Live::New => {
                update!(site {
                    current_release: &release,
                    status: if ending.status == DeploymentStatus::Succeeded {
                        SiteStatus::Up
                    } else {
                        SiteStatus::Down
                    },
                })
                .await?
            }
            Live::Previous => update!(site { status: resting_status }).await?,
            Live::PreviousDown => {
                update!(site {
                    status: SiteStatus::Down
                })
                .await?
            }
            Live::Unknown => {
                update!(site {
                    status: SiteStatus::Down
                })
                .await?
            }
        };

        update!(deployment {
            status: ending.status,
            finished_at: laravel::now()
        })
        .await?;

        record(&deployment, &release, is_rollback, &ending).await?;
        notifications::deploy_finished(
            &deployment,
            &site,
            &release,
            is_rollback,
            ending.failed_step.as_deref(),
            ending.reason.as_deref(),
        )
        .await;

        stored
    }
}

/// What a run left live, and how it ended.
struct Ending {
    status: DeploymentStatus,
    live: Live,
    failed_step: Option<String>,
    reason: Option<String>,
}

enum Live {
    /// `current` points at this deployment's release.
    New,
    /// `current` still, or again, points at the release that was live before.
    Previous,
    /// `current` points at the previous release again, but it did not pass its health check.
    PreviousDown,
    /// The rollback itself failed: `current` may point at either release.
    Unknown,
}

impl Ending {
    fn failed(switched: bool, reason: &str, step: &str) -> Self {
        Self {
            status: DeploymentStatus::Failed,
            live: if switched { Live::New } else { Live::Previous },
            failed_step: Some(step.to_owned()),
            reason: Some(reason.to_owned()),
        }
    }
}

type Run = Result<(Ending, laravel::Result<()>), String>;

async fn deploy(
    connection: &Connection,
    remote: &dyn Remote,
    github: &GitHub,
    config: &Sokmo,
    site: &Site,
    release: &mut Release,
    sink: &mut DeploymentSteps,
) -> Run {
    let target = site.target().map_err(|error| error.to_string())?;
    // GitHub's signed URL lasts about a minute, so it is fetched right before the download.
    let artifact_url = github
        .artifact_url(site, release)
        .await
        .map_err(|error| error.to_string())?;
    let engine_release = EngineRelease {
        sha: release.sha.clone(),
        artifact_url: artifact_url.expose().to_owned(),
        artifact_sha256: release.artifact_digest.clone(),
    };
    let plan = DeployPlan::new(&connection.target, target, engine_release, config.deploy_options())
        .map_err(|error| error.to_string())?;
    let synced = sink.plan(plan.steps()).await;

    let health = remote.health();
    let (observer, events) = step_log::channel();
    let engine = async {
        let mut observer = observer;
        run_deploy(&plan, &*connection.runner, &*health, &mut observer).await
    };
    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));

    let ending = match outcome {
        DeployOutcome::Succeeded { .. } => Ending {
            status: DeploymentStatus::Succeeded,
            live: Live::New,
            failed_step: None,
            reason: None,
        },
        DeployOutcome::RolledBack { step, reason, .. } => {
            let restored_up = check_restored(&plan, &*health, config, sink).await;
            Ending {
                status: DeploymentStatus::RolledBack,
                live: if restored_up {
                    Live::Previous
                } else {
                    Live::PreviousDown
                },
                failed_step: Some(step.to_owned()),
                reason: Some(reason),
            }
        }
        DeployOutcome::Failed { step, reason, live } => Ending {
            status: DeploymentStatus::Failed,
            live: match live {
                LiveRelease::Unchanged => Live::Previous,
                LiveRelease::New => Live::New,
                LiveRelease::Unknown => Live::Unknown,
            },
            failed_step: Some(step.to_owned()),
            reason: Some(reason),
        },
    };

    Ok((ending, synced.and(stored)))
}

async fn rollback(
    connection: &Connection,
    remote: &dyn Remote,
    config: &Sokmo,
    site: &Site,
    release: &Release,
    sink: &mut DeploymentSteps,
) -> Run {
    let target = site.target().map_err(|error| error.to_string())?;
    let plan = RollbackPlan::new(&connection.target, target, &release.sha, config.deploy_options())
        .map_err(|error| error.to_string())?;
    let synced = sink.plan(plan.steps()).await;

    let health = remote.health();
    let (observer, events) = step_log::channel();
    let engine = async {
        let mut observer = observer;
        run_rollback(&plan, &*connection.runner, &*health, &mut observer).await
    };
    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));

    let ending = match outcome {
        RollbackOutcome::Succeeded { .. } => Ending {
            status: DeploymentStatus::Succeeded,
            live: Live::New,
            failed_step: None,
            reason: None,
        },
        // The owner asked for this release: once `current` points at it, it stays there.
        RollbackOutcome::Failed { step, reason, switched } => Ending::failed(switched, &reason, step),
    };

    Ok((ending, synced.and(stored)))
}

/// After an automatic rollback, checks that the restored release answers, the same way the deploy
/// checked the new one, and adds the result to the rollback step's output.
async fn check_restored(
    plan: &DeployPlan,
    health: &dyn HealthChecker,
    config: &Sokmo,
    sink: &mut DeploymentSteps,
) -> bool {
    let options = config.deploy_options();
    let url = plan.health_url();
    let deadline = tokio::time::Instant::now() + options.health_timeout;
    let mut passes = 0;
    let mut last = String::new();

    while passes < options.health_passes.max(1) {
        match tokio::time::timeout(options.health_timeout, health.check(&url)).await {
            Ok(Ok(response)) if response.is_up() => passes += 1,
            Ok(Ok(response)) => {
                passes = 0;
                last = format!("answered {}", response.status);
            }
            Ok(Err(error)) => {
                passes = 0;
                last = error.to_string();
            }
            Err(_) => {
                passes = 0;
                last = "did not answer in time".to_owned();
            }
        }
        if passes >= options.health_passes.max(1) || tokio::time::Instant::now() + options.health_interval >= deadline {
            break;
        }
        tokio::time::sleep(options.health_interval).await;
    }

    let up = passes >= options.health_passes.max(1);
    let line = if up {
        format!("The previous release is up again: GET {url} answered 200.")
    } else {
        format!("The previous release did not pass its health check either: GET {url} {last}.")
    };
    if let Some(step) = sink.steps.iter_mut().find(|step| step.key == ROLLBACK_IF_FAILED) {
        let output = format!("{}{line}\n", step.output);
        if let Err(error) = update!(step { output }).await {
            tracing::error!(%error, "could not store the health check after a rollback");
        }
    }

    up
}

/// The status a site goes back to when a deploy leaves its current release serving...
fn resting_status(site: &Site) -> SiteStatus {
    match (site.status, site.current_release_id) {
        (SiteStatus::Deploying, Some(_)) => SiteStatus::Up,
        (SiteStatus::Deploying, None) => SiteStatus::Waiting,
        (status, _) => status,
    }
}

async fn record(deployment: &Deployment, release: &Release, is_rollback: bool, ending: &Ending) -> laravel::Result<()> {
    let result = match ending.status {
        DeploymentStatus::Succeeded => "succeeded",
        DeploymentStatus::RolledBack => "rolled_back",
        _ => "failed",
    };

    create!(AuditLog {
        team_id: deployment.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: if is_rollback { "rollback" } else { "deploy" },
        target: &deployment.site.domain,
        result,
        meta: json!({
            "sha": release.short_sha(),
            "deployment_id": deployment.id,
            "step": ending.failed_step,
            "reason": ending.reason,
        }),
    })
    .await?;

    Ok(())
}

/// The deployment's step rows, updated as the engine reports.
struct DeploymentSteps {
    steps: Vec<DeploymentStep>,
    redactor: Redactor,
}

impl DeploymentSteps {
    fn step(&mut self, position: i16) -> Option<&mut DeploymentStep> {
        self.steps.iter_mut().find(|step| step.position == position)
    }

    /// Copies the engine's labels and commands onto the rows queued for this deployment.
    async fn plan(&mut self, planned: &[PlannedStep]) -> laravel::Result<()> {
        for planned in planned {
            if let Some(step) = self.step(i16::from(planned.position)) {
                update!(step {
                    key: planned.key,
                    label: planned.label,
                    command: &planned.command,
                })
                .await?;
            }
        }

        Ok(())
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
}
