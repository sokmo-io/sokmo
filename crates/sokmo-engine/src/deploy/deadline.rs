//! What must still fit in the job when the site is about to change.

use super::*;

impl DeployPlan {
    pub(super) fn rollback_timeout(&self) -> Duration {
        self.options.command_timeout.max(crate::site::UNIT_RESTART_TIMEOUT)
            + Duration::from_secs(SWITCH_WAITS.into())
            + self.scripts.time_of(ReleaseTask::Optimize)
            + self.scripts.time_of(ReleaseTask::Interrupt)
    }

    /// The longer of keeping the release and going back. Even after a domain diagnosis,
    /// a failed PHP reload can still send us back.
    pub fn switch_reserve(&self) -> Duration {
        let scripts = &self.scripts;
        let forward = scripts.switch_commands(&self.steps, &self.commands, scripts.site.php.is_some());
        let reload = self
            .reload_command()
            .map_or(Duration::ZERO, |command| command.ssh_time());
        let diagnose = scripts.diagnosis_time();
        let public = self.options.domain_time();
        let keep = scripts.prune_time()
            + self
                .command(keys::AFTER_LIVE)
                .map_or(Duration::ZERO, RemoteCommand::ssh_time);
        let back = RemoteCommand::over_ssh(self.rollback_timeout())
            + self.options.poll_time(self.options.restored_timeout())
            + public
            + diagnose;
        let failure = public + diagnose;
        forward + self.options.poll_time(self.options.health_timeout) + failure + reload + keep.max(back)
    }
}

impl RollbackPlan {
    /// A person's choice stays live. There is no second switch, even after a failed check.
    pub fn switch_reserve(&self) -> Duration {
        let scripts = &self.scripts;
        scripts.switch_commands(&self.steps, &self.commands, scripts.tries)
            + self.options.poll_time(self.options.health_timeout)
            + scripts
                .prune_time()
                .max(self.options.domain_time() + scripts.diagnosis_time())
    }
}

impl Scripts {
    fn switch_commands(&self, steps: &[PlannedStep], commands: &[RemoteCommand], owner_checked: bool) -> Duration {
        // The panel's first command by site number checks the agent version once.
        let owner = if self.agent && !owner_checked {
            crate::agent::version().ssh_time()
        } else {
            Duration::ZERO
        };
        owner
            + steps
                .iter()
                .zip(commands)
                .skip_while(|(step, _)| step.key != keys::SWITCH)
                .take_while(|(step, _)| step.key != keys::HEALTH_CHECK)
                .map(|(_, command)| command.ssh_time())
                .sum::<Duration>()
    }

    pub(super) fn prune_timeout(&self) -> Duration {
        self.command_timeout
    }

    fn prune_time(&self) -> Duration {
        RemoteCommand::over_ssh(self.prune_timeout())
    }

    fn diagnosis_time(&self) -> Duration {
        if self.agent || self.root {
            crate::agent::site_diagnose(self.site.id, 0, false).ssh_time()
        } else {
            Duration::ZERO
        }
    }
}

impl DeployOptions {
    pub(super) fn restored_timeout(&self) -> Duration {
        self.health_timeout / 2
    }

    fn poll_time(&self, timeout: Duration) -> Duration {
        timeout.max(health::MIN_POLL) * if self.ask_app { 2 } else { 1 }
    }

    fn domain_time(&self) -> Duration {
        if self.ask_app {
            health::DOMAIN_TIMEOUT
        } else {
            Duration::ZERO
        }
    }
}

impl DeployPlan {
    /// Run within the job's deadline. The last preparation receives the latest safe switch time.
    pub async fn run_until(
        &self,
        runner: &(impl Runner + ?Sized),
        health: &(impl HealthChecker + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        deadline: Instant,
        prepare: impl AsyncFnOnce(Instant) -> bool,
    ) -> DeployOutcome {
        let ready = ready(deadline, self.switch_reserve(), prepare);
        run::deploy(self, runner, health, observer, ready).await
    }
}

impl RollbackPlan {
    /// Run a person's rollback within the same job limit, including any trial.
    pub async fn run_until(
        &self,
        runner: &(impl Runner + ?Sized),
        health: &(impl HealthChecker + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        deadline: Instant,
        prepare: impl AsyncFnOnce(Instant) -> bool,
    ) -> RollbackOutcome {
        let ready = ready(deadline, self.switch_reserve(), prepare);
        run::rollback(self, runner, health, observer, ready).await
    }
}

async fn ready(deadline: Instant, reserve: Duration, prepare: impl AsyncFnOnce(Instant) -> bool) -> bool {
    let Some(latest) = deadline.checked_sub(reserve) else {
        return false;
    };
    Instant::now() <= latest && prepare(latest).await && Instant::now() <= latest
}

/// From here on the health checks take so long that a normal deploy may not fit.
const LONG_HEALTH_CHECK: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub(super) struct Timings(Vec<(&'static str, Duration)>);

impl Timings {
    pub(super) fn record(&mut self, event: &StepEvent) {
        if let StepEvent::Finished {
            key,
            duration,
            status: step::StepStatus::Ok,
            ..
        } = event
        {
            self.0.push((key, *duration));
        }
    }

    pub(super) fn reason(mut self, migrated: bool, rollback: bool, health: Duration) -> String {
        let mut reason = if rollback {
            "Sokmo stopped the rollback before switching releases. There was too little time left to restart and check the site."
        } else {
            "Sokmo stopped the deploy before switching releases. There was too little time left to check the site and go back if needed."
        }.to_owned();
        if migrated {
            reason.push_str(&format!(" {NOT_REVERSED}."));
        }
        self.0.sort_by_key(|(_, duration)| std::cmp::Reverse(*duration));
        for (key, duration) in self.0.into_iter().take(2) {
            let what = match key {
                keys::DOWNLOAD => "The download step",
                keys::LINK_SHARED => "Linking the settings and files",
                keys::MIGRATE => "The database migration step",
                keys::BEFORE_LIVE => "Your command before going live",
                keys::TRY_RELEASE => "Trying the release",
                _ => continue,
            };
            reason.push_str(&format!(" {what} took {}.", words(duration)));
        }
        if health > LONG_HEALTH_CHECK {
            // Trying again alone would end here each time.
            reason.push_str(&format!(
                " Each health check may take {}. Set `SOKMO_HEALTH_TIMEOUT` in the panel's `.env` to {} seconds or less.",
                words(health),
                LONG_HEALTH_CHECK.as_secs()
            ));
        }
        reason.push_str(if rollback {
            " Try the rollback again."
        } else {
            " Try the deploy again."
        });
        reason
    }
}

fn words(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds == 0 {
        return "less than a second".into();
    }
    let mut parts = Vec::new();
    for (count, unit) in [(seconds / 60, "minute"), (seconds % 60, "second")] {
        if count > 0 {
            let suffix = if count == 1 { "" } else { "s" };
            parts.push(format!("{count} {unit}{suffix}"));
        }
    }
    parts.join(" ")
}
