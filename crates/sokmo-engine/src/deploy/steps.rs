//! Commands that run before the switch and the steps shared by both kinds of release.
use super::*;

#[derive(Debug, Clone)]
pub(super) struct CommandStep {
    pub(super) planned: PlannedStep,
    pub(super) command: RemoteCommand,
}

#[derive(Debug, Clone)]
pub(super) struct ReleaseSteps {
    pub(super) trial: Option<CommandStep>,
    pub(super) changes: [Change; 3],
    pub(super) health: PlannedStep,
}

#[derive(Debug, Clone)]
pub(super) enum Change {
    Switch(CommandStep),
    Restart(CommandStep),
    Interrupt(CommandStep),
}

impl Change {
    pub(super) fn step(&self) -> &CommandStep {
        match self {
            Self::Switch(step) | Self::Restart(step) | Self::Interrupt(step) => step,
        }
    }
}

pub(super) enum Action<'a> {
    Change(&'a Change),
    HealthCheck(&'a PlannedStep),
}

impl<'a> Action<'a> {
    pub(super) fn planned(&self) -> &'a PlannedStep {
        match self {
            Self::Change(change) => &change.step().planned,
            Self::HealthCheck(step) => step,
        }
    }
}

impl ReleaseSteps {
    pub(super) fn actions(&self) -> impl Iterator<Item = Action<'_>> {
        self.changes
            .iter()
            .map(Action::Change)
            .chain([Action::HealthCheck(&self.health)])
    }

    pub(super) fn planned(&self) -> impl Iterator<Item = &PlannedStep> {
        self.trial
            .iter()
            .map(|step| &step.planned)
            .chain(self.actions().map(|action| action.planned()))
    }

    pub(super) fn commands(&self) -> impl Iterator<Item = &CommandStep> {
        self.trial.iter().chain(self.changes.iter().map(Change::step))
    }
}

/// The switch tells us which release to restore. Until then only its display is known.
#[derive(Debug, Clone)]
pub(super) struct Rollback {
    pub(super) planned: PlannedStep,
    failed: String,
}

impl Rollback {
    pub(super) fn new(position: &mut u8, failed: String) -> Self {
        let planned = PlannedStep {
            position: next(position),
            key: keys::ROLLBACK,
            label: "Roll back if anything failed",
            command: "point current back at the previous release, then restart".to_owned(),
        };
        Self { planned, failed }
    }

    pub(super) fn command(&self, scripts: &Scripts, previous: &str, timeout: Duration) -> RemoteCommand {
        scripts.command(
            self.planned.key,
            scripts.rollback(previous, &self.failed),
            format!("ln -sfn releases/{previous} current, then restart"),
            timeout,
        )
    }
}

impl Scripts {
    pub(super) fn preparations(
        &self,
        release: &Release,
        folder: &str,
        options: &DeployOptions,
        position: &mut u8,
    ) -> Result<Vec<CommandStep>, PlanError> {
        let migrate = if self.site.php.is_some() {
            "Run migrations and optimize"
        } else {
            "Run migrations"
        };
        let mut steps = vec![
            self.download_step(position, release, folder, options),
            self.step(
                position,
                keys::LINK_SHARED,
                "Link .env and storage",
                self.link_shared(folder),
                format!("ln -s shared/.env shared/storage into releases/{folder}"),
                options.command_timeout + self.time_of(ReleaseTask::Check),
            ),
            self.step(
                position,
                keys::MIGRATE,
                migrate,
                self.migrate(folder),
                self.migrate_display(),
                options.migrate_timeout + self.after_migrate_time(),
            ),
        ];
        if let Some(own) = &options.before_live {
            steps.push(self.own_step(
                position,
                keys::BEFORE_LIVE,
                "Run your command before going live",
                folder,
                own,
            )?);
        }
        Ok(steps)
    }

    pub(super) fn release_steps(&self, folder: &str, kept: bool, position: &mut u8) -> Result<ReleaseSteps, PlanError> {
        let trial = self
            .tries
            .then(|| self.trial_step(position, folder, kept))
            .transpose()?;
        let changes = [
            self.switch_step(position, folder, kept),
            self.restart_step(position, kept),
            self.interrupt_step(position),
        ];
        let health = PlannedStep {
            position: next(position),
            key: keys::HEALTH_CHECK,
            label: "Check the site is up",
            command: format!("GET {}", self.site.health_url()),
        };
        Ok(ReleaseSteps { trial, changes, health })
    }

    pub(super) fn step(
        &self,
        position: &mut u8,
        key: &'static str,
        label: &'static str,
        script: String,
        display: String,
        timeout: Duration,
    ) -> CommandStep {
        let planned = PlannedStep {
            position: next(position),
            key,
            label,
            command: display.clone(),
        };
        CommandStep {
            planned,
            command: self.command(key, script, display, timeout),
        }
    }
}

fn next(position: &mut u8) -> u8 {
    *position += 1;
    *position
}
