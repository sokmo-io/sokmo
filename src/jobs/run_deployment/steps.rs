//! The steps of a deploy as the page shows them while it runs.

use laravel::model::{create, update};
use sokmo_engine::PlannedStep;

use crate::models::{DeploymentStep, Release, StepStatus};
use crate::services::step_log::{StepSink, failure_message};
use crate::support::redact::Redactor;

/// The deployment's step rows, updated as the engine reports.
pub(super) struct DeploymentSteps {
    pub(super) deployment_id: u64,
    pub(super) release_id: u64,
    pub(super) steps: Vec<DeploymentStep>,
    pub(super) failed_command: Option<(i16, &'static str)>,
    pub(super) redactor: Redactor,
}

impl DeploymentSteps {
    /// Whether the run got as far as restarting the units.
    pub(super) fn restarted(&self) -> bool {
        self.steps
            .iter()
            .any(|step| step.key == "restart" && !matches!(step.status, StepStatus::Pending | StepStatus::Skipped))
    }

    fn step(&mut self, position: i16) -> Option<&mut DeploymentStep> {
        self.steps.iter_mut().find(|step| step.position == position)
    }

    /// Copies the engine's labels and commands onto the rows queued for this deployment. The agent can
    /// have another version by now, and then there is a step more or less. The engine reports to these
    /// rows, so without them nothing begins.
    pub(super) async fn plan(&mut self, planned: &[PlannedStep]) -> Result<(), String> {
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
    pub(super) async fn fail_all(&mut self, reason: &str) -> laravel::Result<()> {
        let reason = self.redactor.redact(reason);
        for step in &mut self.steps {
            let (status, output) = if step.position == 1 {
                (StepStatus::Failed, format!("{}\n", failure_message(&reason)))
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
    const MARK_FAILURE: bool = true;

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

    fn failed_command(&mut self, position: i16, command: &'static str) {
        self.failed_command = Some((position, command));
    }

    async fn finished(
        &mut self,
        position: i16,
        status: StepStatus,
        output: &str,
        duration_ms: i32,
    ) -> laravel::Result<()> {
        let output = self.redactor.redact(output);
        let failed = self.failed_command.take_if(|(at, _)| *at == position);
        if let Some(step) = self.step(position) {
            let command = failed.map_or(step.command.as_str(), |(_, name)| name).to_owned();
            let finished_at = (status != StepStatus::Skipped).then(|| laravel::now().timestamp());
            update!(step {
                status,
                output,
                command,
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
