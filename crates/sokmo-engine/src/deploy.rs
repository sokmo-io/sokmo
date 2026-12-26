//! Deploying a release, and rolling back to a kept one.
//!
//! The steps follow `docs/deployment.md` in Laravel for Rust 0.4.0 and Laravel for Go 0.4.0:
//!
//! 1. `download`: fetch the artifact into `releases/.partial-<folder>/`, check it, and rename it to
//!    `releases/<folder>/` only when it is complete (a `.sokmo-release` marker is written last). The
//!    signed URL reaches curl on standard input, never on a command line. A failed download
//!    deletes its partial directory.
//! 2. `link_shared`: link `shared/.env` and `shared/storage/` into the release. When `.env` has no
//!    `APP_KEY`, generate one on the server with the app's own `key:generate --show`.
//! 3. `migrate`: `./<bin> migrate --force`, from the new release.
//! 4. `try_release`: only for Laravel PHP, and only when the agent can. A second PHP-FPM on the server
//!    answers the health path from the new release, before any visitor gets it. A release that does not
//!    answer stops here: there is nothing to take back. When the server cannot run a second one now, the
//!    log says so and step 8 decides, as for every other site.
//! 5. `switch`: point `current` at the release with `ln -sfn` plus `mv -T` (one atomic rename),
//!    A release has the mark `.sokmo-not-live` from its download until its switch, and again after
//!    step 4 or 9 failed it. Only the newest marked one stays.
//!    Just before it, the release gets the hashed scripts and styles of the releases that were live
//!    before, for pages that are still open.
//! 6. `restart`: for Go, `./<bin> queue:restart` first, once (a warning if it fails), then
//!    `systemctl restart <slug>-web.service <slug>-worker@1.service ...`, every worker instance.
//! 7. `schedule_interrupt`: `./<bin> schedule:interrupt` (a warning if it fails).
//! 8. `health_check`: the agent asks the app on its own server until it answers `200` 3 times in a row
//!    (2 s apart), for up to 30 s. Then `GET https://<domain><health_path>` has to answer `200` once, for
//!    up to 30 s more. Without an agent that can ask, the public address has to do it 3 times.
//!    Only then releases beyond the newest 5 go (never the new or the previous one). Marked ones do
//!    not count.
//! 9. `rollback`: only when step 6, 7 or 8 failed, or the switch was cut off after it read
//!    `current`: diagnose, then restore and check the previous release unless the server failed. A release
//!    that works stays live when only the way from the visitors to the server is broken: see `reach.rs`.
//!
//! For Laravel PHP the agent runs the app's part of steps 2, 3 and 7, in the sandbox of the site's
//! services: a check of the PHP version and its extensions, `migrate`, `optimize`, `storage:link` and
//! `schedule:interrupt`. The web server is not restarted but reloaded, once the release is healthy.
//!
//! `current` only ever points at a release whose marker exists, so it never points at a
//! half-copied release.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Cause, Finding, diagnosis};

use tokio::time::Instant;

use crate::agent::HELPER;
use crate::error::{PlanError, ValidationError};
use crate::health::HealthChecker;
use crate::laravel_php::ReleaseTask;
use crate::runner::{OutputStream, RemoteCommand, Runner};
use crate::shell::quote;
use crate::site::{APP_KEY_EMPTY, APP_KEY_GIVEN, APP_KEY_LINE, LOCK_ENV};
use crate::step::{self, Observer, PlannedStep, StepEvent, run_command_step};
use crate::target::{
    Release, Runtime, ServerTarget, SiteTarget, parse_built_with, parse_release_folder, redact_url, release_folder,
    validate_artifact_url, validate_sha, validate_sha256,
};
use crate::trial::{self, Trial};
use crate::web_server::WebServer;

mod reach;

pub use reach::{DomainProblem, DomainTrouble};

/// The most byte ranges an artifact downloads in at once.
const DOWNLOAD_PARTS: u32 = 32;

/// An artifact gets one range for each 256 KiB, up to [`DOWNLOAD_PARTS`].
const DOWNLOAD_PART: u64 = 256 * 1024;

/// Artifacts at least this big (1 MiB) download in parallel ranges; smaller ones in one request.
const PARALLEL_DOWNLOAD_FROM: u64 = 1024 * 1024;

/// Settings for a deploy. The defaults follow the PRD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployOptions {
    /// How many releases to keep on the server, counting the new one. At least 2.
    pub keep_releases: usize,
    /// How long the health check may keep trying.
    pub health_timeout: Duration,
    /// The pause between health check requests.
    pub health_interval: Duration,
    /// How many `200` answers in a row the health check needs. More than one, so a release that
    /// answers once and then crashes (systemd restarts it every 5 seconds) is not taken as healthy.
    pub health_passes: u32,
    /// Whether the agent can ask the app on its own server, see [`SITE_ANSWER_AGENT`](crate::agent::SITE_ANSWER_AGENT).
    pub ask_app: bool,
    /// Whether the agent can try a release before visitors get it, see
    /// [`TRY_RELEASE_AGENT`](crate::trial::TRY_RELEASE_AGENT). Only for Laravel PHP.
    pub try_release: bool,
    /// The domain leads to another address than the server's own, so another server can answer for it.
    pub domain_elsewhere: bool,
    /// The site keeps its data in PostgreSQL on its own server. For all others a stopped PostgreSQL is no
    /// reason to keep a release that does not answer.
    pub postgres_here: bool,
    /// Folders of releases that were deployed and never worked. They are no good ones, also when they went live
    /// for a while or come from before the mark.
    pub never_worked: Vec<String>,
    /// The ID of the build on this server that packed the release, see [`crate::build`]. The release then
    /// comes from the server's agent, and [`Release::artifact_url`] has nothing to say. Each build needs a
    /// [`Release::build_id`] of its own, also of the same commit.
    pub built_here: Option<String>,
    /// A command that somebody wrote, to run in the new release after its migrations and before visitors get
    /// it. When it fails, the switch does not happen. Only for PHP.
    pub before_live: Option<String>,
    /// The same for after the release is live and healthy. When it fails, the release stays live.
    pub after_live: Option<String>,
    /// How long the download may take.
    pub download_timeout: Duration,
    /// How long `migrate --force` may take.
    pub migrate_timeout: Duration,
    /// How long each other command may take.
    pub command_timeout: Duration,
}

impl Default for DeployOptions {
    fn default() -> Self {
        Self {
            keep_releases: 5,
            health_timeout: Duration::from_secs(30),
            health_interval: Duration::from_secs(2),
            health_passes: 3,
            ask_app: false,
            try_release: false,
            domain_elsewhere: false,
            postgres_here: true,
            never_worked: Vec::new(),
            built_here: None,
            before_live: None,
            after_live: None,
            download_timeout: Duration::from_secs(15 * 60),
            migrate_timeout: Duration::from_secs(15 * 60),
            command_timeout: Duration::from_secs(120),
        }
    }
}

/// The steps of a deploy, in order.
pub mod keys {
    /// Download and unpack the artifact.
    pub const DOWNLOAD: &str = "download";
    /// Link `shared/.env` and `shared/storage/`.
    pub const LINK_SHARED: &str = "link_shared";
    /// Run `migrate --force`.
    pub const MIGRATE: &str = "migrate";
    /// Run the command that somebody wrote for before the switch.
    pub const BEFORE_LIVE: &str = "before_live";
    /// Ask the release beside the live one, without a visitor.
    pub const TRY_RELEASE: &str = "try_release";
    /// Point `current` at the release.
    pub const SWITCH: &str = "switch";
    /// Restart the web and worker units.
    pub const RESTART: &str = "restart";
    /// Run `schedule:interrupt`.
    pub const SCHEDULE_INTERRUPT: &str = "schedule_interrupt";
    /// Poll the health path.
    pub const HEALTH_CHECK: &str = "health_check";
    /// Run the command that somebody wrote for after the release is live.
    pub const AFTER_LIVE: &str = "after_live";
    /// Go back to the previous release when a later step failed.
    pub const ROLLBACK: &str = "rollback";
}

/// What `current` points at after a failed deploy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRelease {
    /// `current` was not touched: the release that was live before still is.
    Unchanged,
    /// The switch completed and `current` still points at the new release.
    New,
    /// `current` may point at either release: the rollback failed after it changed `current`, or
    /// the switch was cut off mid-way with nothing to go back to. Check the server.
    Unknown,
}

/// How a deploy ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployOutcome {
    /// Every step passed and the new release is live.
    Succeeded {
        /// The release now live.
        sha: String,
        /// The release that was live before, if any.
        previous: Option<String>,
    },
    /// A step failed and the deploy stopped.
    Failed {
        /// The key of the step that failed.
        step: &'static str,
        /// What went wrong.
        reason: String,
        /// What `current` points at now.
        live: LiveRelease,
        /// Findings when there was no working rollback command.
        cause: Cause,
    },
    /// The same server problem would affect either release.
    ServerProblem {
        /// The failed step.
        step: &'static str,
        /// Why rollback was skipped.
        reason: String,
        /// Server problems and suggested remedies.
        findings: Vec<Finding>,
        /// The switched release, or unknown if the switch was interrupted.
        live: LiveRelease,
    },
    /// The new release answers on its server and stays live. Visitors do not reach it, and going back would not help.
    OutOfReach {
        /// The failed step.
        step: &'static str,
        /// Why rollback was skipped.
        reason: String,
        /// Where the way from the visitors breaks.
        problem: DomainProblem,
    },
    /// A step after the switch failed, and `current` went back to the previous release.
    RolledBack {
        /// The key of the step that failed.
        step: &'static str,
        /// What went wrong.
        reason: String,
        /// The release live again.
        restored: String,
        /// Whether the previous release passed its own health check.
        restored_healthy: bool,
        /// Diagnosis of the failed release, or of the restored release if both failed.
        cause: Cause,
    },
}

impl DeployOutcome {
    /// The `deployments.status` value: `succeeded`, `failed` or `rolled_back`.
    pub fn status(&self) -> &'static str {
        match self {
            DeployOutcome::Succeeded { .. } => "succeeded",
            DeployOutcome::Failed { .. } | DeployOutcome::ServerProblem { .. } | DeployOutcome::OutOfReach { .. } => {
                "failed"
            }
            DeployOutcome::RolledBack { .. } => "rolled_back",
        }
    }
}

/// The steps that deploy one release of one site: 8, and one more when the release is tried first and for each
/// command that somebody wrote.
#[derive(Debug, Clone)]
pub struct DeployPlan {
    scripts: Scripts,
    release: Release,
    steps: Vec<PlannedStep>,
    commands: Vec<RemoteCommand>,
    options: DeployOptions,
}

impl DeployPlan {
    /// Builds the plan. Every input is validated here; a PHP site is refused without the agent.
    pub fn new(
        server: &ServerTarget,
        site: SiteTarget,
        release: Release,
        options: DeployOptions,
    ) -> Result<Self, PlanError> {
        Self::build(server, site, release, options, false)
    }

    pub(crate) fn build(
        server: &ServerTarget,
        site: SiteTarget,
        release: Release,
        options: DeployOptions,
        allow_file_url: bool,
    ) -> Result<Self, PlanError> {
        server.validate()?;
        validate_sha(&release.sha)?;
        if let Some(url) = &release.artifact_url {
            validate_artifact_url(url, allow_file_url)?;
        }
        if let Some(digest) = &release.artifact_sha256 {
            validate_sha256(digest)?;
        }
        let scripts = Scripts::new(server, site, &options)?;
        if let Some(build) = &options.built_here {
            crate::job::job_id_time(build).ok_or(ValidationError::Job)?;
            // Without the sum, nobody would notice a release that broke off on its way. Without a number of its
            // own, a build would find the folder of an earlier one of the same commit and use that.
            let whole = release.artifact_sha256.is_some() && release.build_id.is_some();
            if !whole || scripts.site.php.is_none() || !scripts.agent {
                return Err(ValidationError::Job.into());
            }
        }

        let folder = release_folder(&release.sha, release.build_id);
        parse_release_folder(&folder)?;
        let mut download = scripts.command(
            keys::DOWNLOAD,
            scripts.download(&release, options.built_here.as_deref()),
            match &release.artifact_url {
                _ if options.built_here.is_some() => format!("unpack the build into releases/{folder}"),
                Some(url) => format!("download {} into releases/{folder}", redact_url(url)),
                None => format!("check releases/{folder}"),
            },
            options.download_timeout,
        );
        // The URL may be signed: it goes to curl on standard input, as a config file line, so it
        // never shows in a process list on the server or in the ssh arguments on the panel.
        download.stdin = release
            .artifact_url
            .as_deref()
            .filter(|_| options.built_here.is_none())
            .map(|url| curl_url_config(url).into_bytes());
        let mut commands = vec![
            download,
            scripts.command(
                keys::LINK_SHARED,
                scripts.link_shared(&folder),
                format!("ln -s shared/.env shared/storage into releases/{folder}"),
                options.command_timeout + scripts.time_of(ReleaseTask::Check),
            ),
            scripts.command(
                keys::MIGRATE,
                scripts.migrate(&folder),
                scripts.migrate_display(),
                options.migrate_timeout + scripts.after_migrate_time(),
            ),
        ];
        let migrate = if scripts.site.php.is_some() {
            "Run migrations and optimize"
        } else {
            "Run migrations"
        };
        let mut labels = vec![
            (keys::DOWNLOAD, "Download the release"),
            (keys::LINK_SHARED, "Link .env and storage"),
            (keys::MIGRATE, migrate),
        ];
        if let Some(own) = &options.before_live {
            commands.push(scripts.own_command(keys::BEFORE_LIVE, &folder, own)?);
            labels.push((keys::BEFORE_LIVE, "Run your command before going live"));
        }
        if scripts.tries {
            commands.push(scripts.try_command(&folder)?);
            labels.push((keys::TRY_RELEASE, "Try the new release"));
        }
        commands.extend([
            scripts.switch_command(&folder),
            scripts.restart_command(false),
            scripts.interrupt_command(),
        ]);
        labels.extend([
            (keys::SWITCH, "Switch to the new release"),
            (keys::RESTART, "Restart the app and workers"),
            (keys::SCHEDULE_INTERRUPT, "Interrupt the scheduler"),
        ]);
        let mut steps = planned(&labels, &commands);
        steps.push(scripts.health_step(&steps));
        if let Some(own) = &options.after_live {
            let command = scripts.own_command(keys::AFTER_LIVE, &folder, own)?;
            steps.push(PlannedStep {
                position: next(&steps),
                key: keys::AFTER_LIVE,
                label: "Run your command after going live",
                command: command.display.clone(),
            });
            commands.push(command);
        }
        steps.push(PlannedStep {
            position: next(&steps),
            key: keys::ROLLBACK,
            label: "Roll back if anything failed",
            command: "point current back at the previous release, then restart".to_owned(),
        });

        Ok(Self {
            scripts,
            release,
            steps,
            commands,
            options,
        })
    }

    /// The steps, for storing as `pending` rows before the deploy starts.
    pub fn steps(&self) -> &[PlannedStep] {
        &self.steps
    }

    /// The command a step runs, by key. The health check and the rollback have none here.
    pub fn command(&self, key: &str) -> Option<&RemoteCommand> {
        self.commands
            .iter()
            .find(|command| command.key == format!("deploy.{key}"))
    }

    /// The command the rollback step runs to go back to `previous`.
    pub fn rollback_command(&self, previous: &str) -> Result<RemoteCommand, ValidationError> {
        parse_release_folder(previous)?;
        Ok(self.scripts.command(
            keys::ROLLBACK,
            self.scripts
                .rollback(previous, &release_folder(&self.release.sha, self.release.build_id)),
            format!("ln -sfn releases/{previous} current, then restart"),
            self.options.command_timeout.max(crate::site::UNIT_RESTART_TIMEOUT)
                + Duration::from_secs(SWITCH_WAITS.into())
                + self.scripts.time_of(ReleaseTask::Optimize)
                + self.scripts.time_of(ReleaseTask::Interrupt),
        ))
    }

    /// For PHP: empties the web server's cache of older releases, without losing a request.
    fn reload_command(&self) -> Option<RemoteCommand> {
        self.scripts.site.php?;
        let reload = self.scripts.unit("reload web");
        Some(
            self.scripts
                .command("reload", reload.clone(), reload, crate::site::UNIT_RESTART_TIMEOUT),
        )
    }

    /// What a release gets that stays live. `Err` when PHP could not start with it again, so it is none to keep.
    async fn keep(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        previous: Option<&str>,
    ) -> Result<(), String> {
        if let Some(reload) = self.reload_command()
            && let Err(error) = step::run_command(runner, observer, planned, &reload).await.result
        {
            // PHP would answer nothing after its next start.
            if error.contains(crate::uploads::UNUSABLE) {
                return Err(format!("PHP did not reload: {error}"));
            }
            let line = format!("The release is healthy, but the web server did not reload: {error}");
            step::say(observer, planned, line);
        }
        let folder = release_folder(&self.release.sha, self.release.build_id);
        let prune = self.scripts.prune_command(&folder, previous);
        prune_releases(&prune, runner, observer, planned).await;
        Ok(())
    }

    /// The site being deployed.
    pub fn site(&self) -> &SiteTarget {
        &self.scripts.site
    }

    /// The release being deployed.
    pub fn release(&self) -> &Release {
        &self.release
    }

    /// The URL the health check polls.
    pub fn health_url(&self) -> String {
        self.scripts.site.health_url()
    }
}

fn next(steps: &[PlannedStep]) -> u8 {
    steps.last().map_or(1, |step| step.position + 1)
}

/// Steps that run one command each, from position 1.
fn planned(labels: &[(&'static str, &'static str)], commands: &[RemoteCommand]) -> Vec<PlannedStep> {
    labels
        .iter()
        .zip(commands)
        .zip(1u8..)
        .map(|((&(key, label), command), position)| PlannedStep {
            position,
            key,
            label,
            command: command.display.clone(),
        })
        .collect()
}

/// Runs a deploy, reporting each step to `observer`.
///
/// Nothing before the switch touches `current`, so a failure there leaves the live release serving. A
/// failure after the switch triggers diagnosis before any rollback.
pub async fn run_deploy<R, H, O>(plan: &DeployPlan, runner: &R, health: &H, observer: &mut O) -> DeployOutcome
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let (steps, rollback_step) = plan.steps.split_at(plan.steps.len() - 1);
    let rollback_step = &rollback_step[0];
    let commands = &plan.commands;
    let switch = steps
        .iter()
        .position(|step| step.key == keys::SWITCH)
        .unwrap_or(steps.len());

    // Before the switch, a failure leaves `current` alone.
    let mut migrated = false;
    for index in 0..switch {
        if steps[index].key == keys::TRY_RELEASE {
            let (planned, command) = (&steps[index], &commands[index]);
            let folder = release_folder(&plan.release.sha, plan.release.build_id);
            let tried = Tried {
                folder: &folder,
                migrated,
                kept: false,
            };
            let Err(refused) = plan
                .scripts
                .try_release(runner, observer, planned, command, tried)
                .await
            else {
                continue;
            };
            step::finish(observer, planned, refused.started, &Err(refused.reason.clone()));
            skip_from(observer, steps, index + 1, "An earlier step failed.");
            step::skip(
                observer,
                rollback_step,
                "Nothing was switched, so there is nothing to take back.",
            );
            return refused.outcome(planned.key);
        }
        let mut watched = |event: StepEvent| {
            migrated |= ran_migrations(&event);
            observer.on_event(event);
        };
        let run = run_command_step(runner, &mut watched, &steps[index], &commands[index]).await;
        if steps[index].key == keys::DOWNLOAD
            && let Some(built_with) = built_with(&run.control)
        {
            observer.on_event(StepEvent::BuiltWith(built_with));
        }
        if let Err(mut reason) = run.result {
            if steps[index].key == keys::BEFORE_LIVE && migrated {
                reason = format!("{reason}. {NOT_REVERSED}");
            }
            skip_from(observer, &plan.steps, index + 1, "An earlier step failed.");
            return DeployOutcome::Failed {
                step: steps[index].key,
                reason,
                live: LiveRelease::Unchanged,
                cause: Cause::Unknown,
            };
        }
    }

    let mut since = switch_time();
    let mut previous = None;
    let mut new_or_unknown = LiveRelease::New;
    let mut failure = None;
    let mut out_of_reach = None;
    for index in switch..steps.len() {
        let planned = &steps[index];
        let started = step::start(observer, planned);
        if planned.key == keys::AFTER_LIVE {
            // The release is live and healthy. What fails now is no reason to take it back.
            if let Some(command) = plan.command(planned.key) {
                let run = step::run_command(runner, observer, planned, command).await;
                step::finish(observer, planned, started, &run.result);
            }
            continue;
        }
        let mut answered = None;
        let result = if planned.key == keys::HEALTH_CHECK {
            let mut check = health_check(plan.site(), &plan.options, runner, health, observer, planned).await;
            answered = check.answered(plan.site(), health).await;
            if check.result.is_ok() {
                check.result = plan.keep(runner, observer, planned, previous.as_deref()).await;
            }
            check.result
        } else {
            let run = step::run_command(runner, observer, planned, &commands[index]).await;
            if planned.key == keys::SWITCH {
                since = switched_at(&run.control).unwrap_or(since);
                previous = previous_release(&run.control, &release_folder(&plan.release.sha, plan.release.build_id));
                if run.lost {
                    // The server can have done all of it, whatever it could still say.
                    new_or_unknown = LiveRelease::Unknown;
                } else if run.result.is_err() && !has_control(&run.control, "switched") {
                    new_or_unknown = if run.control.iter().any(|line| line.starts_with("previous=")) {
                        LiveRelease::Unknown
                    } else {
                        LiveRelease::Unchanged
                    };
                }
            }
            if planned.key == keys::RESTART && run.result.is_err() {
                // The release from before can still run and answer.
                new_or_unknown = LiveRelease::Unknown;
            }
            run.result
        };
        let result = result.map_err(|reason| match migrated {
            true => format!("{reason}. {NOT_REVERSED}"),
            false => reason,
        });
        let Err(reason) = &result else {
            step::finish(observer, planned, started, &result);
            continue;
        };
        let mut cause = if new_or_unknown == LiveRelease::Unchanged {
            Cause::Unknown
        } else {
            plan.scripts
                .diagnose(runner, observer, planned, since, answered, false)
                .await
        };
        if let Cause::Domain(problem) = &cause
            && reach::stays_live(new_or_unknown, problem)
        {
            match plan.keep(runner, observer, planned, previous.as_deref()).await {
                Ok(()) => {
                    step::finish(observer, planned, started, &result);
                    out_of_reach = Some((planned.key, reason.clone(), problem.clone()));
                    // It is live, so the command for after that runs too.
                    continue;
                }
                Err(error) => {
                    step::say(observer, planned, error);
                    cause = Cause::Unknown;
                }
            }
        }
        step::finish(observer, planned, started, &result);
        failure = Some((planned.key, reason.clone(), cause));
        skip_from(observer, steps, index + 1, "An earlier step failed.");
        break;
    }

    if let Some((step, reason, problem)) = out_of_reach {
        let Finding { message: said, action } = &problem.finding;
        let why = format!("This version works, but visitors do not reach it, so it stays live. {said}. {action}");
        step::skip(observer, rollback_step, &why);
        return DeployOutcome::OutOfReach {
            step,
            reason: format!("Not rolled back: this version works, but visitors do not reach it. {said}. {reason}"),
            problem,
        };
    }
    let Some((step, reason, cause)) = failure else {
        step::skip(observer, rollback_step, "The new release is healthy.");
        return DeployOutcome::Succeeded {
            sha: plan.release.sha.clone(),
            previous,
        };
    };
    if let Cause::Server(findings) = cause {
        let summary = messages(&findings);
        step::skip(
            observer,
            rollback_step,
            &format!("The server has a problem, not the release: {summary}"),
        );
        return DeployOutcome::ServerProblem {
            step,
            reason: format!("Not rolled back: the server has a problem. {summary}. {reason}"),
            findings,
            live: new_or_unknown,
        };
    }
    let Some(previous) = previous else {
        let why = match new_or_unknown {
            LiveRelease::Unchanged => "An earlier step failed.",
            LiveRelease::New => "There is no previous release to go back to.",
            LiveRelease::Unknown => "It is not known which release is live.",
        };
        step::skip(observer, rollback_step, why);
        return DeployOutcome::Failed {
            step,
            reason,
            live: new_or_unknown,
            cause,
        };
    };
    let started = step::start(observer, rollback_step);
    let mut restored_since = switch_time();
    let (rollback, switched_back) = match plan.rollback_command(&previous) {
        Ok(command) => {
            let run = step::run_command(runner, observer, rollback_step, &command).await;
            restored_since = switched_at(&run.control).unwrap_or(restored_since);
            (
                run.result,
                run.lost || has_control(&run.control, "switched") || has_control(&run.control, "restoring"),
            )
        }
        Err(error) => (Err(error.to_string()), false),
    };
    if let Err(error) = &rollback {
        step::finish(observer, rollback_step, started, &rollback);
        return DeployOutcome::Failed {
            step,
            reason: format!("{reason}. The rollback also failed: {error}"),
            cause,
            live: if switched_back {
                LiveRelease::Unknown
            } else {
                new_or_unknown
            },
        };
    }

    let options = DeployOptions {
        health_passes: 1,
        health_timeout: plan.options.health_timeout / 2,
        ..plan.options.clone()
    };
    let restored = plan
        .scripts
        .check_restored(runner, health, observer, rollback_step, &options, restored_since)
        .await;
    let restored_healthy = restored.is_ok();
    let (reason, cause) = match restored {
        Err((failure, cause)) => {
            step::finish(observer, rollback_step, started, &Err(failure.clone()));
            (
                with_findings(format!("{failure}. Original failure: {reason}"), &cause),
                cause,
            )
        }
        Ok(()) => {
            step::finish(observer, rollback_step, started, &Ok(()));
            (with_findings(reason, &cause), cause)
        }
    };
    DeployOutcome::RolledBack {
        step,
        reason,
        restored: previous,
        restored_healthy,
        cause,
    }
}

/// The agent ends the command after 10 minutes, and has to say so.
const OWN_COMMAND_TIMEOUT: Duration = Duration::from_secs(11 * 60);

/// A release that did not pass its trial. `current` was not touched.
struct Tried<'a> {
    folder: &'a str,
    /// Its migrations ran just before.
    migrated: bool,
    /// Somebody goes back to it.
    kept: bool,
}

struct Refused {
    started: Instant,
    reason: String,
    cause: Cause,
}

impl Refused {
    fn outcome(self, step: &'static str) -> DeployOutcome {
        let Self { reason, cause, .. } = self;
        let live = LiveRelease::Unchanged;
        match cause {
            Cause::Server(findings) => DeployOutcome::ServerProblem {
                step,
                reason,
                findings,
                live,
            },
            cause => DeployOutcome::Failed {
                step,
                reason,
                live,
                cause,
            },
        }
    }
}

/// Instead of a download, when a build on this server made the release. It arrives on standard input.
const FROM_BUILD: &str = r#"echo "Taking the build of this server"
cat > "$tmp/.artifact"
[ -s "$tmp/.artifact" ] || fail "The build is no longer on the server. Deploy again to build it once more."
"#;

const NOT_REVERSED: &str = "Its migrations have already run and were not reversed";

/// Laravel says `Nothing to migrate.` when there was none.
fn ran_migrations(event: &StepEvent) -> bool {
    matches!(event, StepEvent::Output { key, line, .. }
        if *key == keys::MIGRATE && line.text.contains("Running migrations."))
}

const VISITORS_AWAY: &str = "The release from before is back, and visitors do not reach it either";
const RESTORED_FAILED: &str = "Rolled back, but the previous release is failing too: the server may be the problem";

// Use the journal host's clock unless the switch was cut short.
fn switched_at(control: &[String]) -> Option<u64> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("switched_at=")?.parse().ok())
}

fn switch_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn messages(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|finding| finding.message.as_str())
        .collect::<Vec<_>>()
        .join(". ")
}

fn with_findings(reason: String, cause: &Cause) -> String {
    if cause.findings().is_empty() {
        reason
    } else {
        format!("{reason}. {}", messages(cause.findings()))
    }
}

fn has_control(control: &[String], message: &str) -> bool {
    control.iter().any(|line| line == message)
}

/// The steps that put a kept release back live (US-4): 4, and one more when the release is tried first.
/// Migrations are not reversed.
#[derive(Debug, Clone)]
pub struct RollbackPlan {
    scripts: Scripts,
    folder: String,
    sha: String,
    steps: Vec<PlannedStep>,
    commands: Vec<RemoteCommand>,
    options: DeployOptions,
}

/// How a rollback to a kept release ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollbackOutcome {
    /// The release is live and healthy.
    Succeeded {
        /// The release now live.
        sha: String,
        /// The release that was live before.
        previous: Option<String>,
    },
    /// A step failed.
    Failed {
        /// The key of the step that failed.
        step: &'static str,
        /// What went wrong.
        reason: String,
        /// Whether `current` already pointed at the chosen release when the step failed.
        switched: bool,
        /// The switch was cut off or the restart did not succeed, so nobody knows which release the app runs.
        interrupted: bool,
        /// Diagnosis after the switch.
        cause: Cause,
        /// The result of checking the chosen release, if switched.
        restored_healthy: Option<bool>,
    },
    /// The release is live and answers on its server, but visitors do not reach it.
    OutOfReach {
        /// The failed step.
        step: &'static str,
        /// What the check saw.
        reason: String,
        /// Where the way from the visitors breaks.
        problem: DomainProblem,
    },
}

impl RollbackPlan {
    /// Builds the plan to put `folder`, a release kept on the server, back live.
    pub fn new(
        server: &ServerTarget,
        site: SiteTarget,
        folder: &str,
        options: DeployOptions,
    ) -> Result<Self, PlanError> {
        server.validate()?;
        let (sha, _) = parse_release_folder(folder)?;
        let scripts = Scripts::new(server, site, &options)?;
        let (mut commands, mut labels) = if scripts.tries {
            (
                vec![scripts.rollback_try_command(folder)?, scripts.switch_command(folder)],
                vec![(keys::TRY_RELEASE, "Try the chosen release")],
            )
        } else {
            (vec![scripts.rollback_switch_command(folder)], Vec::new())
        };
        commands.extend([scripts.restart_command(true), scripts.interrupt_command()]);
        labels.extend([
            (keys::SWITCH, "Switch to the chosen release"),
            (keys::RESTART, "Restart the app and workers"),
            (keys::SCHEDULE_INTERRUPT, "Interrupt the scheduler"),
        ]);
        let mut steps = planned(&labels, &commands);
        steps.push(scripts.health_step(&steps));
        Ok(Self {
            scripts,
            sha: sha.to_owned(),
            folder: folder.to_owned(),
            steps,
            commands,
            options,
        })
    }

    /// The steps, in order.
    pub fn steps(&self) -> &[PlannedStep] {
        &self.steps
    }
}

/// Puts a kept release back live: a trial if there is one, switch, restart, `schedule:interrupt`, health
/// check.
///
/// When the health check fails, `current` stays on the chosen release: the owner asked for it.
pub async fn run_rollback<R, H, O>(plan: &RollbackPlan, runner: &R, health: &H, observer: &mut O) -> RollbackOutcome
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let (steps, health_step) = plan.steps.split_at(plan.steps.len() - 1);
    let health_step = &health_step[0];
    let mut previous = None;
    let mut switched = false;
    let mut since = switch_time();
    let mut failure = None;
    for (index, (planned, command)) in steps.iter().zip(&plan.commands).enumerate() {
        if planned.key == keys::TRY_RELEASE {
            let tried = Tried {
                folder: &plan.folder,
                migrated: false,
                kept: true,
            };
            let Err(refused) = plan
                .scripts
                .try_release(runner, observer, planned, command, tried)
                .await
            else {
                continue;
            };
            step::finish(observer, planned, refused.started, &Err(refused.reason.clone()));
            skip_from(observer, &plan.steps, index + 1, "An earlier step failed.");
            return RollbackOutcome::Failed {
                step: planned.key,
                reason: refused.reason,
                switched,
                interrupted: false,
                cause: refused.cause,
                restored_healthy: None,
            };
        }
        let run = run_command_step(runner, observer, planned, command).await;
        if planned.key == keys::SWITCH {
            since = switched_at(&run.control).unwrap_or(since);
            switched = has_control(&run.control, "switched") || run.result.is_ok();
            previous = previous_release(&run.control, &plan.folder);
        }
        if let Err(reason) = run.result {
            // Without a restart, an answer of the app does not say which release it is.
            if planned.key == keys::SWITCH || (planned.key == keys::RESTART && run.lost) {
                skip_from(observer, &plan.steps, index + 1, "An earlier step failed.");
                return RollbackOutcome::Failed {
                    step: planned.key,
                    reason,
                    switched,
                    interrupted: run.lost || run.control.iter().any(|line| line.starts_with("previous=")),
                    cause: Cause::Unknown,
                    restored_healthy: None,
                };
            }
            skip_from(observer, steps, index + 1, "An earlier step failed.");
            failure = Some((planned.key, reason));
            break;
        }
    }

    let planned = health_step;
    let started = step::start(observer, planned);
    let not_restarted = failure.as_ref().is_some_and(|(key, _)| *key == keys::RESTART);
    if let Err((reason, cause)) = plan
        .scripts
        .check_restored(runner, health, observer, planned, &plan.options, since)
        .await
    {
        step::finish(observer, planned, started, &Err(reason.clone()));
        if let Cause::Domain(problem) = &cause
            && failure.is_none()
            && reach::stays_live(LiveRelease::New, problem)
        {
            return RollbackOutcome::OutOfReach {
                step: planned.key,
                reason: format!(
                    "This version works, but visitors do not reach it. {}. {reason}",
                    problem.finding.message
                ),
                problem: problem.clone(),
            };
        }
        let (step, reason) = match failure {
            Some((key, earlier)) => (key, format!("{reason}. {earlier}")),
            None => (planned.key, reason),
        };
        return RollbackOutcome::Failed {
            step,
            reason: with_findings(reason, &cause),
            switched,
            interrupted: not_restarted,
            cause,
            restored_healthy: Some(false),
        };
    }
    if failure.is_none() {
        let prune = plan.scripts.prune_command(&plan.folder, previous.as_deref());
        prune_releases(&prune, runner, observer, planned).await;
    }
    if not_restarted {
        let line = "The app answers, but it did not restart, so this can be the release from before.";
        step::say(observer, planned, line.to_owned());
    }
    step::finish(observer, planned, started, &Ok(()));
    if let Some((step, reason)) = failure {
        return RollbackOutcome::Failed {
            step,
            reason,
            switched,
            interrupted: not_restarted,
            cause: Cause::Unknown,
            restored_healthy: (!not_restarted).then_some(true),
        };
    }
    RollbackOutcome::Succeeded {
        sha: plan.sha.clone(),
        previous,
    }
}

/// Old releases that stay are no reason to fail: the next deploy tries again.
async fn prune_releases<R, O>(prune: &RemoteCommand, runner: &R, observer: &mut O, planned: &PlannedStep)
where
    R: Runner + ?Sized,
    O: Observer + ?Sized,
{
    if let Err(error) = step::run_command(runner, observer, planned, prune).await.result {
        let line = format!("The release is healthy, but old ones are still there: {error}");
        step::say(observer, planned, line);
    }
}

fn skip_from<O: Observer + ?Sized>(observer: &mut O, steps: &[PlannedStep], from: usize, why: &str) {
    for planned in steps.iter().skip(from) {
        step::skip(observer, planned, why);
    }
}

/// Reads `previous=<folder>` from the switch step. Anything that is not a valid folder, or is the
/// release just deployed, means there is nothing to go back to.
fn previous_release(control: &[String], new_folder: &str) -> Option<String> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("previous="))
        .filter(|folder| parse_release_folder(folder).is_ok() && *folder != new_folder)
        .map(str::to_owned)
}

/// Reads `built_with=<language> <version>` from the download step.
fn built_with(control: &[String]) -> Option<String> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("built_with="))
        .and_then(parse_built_with)
        .map(str::to_owned)
}

struct HealthReport {
    result: Result<(), String>,
    last_status: Option<u16>,
    /// The app itself answered on its server, so the status is only about the public address.
    app_answers: bool,
}

/// What a health check says about the reason.
enum Answered<'a> {
    /// The app was asked for this path. Without one, only the public address gave this status.
    Status(Option<&'a str>, u16),
    /// The app is fine, and visitors do not reach its server.
    Domain(DomainProblem),
}

impl HealthReport {
    async fn answered<'a>(&self, site: &'a SiteTarget, health: &(impl HealthChecker + ?Sized)) -> Option<Answered<'a>> {
        if self.app_answers
            && self.result.is_err()
            && let Some(problem) = health.domain_problem().await
        {
            return Some(Answered::Domain(problem));
        }
        let path = (!self.app_answers).then_some(site.health_path.as_str());
        self.last_status.map(|status| Answered::Status(path, status))
    }
}

/// Checks the site after a switch. When the agent can, the app itself has to answer on its own server
/// first: the domain can still lead to another server, which answers `200` for a site that is broken here.
async fn health_check<R, H, O>(
    site: &SiteTarget,
    options: &DeployOptions,
    runner: &R,
    health: &H,
    observer: &mut O,
    planned: &PlannedStep,
) -> HealthReport
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    if !options.ask_app {
        let public = Asked::<R, H>::Public(health, site.health_url());
        return poll(&public, options.health_passes, options, observer, planned).await;
    }
    let app = match crate::agent::site_answer(site.id, &site.health_path) {
        Ok(command) => Asked::<R, H>::App(runner, command, &site.health_path),
        Err(error) => {
            return HealthReport {
                result: Err(error.to_string()),
                last_status: None,
                app_answers: false,
            };
        }
    };
    let report = poll(&app, options.health_passes, options, observer, planned).await;
    if report.result.is_err() {
        return report;
    }
    step::say(observer, planned, "The app answers on this server.".into());
    if options.domain_elsewhere {
        let domain = &site.domain;
        let line = format!("{domain} leads to another address than this server, so another server can answer there.");
        step::say(observer, planned, line);
    }
    // The app has shown that it stays up.
    let mut report = poll(
        &Asked::<R, H>::Public(health, site.health_url()),
        1,
        options,
        observer,
        planned,
    )
    .await;
    report.app_answers = true;
    match &mut report.result {
        Ok(()) => step::say(observer, planned, "The public address answers.".into()),
        Err(reason) => reason.insert_str(0, "The app itself answered on its server, but "),
    }
    report
}

/// Who a health check asks.
enum Asked<'a, R: ?Sized, H: ?Sized> {
    /// The app on its own server, through the agent, for this path.
    App(&'a R, RemoteCommand, &'a str),
    /// The public address.
    Public(&'a H, String),
}

impl<R: Runner + ?Sized, H: HealthChecker + ?Sized> Asked<'_, R, H> {
    /// The status, and for the public address how long it took. `Err` without an answer.
    async fn ask(&self) -> Result<(u16, Option<Duration>), String> {
        let (runner, command) = match self {
            Self::App(runner, command, _) => (runner, command),
            Self::Public(health, url) => {
                let response = health.check(url).await.map_err(|error| error.to_string())?;
                return Ok((response.status, Some(response.elapsed)));
            }
        };
        let mut running = runner.run(command).await.map_err(|error| error.to_string())?;
        let (mut status, mut last) = (None, String::new());
        while let Some(line) = running.next_line().await {
            if line.stream == OutputStream::Stdout {
                status = line.text.trim().parse().ok();
            }
            last = line.text;
        }
        let exit = running.wait().await.map_err(|error| error.to_string())?;
        match status {
            Some(0) if exit.success() => Err("gave no answer".into()),
            Some(status) if exit.success() => Ok((status, None)),
            _ => Err(format!("could not be asked: {last}")),
        }
    }

    /// The request, as the log shows it.
    fn request(&self) -> String {
        match self {
            Self::App(_, _, path) => format!("GET {path} on this server"),
            Self::Public(_, url) => format!("GET {url}"),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::App(..) => "The app itself",
            Self::Public(_, url) => url,
        }
    }
}

/// Asks until the answer was `200` for `needed` times in a row or the time runs out.
async fn poll<R, H, O>(
    asked: &Asked<'_, R, H>,
    needed: u32,
    options: &DeployOptions,
    observer: &mut O,
    planned: &PlannedStep,
) -> HealthReport
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let (request, name) = (asked.request(), asked.name());
    let mut last_status = None;
    let deadline = Instant::now() + options.health_timeout;
    let needed = needed.max(1);
    let mut attempt = 0u32;
    let mut in_a_row = 0u32;
    let mut ever_up = false;
    let result = loop {
        attempt += 1;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let last = match tokio::time::timeout(remaining.max(Duration::from_millis(1)), asked.ask()).await {
            Ok(Ok((200, elapsed))) => {
                last_status = Some(200);
                in_a_row += 1;
                ever_up = true;
                let took = elapsed.map_or(String::new(), |elapsed| format!(" in {} ms", elapsed.as_millis()));
                step::say(
                    observer,
                    planned,
                    format!("Attempt {attempt}: {request} answered 200{took} ({in_a_row} of {needed} in a row)"),
                );
                if in_a_row >= needed {
                    break Ok(());
                }
                "answered 200".to_owned()
            }
            other => {
                in_a_row = 0;
                let last = match other {
                    Ok(Ok((status, _))) => {
                        last_status = Some(status);
                        format!("answered {status}")
                    }
                    Ok(Err(error)) => error,
                    Err(_) => "did not answer in time".to_owned(),
                };
                step::say(observer, planned, format!("Attempt {attempt}: {request} {last}"));
                last
            }
        };
        if Instant::now() + options.health_interval >= deadline {
            let seconds = options.health_timeout.as_secs();
            break Err(if ever_up {
                format!(
                    "{name} answered 200 but did not stay up: it must answer 200 {needed} times in a row within \
                     {seconds} seconds (last: {last})"
                )
            } else {
                format!("{name} did not answer 200 within {seconds} seconds (last: {last})")
            });
        }
        tokio::time::sleep(options.health_interval).await;
    };
    HealthReport {
        result,
        last_status,
        app_answers: false,
    }
}

/// A curl config file line that sets `url`. Inside double quotes, curl reads `\\` and `\"` as
/// escapes; the URL was validated to hold no whitespace or control characters.
fn curl_url_config(url: &str) -> String {
    let escaped = url.replace('\\', "\\\\").replace('"', "\\\"");
    format!("url = \"{escaped}\"\n")
}

/// The agent is permitted to invoke only dash as the validated site user.
pub fn as_user_prefix(root: bool, user: &str) -> String {
    if root {
        format!("runuser -u {user} -- sh")
    } else {
        format!("sudo -n -u {user} /usr/bin/dash")
    }
}

/// Shell lines that wait until no other command of the site migrates, changes what is live or deletes a
/// release. One whose connection broke goes on, so the next one can start beside it. The lock ends with the
/// script, or with a program that it became.
fn lock_releases(seconds: u8) -> String {
    format!("exec 9< releases\nflock -w {seconds} 9 || {STILL_RUNNING}\n")
}

const STILL_RUNNING: &str =
    r#"fail "Another command of this site is still running. Wait for it to finish, then try again.""#;

/// The agent can wait for its turn before each command, and systemd takes a moment to start it.
const AGENT_WAITS: Duration = Duration::from_secs(120);

/// How long a switch waits for another one, which can have many files to link.
const SWITCH_WAITS: u8 = 50;

/// A shell condition: the agent runs no Artisan command of a deploy. Those run apart from the script that
/// asked for them, and without the lock on `releases`.
fn artisan_rests(site: &SiteTarget) -> String {
    if site.php.is_none() {
        return "true".into();
    }
    format!(
        "case $(systemctl is-active {} 2>/dev/null || true) in inactive | failed | unknown) ;; *) false ;; esac",
        quote(&site.artisan_unit())
    )
}

/// A rollback of a PHP site leaves this file before it asks the agent, which can wait for its turn, and takes
/// it away with the switch.
const GOING_BACK: &str = "releases/.sokmo-going-back";

/// Shell lines, in the folder of the site, that fail while the agent can still be busy with a switch. The
/// mark of a rollback that was cut off counts for 15 minutes: its own time is over before that.
pub fn live_rests(site: &SiteTarget) -> String {
    format!(
        "{}\n[ -z \"$(find {GOING_BACK} -mmin -15 2>/dev/null)\" ]",
        artisan_rests(site)
    )
}

/// A retry can use a complete folder even after its download URL has expired.
pub fn check_release(server: &ServerTarget, site: SiteTarget, folder: &str) -> Result<RemoteCommand, PlanError> {
    parse_release_folder(folder)?;
    let scripts = Scripts::new(server, site, &DeployOptions::default())?;
    Ok(scripts.command(
        "cached",
        scripts.as_app(format!(
            r#"{}if complete "$folder"; then echo cached; fi"#,
            scripts.header(folder)
        )),
        format!("check releases/{folder}"),
        Duration::from_secs(5),
    ))
}

/// Lists complete rollback targets in marker order, including any protected during pruning.
pub fn list_releases(server: &ServerTarget, site: SiteTarget) -> Result<RemoteCommand, PlanError> {
    let scripts = Scripts::new(server, site, &DeployOptions::default())?;
    Ok(RemoteCommand {
        key: "site.releases".into(),
        script: scripts.as_app(format!("{}kept\necho end\n", scripts.header(""))),
        display: "list kept releases".into(),
        stdin: None,
        timeout: Duration::from_secs(5),
    })
}

/// [`list_releases`] of several sites in one command. Each list stands behind the line `site <id>`. One that
/// has no `end` is not whole, and a site that does not answer holds up the others for five seconds.
pub fn list_releases_of(server: &ServerTarget, sites: Vec<SiteTarget>) -> Result<RemoteCommand, PlanError> {
    let mut script = String::new();
    for site in sites {
        let id = site.id;
        let scripts = Scripts::new(server, site, &DeployOptions::default())?;
        let list = quote(&format!("{}kept\necho end\n", scripts.header("")));
        let list = scripts.app_line(&format!("exec timeout 5 sh -c {list}"));
        script.push_str(&format!("echo 'site {id}'\n{list} || true\n"));
    }
    Ok(RemoteCommand {
        key: "site.releases".into(),
        script,
        display: "list the kept releases of the sites".into(),
        stdin: None,
        timeout: Duration::from_secs(60),
    })
}

const RELEASE_CHECKS: &str = r#"
complete() {
  dir="releases/$1"
  [ ! -L "$dir" ] && [ -f "$dir/.sokmo-release" ] && [ ! -L "$dir/.sokmo-release" ] &&
    printf '%s\n' "$1" | cmp -s - "$dir/.sokmo-release" &&
    {app} &&
    views_present
}
linked() {
  complete "$1" && [ -L "releases/$1/.env" ] && [ -L "releases/$1/storage" ]
}
kept() {
  set --
  for marker in releases/*/.sokmo-release; do
    name=${marker#releases/}
    name=${name%/.sokmo-release}
    case "$name" in ''|*[!0-9a-f-]*) continue ;; esac
    printf '%s\n' "$name" | grep -Eq '^[0-9a-f]{7,64}(-[1-9][0-9]{0,19})?$' || continue
    if linked "$name"; then set -- "$@" "$marker"; fi
  done
  if [ "$#" -gt 0 ]; then
    markers=$(ls -1t "$@") || return 1
    for marker in $markers; do
      name=${marker#releases/}
      echo "${name%/.sokmo-release}"
    done
  fi
}
"#;

/// Deletes the releases that never went live, except the newest one: a second try of it needs no
/// download. A switch that was cut off can leave the mark on the live release, so that one and the one
/// before it (`$1`) stay too.
const PRUNE_NOT_LIVE: &str = r#"
prune_not_live() {
  live=''
  if [ -L current ]; then live=$(basename "$(readlink current)"); fi
  newest=''
  for mark in $(ls -1t releases/*/.sokmo-not-live 2>/dev/null || true); do
    name=${mark#releases/}
    name=${name%/.sokmo-not-live}
    printf '%s\n' "$name" | grep -Eq '^[0-9a-f]{7,64}(-[1-9][0-9]{0,19})?$' || continue
    if [ "$name" = "$folder" ] || [ "$name" = "$live" ] || [ "$name" = "$1" ]; then continue; fi
    if [ -z "$newest" ]; then newest=$name; continue; fi
    if rm -f -- "releases/$name/.sokmo-release" && rm -rf -- "releases/$name"; then
      echo "Removed release $name, which never went live"
    else
      echo "Could not remove release $name" >&2
    fi
  done
}
"#;

/// A page that was open before a deploy still asks for the scripts and styles it was built with. So the
/// release that goes live also gets those of the other releases that were live, as hard links, which take
/// no space. Only files with a hash in their name: another content always has another name.
/// `.sokmo-older-files` names what came from elsewhere. It is made anew each time and never handed on, so
/// the files of a release that is gone stay for a few deploys at most.
const OLDER_FILES: &str = r#"
older_files() {
  at=public/build/assets
  list="$rel/.sokmo-older-files"
  hashed='^[A-Za-z0-9_][A-Za-z0-9_.-]*-[A-Za-z0-9_-]{8}[.][a-z0-9]+([.](map|gz|br))?$'
  for dir in public public/build "$at"; do
    if [ -L "$rel/$dir" ]; then return 0; fi
  done
  if [ -f "$list" ]; then
    if [ -d "$rel/$at" ]; then
      grep -E "$hashed" "$list" | (cd "$rel/$at" && xargs rm -f --) || return 1
    fi
    rm -f -- "$list"
  fi
  for name in $(kept); do
    from="releases/$name"
    if [ "$name" = "$folder" ] || [ ! -d "$from/$at" ] || [ -L "$from/$at" ]; then continue; fi
    if [ -f "$from/.sokmo-not-live" ] && [ "$name" != "$previous" ]; then continue; fi
    not_its_own=/dev/null
    if [ -f "$from/.sokmo-older-files" ]; then not_its_own="$from/.sokmo-older-files"; fi
    find "$from/$at" -maxdepth 1 -type f | sed 's|.*/||' | grep -E "$hashed" | grep -vxF -f "$not_its_own" |
      while read -r file; do
        # A web server sends app.js.gz in place of app.js, so both have to come from one build.
        plain=${file%.gz}
        plain=${plain%.br}
        if [ -e "$rel/$at/$file" ] || [ -e "$rel/$at/$plain" ]; then continue; fi
        printf '%s\n' "$file"
      done > "$list.new"
    if [ ! -s "$list.new" ]; then continue; fi
    mkdir -p -- "$rel/$at" || return 1
    cat "$list.new" >> "$list" || return 1
    (cd "$from/$at" && xargs sh -c 'ln -- "$@" "$0"' "$base/$rel/$at") < "$list.new" || return 1
  done
  rm -f -- "$list.new"
  if [ -f "$list" ]; then
    echo "Kept $(wc -l < "$list" | tr -d ' ') scripts and styles of earlier releases for pages that are still open"
  fi
}
older_files || echo "Pages that are open now may miss their old scripts and styles." >&2
"#;

/// The build workflow writes one line, such as `Go 1.27.1`, next to the binary. Older builds have no such file.
const BUILT_WITH: &str = r#"
built_with() {
  file="releases/$folder/.sokmo-built-with"
  if [ -f "$file" ] && [ ! -L "$file" ]; then
    echo "sokmo:built_with=$(head -c 64 "$file" | head -n 1)"
  fi
}
"#;

const INTERRUPT_FAILED: &str = "schedule:interrupt failed; the scheduler picks up the release at the next minute.";

/// What a PHP release must hold. The archive comes from a build we do not control.
const PHP_RELEASE: &str = r#"for item in artisan vendor/autoload.php public/index.php; do
  [ -f "$tmp/$item" ] || fail "The artifact has no $item. Build it with composer install, and pack the app at its top level."
done
[ ! -L "$tmp/public" ] || fail "public in the artifact is a link. It must be a directory."
odd=$(find "$tmp" ! -type f ! -type d ! -type l | wc -l)
[ "$odd" -eq 0 ] || fail "The artifact has files that are not plain files, such as devices or pipes."
"#;

/// A web server follows links, and it can read more than a site may show, such as the certificates of other
/// sites. PHP could move a link from another folder into `public/`, so this holds for the whole release.
const PHP_LINKS_STAY_INSIDE: &str = r#"find "$rel" -type l -exec sh -c '
root=$(realpath -- "$1") || exit 1
shift
for link do
  to=$(realpath -m -- "$link") || to=
  case "$to" in
    "$root"/*) ;;
    *) printf "%s\n" "$link" | tr -d "[:cntrl:]" >&2; echo >&2; exit 1 ;;
  esac
done' sh "$base" {} + || fail "The release has a link that leads out of the site (above). Remove it from the build."
"#;

/// Caches from the build or from an earlier environment must not decide which database is migrated.
/// The release that serves keeps its own until `optimize` replaces them, and migrates without it, see
/// [`MIGRATE_CONFIG`](crate::laravel_php::MIGRATE_CONFIG).
const PHP_PREPARE: &str = r#"mkdir -p -- "$rel/bootstrap/cache"
rm -f -- "$rel/{migrate_config}"
if [ ! -L current ] || [ "$(basename "$(readlink current)")" != "$folder" ]; then
  rm -f -- "$rel/bootstrap/cache/config.php" "$rel/bootstrap/cache/events.php" "$rel"/bootstrap/cache/routes-*.php
fi
setfacl -m u:{user}:x -- "$rel"
setfacl -R -m u:{user}:rX,d:u:{user}:rx -- "$rel/public"
"#;

/// Builds the shell scripts for one site. Every value is validated, then quoted once, into a
/// shell variable at the top of each script.
///
/// File work and app commands (`migrate`, `key:generate`, `queue:restart`, `schedule:interrupt`)
/// run as the site's own user, so everything in the site directory stays owned by the user the
/// units run as: through `runuser` when the panel connects as root, through `sudo -n -u` otherwise.
/// `systemctl restart` runs as root: directly, or through `sudo -n` for other users.
#[derive(Debug, Clone)]
struct Scripts {
    site: SiteTarget,
    web_server: WebServer,
    root: bool,
    agent: bool,
    keep_releases: usize,
    postgres_here: bool,
    never_worked: Vec<String>,
    command_timeout: Duration,
    /// Whether a release is tried before its switch.
    tries: bool,
}

impl Scripts {
    fn new(server: &ServerTarget, site: SiteTarget, options: &DeployOptions) -> Result<Self, PlanError> {
        site.validate()?;
        let agent = server.user == crate::agent::USER;
        if site.runtime == Runtime::Php && !agent {
            return Err(PlanError::NeedsAgent(Runtime::Php));
        }
        if options.keep_releases < 2 {
            return Err(ValidationError::KeepReleases.into());
        }
        Ok(Self {
            tries: options.try_release && site.php.is_some(),
            site,
            web_server: server.web_server,
            root: !server.needs_sudo(),
            agent,
            keep_releases: options.keep_releases,
            postgres_here: options.postgres_here,
            never_worked: options.never_worked.clone(),
            command_timeout: options.command_timeout,
        })
    }

    async fn check_restored(
        &self,
        runner: &(impl Runner + ?Sized),
        health: &(impl HealthChecker + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        options: &DeployOptions,
        since: u64,
    ) -> Result<(), (String, Cause)> {
        let check = health_check(&self.site, options, runner, health, observer, planned).await;
        let answered = check.answered(&self.site, health).await;
        if let Err(error) = check.result {
            let cause = self.diagnose(runner, observer, planned, since, answered, true).await;
            let said = match &cause {
                Cause::Domain(_) => VISITORS_AWAY,
                _ => RESTORED_FAILED,
            };
            return Err((format!("{said}. {error}"), cause));
        }
        step::say(observer, planned, "The previous release is up again.".into());
        Ok(())
    }

    async fn diagnose(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        since: u64,
        answered: Option<Answered<'_>>,
        restored: bool,
    ) -> Cause {
        let trial = planned.key == keys::TRY_RELEASE;
        let found = diagnosis::inspect(
            runner,
            &self.site,
            self.agent,
            self.root,
            self.postgres_here,
            since,
            trial,
        )
        .await;
        let looked = found.is_some();
        let mut cause = found.unwrap_or_else(|| {
            step::say(observer, planned, "Diagnosis unavailable.".into());
            Cause::Unknown
        });
        match answered {
            Some(Answered::Status(path, status)) => cause.add_health_response(path, status),
            Some(Answered::Domain(problem)) if cause == Cause::Unknown => {
                cause = Cause::Domain(DomainProblem {
                    nothing_found: looked,
                    ..problem
                });
            }
            _ => {}
        }
        if restored && let Cause::App(findings) = &mut cause {
            for finding in findings {
                finding.message = finding.message.replace("The new release", "The previous release");
            }
        }
        for finding in cause.findings() {
            step::say(observer, planned, finding.message.clone());
        }
        cause
    }

    /// Asks the release beside the live one, as a step that is still running when this fails.
    async fn try_release(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        command: &RemoteCommand,
        tried: Tried<'_>,
    ) -> Result<(), Refused> {
        let started = step::start(observer, planned);
        let refused = |reason, cause| Refused { started, reason, cause };
        let (run, answer) = step::run_command_answer(runner, observer, planned, command).await;
        if let Err(reason) = run.result {
            let after = self.after_trial(runner, observer, planned, &tried, false).await;
            if tried.kept {
                // The check before the trial names missing extensions at its very end, for `missing`.
                step::say(observer, planned, format!("{after}."));
                return Err(refused(reason, Cause::Unknown));
            }
            return Err(refused(format!("{reason}. {after}"), Cause::Unknown));
        }
        let Ok(trial) = serde_json::from_str::<Trial>(&answer) else {
            let after = self.after_trial(runner, observer, planned, &tried, false).await;
            let reason = format!("The server gave no answer about the trial. {after}");
            return Err(refused(reason, Cause::Unknown));
        };
        if let Some(why) = trial.left_out() {
            step::skip(observer, planned, &why);
            return Ok(());
        }
        if let Trial::Asked { pages, .. } = &trial {
            for page in pages {
                step::say(observer, planned, format!("Beside the live site, {}", page.said()));
            }
        }
        let (Some(page), Trial::Asked { since, .. }) = (trial.failed(), &trial) else {
            step::finish(observer, planned, started, &Ok(()));
            return Ok(());
        };
        let answered = page
            .status
            .map(|status| Answered::Status(Some(page.path.as_str()), status));
        let cause = self
            .diagnose(runner, observer, planned, *since, answered, tried.kept)
            .await;
        // A kept release was good once, and a mark lets the next deploy delete it.
        let bad = !tried.kept && !matches!(cause, Cause::Server(_));
        let after = self.after_trial(runner, observer, planned, &tried, bad).await;
        Err(refused(
            format!("{}. {after}", with_findings(page.said(), &cause)),
            cause,
        ))
    }

    /// Marks a `bad` release, and says what the trial means for visitors.
    async fn after_trial(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        tried: &Tried<'_>,
        bad: bool,
    ) -> String {
        let command = self.after_trial_command(tried.folder, bad);
        let run = step::run_command(runner, observer, planned, &command).await;
        let mut after = if has_control(&run.control, "tried=live") {
            // `optimize` wrote into the folder that serves.
            "This is the live release, and its cached settings may have changed"
        } else if has_control(&run.control, "tried=other") {
            "Visitors did not see this"
        } else {
            "Nothing was switched"
        }
        .to_owned();
        if tried.migrated {
            after = format!("{after}. {NOT_REVERSED}");
        }
        after
    }

    fn command(&self, key: &str, script: String, display: String, timeout: Duration) -> RemoteCommand {
        RemoteCommand {
            key: format!("deploy.{key}"),
            script,
            display,
            stdin: None,
            timeout,
        }
    }

    fn health_step(&self, before: &[PlannedStep]) -> PlannedStep {
        PlannedStep {
            position: next(before),
            key: keys::HEALTH_CHECK,
            label: "Check the site is up",
            command: format!("GET {}", self.site.health_url()),
        }
    }

    /// A whole script that runs `body` as the app user.
    fn as_app(&self, body: String) -> String {
        format!("set -eu\nexec {} -c {}\n", self.app_prefix(), quote(&body))
    }

    /// What runs a command as the site's user.
    fn app_prefix(&self) -> String {
        as_user_prefix(self.root, &self.site.user)
    }

    /// One line that runs `body` in a child shell as the app user.
    fn app_line(&self, body: &str) -> String {
        format!("{} -c {}", self.app_prefix(), quote(body))
    }

    /// The lines every script starts with. `folder` may be empty for scripts that do not need it.
    fn header(&self, folder: &str) -> String {
        format!(
            "set -eu\n\
             umask 027\n\
             fail() {{ printf '%s\\n' \"$*\" >&2; exit 1; }}\n\
             base={base}\n\
             bin={bin}\n\
             folder={folder}\n\
             rel=\"releases/$folder\"\n\
             cd \"$base\" || fail \"The site directory $base does not exist.\"\n\
             views_present() {{ {views}; }}\n\
             {checks}\n",
            base = quote(&self.site.base_dir),
            bin = quote(&self.site.binary_name),
            folder = quote(folder),
            checks = RELEASE_CHECKS.replace(
                "{app}",
                if self.site.php.is_some() {
                    r#"[ -f "$dir/artisan" ] && [ -f "$dir/vendor/autoload.php" ] &&
    [ -d "$dir/public" ] && [ ! -L "$dir/public" ] && [ -f "$dir/public/index.php" ]"#
                } else {
                    r#"[ -x "$dir/$bin" ] && [ -d "$dir/public" ]"#
                }
            ),
            views = if self.site.runtime == Runtime::Rust {
                r#"[ -d "$dir/resources/views" ]"#
            } else {
                ":"
            },
        )
    }

    /// `built_here` is the build on this server that made the release.
    fn download(&self, release: &Release, built_here: Option<&str>) -> String {
        let folder = release_folder(&release.sha, release.build_id);
        let Some(url) = release.artifact_url.as_deref().or(built_here) else {
            return self.as_app(format!(
                r#"{}{BUILT_WITH}complete "$folder" || fail "Release $folder is no longer complete."
echo "Release $folder is already on the server."
built_with
"#,
                self.header(&folder)
            ));
        };
        let scheme = if url.starts_with("file:") { "=file" } else { "=https" };
        let rust = self.site.runtime == Runtime::Rust;
        let app_check = if self.site.php.is_some() {
            PHP_RELEASE
        } else {
            r#"[ -f "$tmp/$bin" ] || fail "The artifact has no file named $bin at its top level."
chmod 0755 "$tmp/$bin"
[ -d "$tmp/public" ] || fail "The artifact has no public/ directory."
"#
        };
        let views_check = if rust {
            "[ -d \"$tmp/resources/views\" ] || fail \"The artifact has no resources/views/ directory, which a Laravel for Rust app reads at runtime.\"\n"
        } else {
            ""
        };
        let source = match built_here {
            Some(_) => FROM_BUILD.to_owned(),
            None => format!(
                r#"echo "Downloading the artifact"
# The signed URL arrives on standard input as curl config. It stays in a file only the app user
# can read, inside the partial release, and goes once the download is done.
src="$tmp/.source"
(umask 077; cat > "$src")
get() {{ curl --disable --fail --silent --show-error --location --proto {scheme} --proto-redir {scheme} --retry 3 --connect-timeout 15 --config "$src" "$@"; }}
# One connection to GitHub's artifact storage can be slow from far away (about 180 KB/s from
# Singapore), so an artifact downloads in parallel byte ranges when the storage serves them.
size=$(get --range 0-0 --output /dev/null --dump-header - | tr -d '\r' | awk 'tolower($1) == "content-range:" {{ n = split($3, a, "/"); print a[n] }}' | tail -n 1)
case "$size" in ''|*[!0-9]*) size=0 ;; esac
parts=$(( size / {part} ))
[ "$parts" -le {parts} ] || parts={parts}
if [ "$size" -ge {parallel_from} ]; then
  echo "Downloading $size bytes in $parts parts"
  chunk=$(( (size + parts - 1) / parts ))
  i=0
  pids=""
  while [ "$i" -lt "$parts" ]; do
    from=$(( i * chunk ))
    to=$(( from + chunk - 1 ))
    [ "$to" -lt "$size" ] || to=$(( size - 1 ))
    get --range "$from-$to" --output "$tmp/.part$i" &
    pids="$pids $!"
    i=$(( i + 1 ))
  done
  for pid in $pids; do
    wait "$pid" || fail "A part of the artifact download failed."
  done
  : > "$tmp/.artifact"
  i=0
  while [ "$i" -lt "$parts" ]; do
    cat "$tmp/.part$i" >> "$tmp/.artifact"
    rm -f -- "$tmp/.part$i"
    i=$(( i + 1 ))
  done
  [ "$(wc -c < "$tmp/.artifact" | tr -d ' ')" -eq "$size" ] || fail "The artifact download came back with the wrong size."
else
  get --output "$tmp/.artifact"
fi
rm -f -- "$src"
"#,
                scheme = quote(scheme),
                part = DOWNLOAD_PART,
                parts = DOWNLOAD_PARTS,
                parallel_from = PARALLEL_DOWNLOAD_FROM,
            ),
        };
        let body = format!(
            r#"{header}{BUILT_WITH}{PRUNE_NOT_LIVE}mkdir -p releases shared/storage
# Partial downloads that a killed deploy left behind.
find releases -maxdepth 1 -name '.partial-*' -mmin +1440 -exec rm -rf {{}} + 2>/dev/null || true
# The migration of an earlier deploy can still run, and it needs its release.
(
  flock -n 9 && {rests} || exit 0
  prune_not_live ''
) 9< releases
if [ -f "$rel/.sokmo-release" ]; then
  if complete "$folder"; then
    echo "Release $folder is already on the server; using it as it is."
    built_with
    exit 0
  fi
  echo "Release $folder is on the server but incomplete; downloading it again."
fi
not_live() {{
  if [ -L current ] && [ "$(basename "$(readlink current)")" = "$folder" ]; then
    fail "current points at the incomplete release $folder. Point it at a complete release first."
  fi
}}
not_live
tmp="releases/.partial-$folder"
rm -rf -- "$tmp"
mkdir -- "$tmp"
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
{source}echo "Downloaded $(wc -c < "$tmp/.artifact" | tr -d ' ') bytes"
want={sha256}
if [ -n "$want" ]; then
  if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$tmp/.artifact" | cut -d ' ' -f 1)
  else
    got=$(shasum -a 256 "$tmp/.artifact" | cut -d ' ' -f 1)
  fi
  [ "$got" = "$want" ] || fail "The artifact does not match the SHA-256 digest its build recorded ($want), so it was changed or damaged on the way. Not deploying it."
  echo "The artifact matches the SHA-256 digest its build recorded"
fi
if unzip -tq "$tmp/.artifact" >/dev/null 2>&1; then
  mkdir -- "$tmp/.unzipped"
  unzip -q "$tmp/.artifact" -d "$tmp/.unzipped"
  set -- "$tmp"/.unzipped/*.tar.gz
  if [ "$#" -eq 1 ] && [ -f "$1" ]; then
    tar -xzf "$1" -C "$tmp"
  else
    cp -R "$tmp/.unzipped/." "$tmp/"
  fi
  rm -rf -- "$tmp/.unzipped"
else
  tar -xzf "$tmp/.artifact" -C "$tmp"
fi
rm -f -- "$tmp/.artifact"
{app_check}{views_check}rm -f -- "$tmp/.sokmo-release"
printf '%s\n' "$folder" > "$tmp/.sokmo-release"
rm -rf -- "$tmp/.sokmo-not-live" "$tmp/.sokmo-older-files"
: > "$tmp/.sokmo-not-live"
if [ -e "$rel" ] || [ -L "$rel" ]; then
  # Another command can use what is there, or can have repaired it during the download.
  {lock}{rests} || {STILL_RUNNING}
  if complete "$folder"; then
    echo "Release $folder is already on the server; using it as it is."
    built_with
    exit 0
  fi
  not_live
  rm -rf -- "$rel"
fi
mv -T -- "$tmp" "$rel"
trap - EXIT HUP INT TERM
echo "Release $folder is ready in $rel"
built_with
"#,
            header = self.header(&folder),
            rests = artisan_rests(&self.site),
            lock = lock_releases(5),
            sha256 = quote(release.artifact_sha256.as_deref().unwrap_or_default()),
        );
        match built_here {
            // The packed release goes when it is unpacked, and with the next build when this is cut off.
            Some(build) => format!(
                "set -eu\n{HELPER} build take {build} | {}\n{HELPER} build drop {build}\n",
                self.app_line(&body)
            ),
            None => self.as_app(body),
        }
    }

    fn link_shared(&self, folder: &str) -> String {
        let php = self.site.php.is_some();
        let (prepare, new_key) = if php {
            (
                format!(
                    "{PHP_LINKS_STAY_INSIDE}{}",
                    PHP_PREPARE
                        .replace("{user}", self.web_server.user())
                        .replace("{migrate_config}", crate::laravel_php::MIGRATE_CONFIG)
                ),
                "  key=base64:$(head -c 32 /dev/urandom | base64)\n",
            )
        } else {
            (
                String::new(),
                r#"  out=$(cd "$rel" && "./$bin" key:generate --show </dev/null)
  key=$(printf '%s\n' "$out" | tail -n 1)
"#,
            )
        };
        let body = format!(
            r#"{header}complete "$folder" || fail "Release $folder was not downloaded completely."
[ -f shared/.env ] || fail "shared/.env is missing. Save the site's environment before deploying."
key_given() {{
  lines=$(LC_ALL=C grep -aE '{APP_KEY_GIVEN}' shared/.env) || return
  printf '%s\n' "$lines" | LC_ALL=C grep -aqvE '{APP_KEY_EMPTY}'
}}
key_missing=0
key_given || key_missing=$?
[ "$key_missing" -le 1 ] || fail "Sokmo cannot read shared/.env as the site's user. Check who owns the file."
mkdir -p shared/storage
for item in .env storage; do
  if [ -L "$rel/$item" ] && [ "$(readlink "$rel/$item")" = "$base/shared/$item" ]; then
    continue
  fi
  rm -rf -- "$rel/$item"
  ln -s "$base/shared/$item" "$rel/$item"
done
echo "Linked shared/.env and shared/storage into $rel"
{prepare}{LOCK_ENV}if [ "$key_missing" -eq 1 ] && ! key_given; then
{new_key}  case "$key" in
    base64:?*) ;;
    *) fail "key:generate --show did not print a key." ;;
  esac
  (umask 077; {{ LC_ALL=C grep -avE '{APP_KEY_LINE}' shared/.env || [ $? -eq 1 ]; printf 'APP_KEY=%s\n' "$key"; }} > shared/.env.sokmo-new)
  mv -f shared/.env.sokmo-new shared/.env
  echo "Generated APP_KEY on the server and saved it in shared/.env. It is not shown here."
fi
"#,
            header = self.header(folder),
        );
        if php {
            let check = self.task(folder, ReleaseTask::Check);
            format!("set -eu\n{}\n{check}\n", self.app_line(&body))
        } else {
            self.as_app(body)
        }
    }

    fn task(&self, folder: &str, task: ReleaseTask) -> String {
        crate::agent::release_task(self.site.id, folder, task)
    }

    fn migrate_display(&self) -> String {
        match self.site.php {
            Some(version) => [ReleaseTask::Migrate, ReleaseTask::Optimize, ReleaseTask::Link]
                .map(|task| task.display(version))
                .join("; "),
            None => format!("./{} migrate --force", self.site.binary_name),
        }
    }

    /// How much longer a command may take when it also runs `task`, which only PHP sites have.
    fn time_of(&self, task: ReleaseTask) -> Duration {
        if self.site.php.is_some() {
            task.limit()
        } else {
            Duration::ZERO
        }
    }

    /// How much longer the migrate step may take for what PHP sites also do in it.
    fn after_migrate_time(&self) -> Duration {
        if self.site.php.is_some() {
            ReleaseTask::Optimize.limit() + ReleaseTask::Link.limit() + AGENT_WAITS
        } else {
            Duration::ZERO
        }
    }

    /// A migration can go on after its connection broke or its time was over. The program inherits the lock and
    /// keeps it until it ends, however that happens. `exec` lets the stop signal at the time limit reach it.
    fn migrate(&self, folder: &str) -> String {
        if self.site.php.is_some() {
            // Artisan ends with its error, and the last line is what people see first.
            return format!(
                "set -eu\n{}\n{}\n{}\n",
                self.task(folder, ReleaseTask::Migrate),
                self.task(folder, ReleaseTask::Optimize),
                self.task(folder, ReleaseTask::Link),
            );
        }
        self.as_app(format!(
            r#"{header}complete "$folder" || fail "Release $folder was not downloaded completely."
{lock}cd "$rel"
exec "./$bin" migrate --force </dev/null
"#,
            header = self.header(folder),
            lock = lock_releases(5),
        ))
    }

    /// Removes the good releases beyond the newest ones. Only for a release that passed its health check:
    /// one that is taken back must not have pushed out another.
    fn prune_command(&self, folder: &str, previous: Option<&str>) -> RemoteCommand {
        let body = format!(
            r#"{header}{lock}previous={previous}
for name in {never_worked}; do
  if [ "$name" != "$folder" ] && [ -f "releases/$name/.sokmo-release" ]; then
    : > "releases/$name/.sokmo-not-live"
  fi
done
n=0
for name in $(kept); do
  if [ -f "releases/$name/.sokmo-not-live" ]; then continue; fi
  n=$((n + 1))
  if [ "$n" -le {keep} ] || [ "$name" = "$folder" ] || [ "$name" = "$previous" ]; then
    continue
  fi
  # The marker goes first, so a prune cut short never leaves a release that looks complete.
  if rm -f -- "releases/$name/.sokmo-release" && rm -rf -- "releases/$name"; then
    echo "Removed old release $name"
  else
    echo "Could not remove old release $name" >&2
  fi
done
"#,
            header = self.header(folder),
            lock = lock_releases(SWITCH_WAITS),
            previous = quote(previous.unwrap_or_default()),
            never_worked = self
                .never_worked
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(" "),
            keep = self.keep_releases,
        );
        let display = "remove old releases".to_owned();
        self.command("prune", self.as_app(body), display, self.command_timeout)
    }

    fn switch_command(&self, folder: &str) -> RemoteCommand {
        let body = format!(
            r#"{header}{PRUNE_NOT_LIVE}{lock}linked "$folder" || fail "Release $folder was not downloaded completely, so current stays where it is."
{links}previous=''
if [ -L current ]; then
  previous=$(basename "$(readlink current)")
  if ! linked "$previous"; then
    echo "current pointed at $previous, which is not a complete release, so there is nothing to roll back to."
    previous=''
  fi
elif [ -e current ]; then
  fail "current is not a symlink. Move it away by hand."
fi
echo "sokmo:previous=$previous"
{OLDER_FILES}touch "$rel/.sokmo-release"
rm -f -- "$rel/.sokmo-not-live"
ln -sfn "$rel" current.sokmo-new
mv -T -- current.sokmo-new current
rm -f -- {GOING_BACK}
echo "sokmo:switched"
echo "sokmo:switched_at=$(date +%s)"
echo "current now points at $rel"
prune_not_live "$previous"
"#,
            header = self.header(folder),
            lock = lock_releases(SWITCH_WAITS),
            links = self.links_stay_inside(),
        );
        self.command(
            keys::SWITCH,
            self.as_app(body),
            format!("ln -sfn releases/{folder} current.sokmo-new && mv -T current.sokmo-new current"),
            self.command_timeout,
        )
    }

    /// What somebody wrote travels on standard input, so no process list has it.
    fn own_command(&self, key: &str, folder: &str, own: &str) -> Result<RemoteCommand, PlanError> {
        if self.site.php.is_none() || !self.agent || !crate::build::is_command(own) {
            return Err(ValidationError::Job.into());
        }
        let mut command = self.command(
            key,
            format!("{HELPER} site command {} {folder}", self.site.id),
            "your own command".into(),
            OWN_COMMAND_TIMEOUT,
        );
        command.stdin = Some(own.as_bytes().to_vec());
        Ok(command)
    }

    fn try_command(&self, folder: &str) -> Result<RemoteCommand, PlanError> {
        Ok(self.command(
            keys::TRY_RELEASE,
            trial::command(self.site.id, folder, &self.site.health_path)?,
            format!("GET {} from releases/{folder} on this server", self.site.health_path),
            trial::LONGEST,
        ))
    }

    /// Whether the release of a failed trial is the one that serves. Any other gets the mark when it is `bad`.
    fn after_trial_command(&self, folder: &str, bad: bool) -> RemoteCommand {
        let mark = if bad {
            "if [ -d \"$rel\" ]; then : > \"$rel/.sokmo-not-live\"; fi\n"
        } else {
            ""
        };
        let body = format!(
            r#"{header}if [ -L current ] && [ "$(basename "$(readlink current)")" = "$folder" ]; then
  echo "sokmo:tried=live"
  exit 0
fi
echo "sokmo:tried=other"
{mark}"#,
            header = self.header(folder),
        );
        let display = format!("look whether releases/{folder} is live");
        self.command("after_trial", self.as_app(body), display, self.command_timeout)
    }

    /// `storage:link` makes the links the app's configuration names, so they are checked again.
    fn links_stay_inside(&self) -> &'static str {
        if self.site.php.is_some() {
            PHP_LINKS_STAY_INSIDE
        } else {
            ""
        }
    }

    /// Going back to a kept release. For PHP it is prepared again first: the server can have another
    /// PHP by now, and its cached configuration holds an old environment.
    fn rollback_switch_command(&self, folder: &str) -> RemoteCommand {
        let command = self.switch_command(folder);
        if self.site.php.is_none() {
            return command;
        }
        let mut command = self.prepared_again(folder, command);
        let mark = self.app_line(&format!("{}: > {GOING_BACK}\n", self.header(folder)));
        command.script = format!("set -eu\n{mark}\n{}", command.script);
        command
    }

    /// The same for a release that is tried first, so that the trial sees the caches it will have.
    fn rollback_try_command(&self, folder: &str) -> Result<RemoteCommand, PlanError> {
        let mut command = self.prepared_again(folder, self.try_command(folder)?);
        if let Some(version) = self.site.php {
            command.display = format!("{}; {}", ReleaseTask::Optimize.display(version), command.display);
        }
        Ok(command)
    }

    /// Checks and caches a kept PHP release before `command`.
    fn prepared_again(&self, folder: &str, mut command: RemoteCommand) -> RemoteCommand {
        let kept = format!(
            "{}linked \"$folder\" || fail \"Release $folder is not complete, so current stays where it is.\"\n{}",
            self.header(folder),
            self.links_stay_inside(),
        );
        // The app's own output must not pass for what `command` prints on standard output.
        command.script = format!(
            "set -eu\n{}\n{} >&2\n{} >&2\n{}",
            self.app_line(&kept),
            self.task(folder, ReleaseTask::Check),
            self.task(folder, ReleaseTask::Optimize),
            command.script,
        );
        command.timeout += self.time_of(ReleaseTask::Check) + self.time_of(ReleaseTask::Optimize);
        command
    }

    fn unit(&self, action: &str) -> String {
        format!("{HELPER} unit {} {action}", self.site.id)
    }

    /// PHP workers get the new release. The web server reads it from the next request on, so a
    /// deploy only makes sure that it runs. A reload is the way back: the PHP that runs serves the older
    /// release too, so the check of uploaded files must not stop it.
    fn php_restart_lines(&self, reload: bool) -> String {
        let (web, done) = if reload {
            let reload = format!(
                "code=0\nsaid=$({} 2>&1) || code=$?\n[ -z \"$said\" ] || printf '%s\\n' \"$said\" >&2\n\
                 case \"$code $said\" in\n'0 '*) ;;\n*{}*) echo 'PHP was not reloaded and goes on.' >&2 ;;\n\
                 *) exit \"$code\" ;;\nesac",
                self.unit("reload web"),
                quote(crate::uploads::UNUSABLE),
            );
            (reload, "reloaded")
        } else {
            (self.unit("start web"), "started if it was not running")
        };
        format!(
            "{}\n{web}\necho {}\n",
            self.unit("restart workers"),
            quote(&format!(
                "Restarted {}; {} {done}",
                self.site.worker_units().join(", "),
                self.site.web_unit(),
            )),
        )
    }

    fn restart_units(&self) -> String {
        if self.agent {
            return self.unit("restart all");
        }
        let sudo = if self.root { "" } else { "sudo -n " };
        let units = self
            .site
            .app_units()
            .iter()
            .map(|unit| quote(unit))
            .collect::<Vec<_>>()
            .join(" ");
        format!("{sudo}systemctl restart {units}")
    }

    /// For Go, `queue:restart`, then `systemctl restart` for both units.
    ///
    /// `queue:restart` stores a new signal that every worker compares with the one it started
    /// with. Sent first, it reaches only the old worker, which systemd replaces anyway; sent
    /// after, it would make the worker that just started on the new release quit again. It only
    /// matters for workers Sokmo does not run, so a failure (such as a cache that keeps nothing)
    /// is a warning, not a reason to roll back.
    fn restart_lines(&self) -> String {
        let units = self.site.app_units();
        let mut lines = String::new();
        if self.site.runtime == Runtime::Go {
            let body = format!(
                "{}cd \"$base/current\"\n\"./$bin\" queue:restart </dev/null || echo {} >&2\n",
                self.header(""),
                quote("queue:restart failed; the workers are restarted by systemd anyway."),
            );
            lines.push_str(&self.app_line(&body));
            lines.push('\n');
        }
        lines.push_str(&format!(
            "{}\necho {}\n",
            self.restart_units(),
            quote(&format!("Restarted {}", units.join(", "))),
        ));
        lines
    }

    fn restart_command(&self, reload: bool) -> RemoteCommand {
        let timeout = self.command_timeout.max(crate::site::UNIT_RESTART_TIMEOUT);
        if self.site.php.is_some() {
            let web = if reload { "reload web" } else { "start web" };
            let display = format!("{}; {}", self.unit("restart workers"), self.unit(web));
            let script = format!("set -eu\n{}", self.php_restart_lines(reload));
            return self.command(keys::RESTART, script, display, timeout);
        }
        let mut display = String::new();
        if self.site.runtime == Runtime::Go {
            display.push_str(&format!("./{} queue:restart; ", self.site.binary_name));
        }
        display.push_str(&self.restart_units());
        let script = format!("set -eu\n{}", self.restart_lines());
        self.command(keys::RESTART, script, display, timeout)
    }

    /// `schedule:interrupt` only writes a signal to the cache for a `schedule:run` that repeats
    /// sub-minute tasks. A failure (such as a cache that keeps nothing) says nothing about the
    /// release, so it is a warning: the scheduler picks the new release up at the next minute.
    fn interrupt_body(&self) -> String {
        format!(
            "{}cd \"$base/current\"\n\"./$bin\" schedule:interrupt </dev/null || echo {} >&2\n",
            self.header(""),
            quote(INTERRUPT_FAILED),
        )
    }

    fn php_interrupt_line(&self) -> String {
        format!(
            "{} >&2 || echo {} >&2\n",
            self.task(crate::agent::CURRENT, ReleaseTask::Interrupt),
            quote(INTERRUPT_FAILED),
        )
    }

    fn interrupt_command(&self) -> RemoteCommand {
        let (script, display) = match self.site.php {
            Some(version) => (
                format!("set -eu\n{}", self.php_interrupt_line()),
                ReleaseTask::Interrupt.display(version),
            ),
            None => (
                self.as_app(self.interrupt_body()),
                format!("./{} schedule:interrupt", self.site.binary_name),
            ),
        };
        self.command(
            keys::SCHEDULE_INTERRUPT,
            script,
            display,
            self.command_timeout + self.time_of(ReleaseTask::Interrupt),
        )
    }

    fn rollback(&self, previous: &str, failed: &str) -> String {
        let switch_back = format!(
            r#"{header}{lock}linked "$folder" || fail "The previous release $folder is gone, so there is nothing to go back to."
ln -sfn "$rel" current.sokmo-new
echo "sokmo:restoring"
mv -T -- current.sokmo-new current
echo "sokmo:switched"
echo "sokmo:switched_at=$(date +%s)"
if [ -f "$rel/.sokmo-release" ]; then touch "$rel/.sokmo-release"; fi
if [ -d releases/{failed} ]; then : > releases/{failed}/.sokmo-not-live || true; fi
echo "current points back at $rel"
"#,
            header = self.header(previous),
            lock = lock_releases(SWITCH_WAITS),
            failed = quote(failed),
        );
        let switch_back = self.app_line(&switch_back);
        if self.site.php.is_some() {
            // It served until this deploy, so a failure here must not stop the way back.
            return format!(
                "set -eu\n{switch_back}\n{} >&2 || echo 'artisan optimize failed in the previous release.' >&2\n{}{}",
                self.task(previous, ReleaseTask::Optimize),
                self.php_restart_lines(true),
                self.php_interrupt_line(),
            );
        }
        format!(
            "set -eu\n{switch_back}\n{restart}{interrupt}\n",
            restart = self.restart_lines(),
            interrupt = self.app_line(&self.interrupt_body()),
        )
    }
}

#[cfg(test)]
mod tests;
