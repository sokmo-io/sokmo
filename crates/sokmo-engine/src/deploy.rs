//! Deploying a release, and rolling back to a kept one.
//!
//! The steps follow `docs/deployment.md` in Laravel for Rust 0.4.0 and Laravel for Go 0.4.0:
//!
//! 1. `download`: fetch the artifact into `releases/.partial-<sha>/`, check it, and rename it to
//!    `releases/<sha>/` only when it is complete (a `.sokmo-release` marker is written last). The
//!    signed URL reaches curl on standard input, never on a command line. A failed download
//!    deletes its partial directory.
//! 2. `link_shared`: link `shared/.env` and `shared/storage/` into the release. When `.env` has no
//!    `APP_KEY`, generate one on the server with the app's own `key:generate --show`.
//! 3. `migrate`: `./<bin> migrate --force`, from the new release.
//! 4. `switch`: point `current` at the release with `ln -sfn` plus `mv -T` (one atomic rename),
//!    then delete releases beyond the newest 5 (never the new or the previous one).
//! 5. `restart`: for Go, `./<bin> queue:restart` first, once (a warning if it fails), then
//!    `systemctl restart <slug>-web.service <slug>-worker@1.service ...`, every worker instance.
//! 6. `schedule_interrupt`: `./<bin> schedule:interrupt` (a warning if it fails).
//! 7. `health_check`: `GET https://<domain><health_path>` until it answers `200` 3 times in a row
//!    (2 s apart), for up to 30 s.
//! 8. `rollback`: only when step 5, 6 or 7 failed, or the switch was cut off after it read
//!    `current`: diagnose, then restore and check the previous release unless the server failed.
//!
//! `current` only ever points at a release whose marker exists, so it never points at a
//! half-copied release.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Cause, Finding, diagnosis};

use tokio::time::Instant;

use crate::error::{PlanError, ValidationError};
use crate::health::HealthChecker;
use crate::runner::{RemoteCommand, Runner};
use crate::shell::quote;
use crate::step::{self, Observer, PlannedStep, run_command_step};
use crate::target::{
    Release, Runtime, ServerTarget, SiteTarget, redact_url, validate_artifact_url, validate_sha, validate_sha256,
};

/// How many byte ranges a large artifact downloads in at once.
const DOWNLOAD_PARTS: u32 = 8;

/// Artifacts at least this big (8 MiB) download in parallel ranges; smaller ones in one request.
const PARALLEL_DOWNLOAD_FROM: u64 = 8 * 1024 * 1024;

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
    /// Point `current` at the release.
    pub const SWITCH: &str = "switch";
    /// Restart the web and worker units.
    pub const RESTART: &str = "restart";
    /// Run `schedule:interrupt`.
    pub const SCHEDULE_INTERRUPT: &str = "schedule_interrupt";
    /// Poll the health path.
    pub const HEALTH_CHECK: &str = "health_check";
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
            DeployOutcome::Failed { .. } | DeployOutcome::ServerProblem { .. } => "failed",
            DeployOutcome::RolledBack { .. } => "rolled_back",
        }
    }
}

/// The 8 steps that deploy one release of one site.
#[derive(Debug, Clone)]
pub struct DeployPlan {
    scripts: Scripts,
    release: Release,
    steps: Vec<PlannedStep>,
    commands: Vec<RemoteCommand>,
    options: DeployOptions,
}

impl DeployPlan {
    /// Builds the plan. Every input is validated here; PHP sites are refused.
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
        validate_artifact_url(&release.artifact_url, allow_file_url)?;
        if let Some(digest) = &release.artifact_sha256 {
            validate_sha256(digest)?;
        }
        let scripts = Scripts::new(server, site, &options)?;

        let sha = &release.sha;
        let bin = &scripts.site.binary_name;
        let mut download = scripts.command(
            keys::DOWNLOAD,
            scripts.download(&release),
            format!("download {} into releases/{sha}", redact_url(&release.artifact_url)),
            options.download_timeout,
        );
        // The URL may be signed: it goes to curl on standard input, as a config file line, so it
        // never shows in a process list on the server or in the ssh arguments on the panel.
        download.stdin = Some(curl_url_config(&release.artifact_url).into_bytes());
        let commands = vec![
            download,
            scripts.command(
                keys::LINK_SHARED,
                scripts.link_shared(sha),
                format!("ln -s shared/.env shared/storage into releases/{sha}"),
                options.command_timeout,
            ),
            scripts.command(
                keys::MIGRATE,
                scripts.migrate(sha),
                format!("./{bin} migrate --force"),
                options.migrate_timeout,
            ),
            scripts.switch_command(sha),
            scripts.restart_command(),
            scripts.interrupt_command(),
        ];
        let mut steps: Vec<PlannedStep> = [
            (keys::DOWNLOAD, "Download the release"),
            (keys::LINK_SHARED, "Link .env and storage"),
            (keys::MIGRATE, "Run migrations"),
            (keys::SWITCH, "Switch to the new release"),
            (keys::RESTART, "Restart the app and workers"),
            (keys::SCHEDULE_INTERRUPT, "Interrupt the scheduler"),
        ]
        .into_iter()
        .zip(&commands)
        .zip(1u8..)
        .map(|(((key, label), command), position)| PlannedStep {
            position,
            key,
            label,
            command: command.display.clone(),
        })
        .collect();
        steps.push(scripts.health_step(7));
        steps.push(PlannedStep {
            position: 8,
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

    /// The 8 steps, for storing as `pending` rows before the deploy starts.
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
        validate_sha(previous)?;
        Ok(self.scripts.command(
            keys::ROLLBACK,
            self.scripts.rollback(previous),
            format!("ln -sfn releases/{previous} current, then restart"),
            self.options.command_timeout.max(crate::site::UNIT_RESTART_TIMEOUT),
        ))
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

/// Runs a deploy, reporting each step to `observer`.
///
/// Steps 1 to 3 do not touch `current`, so a failure there leaves the live release serving. A
/// failure after the switch triggers diagnosis before any rollback.
pub async fn run_deploy<R, H, O>(plan: &DeployPlan, runner: &R, health: &H, observer: &mut O) -> DeployOutcome
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let steps = &plan.steps;
    let commands = &plan.commands;

    // Steps 1-3: before the switch, a failure leaves `current` alone.
    for index in 0..3 {
        if let Err(reason) = run_command_step(runner, observer, &steps[index], &commands[index])
            .await
            .result
        {
            skip_from(observer, steps, index + 1, "An earlier step failed.");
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
    for index in 3..7 {
        let planned = &steps[index];
        let started = step::start(observer, planned);
        let mut last_status = None;
        let result = if planned.key == keys::HEALTH_CHECK {
            let check = health_check(plan.site(), &plan.options, health, observer, planned).await;
            last_status = check.last_status;
            check.result
        } else {
            let run = step::run_command(runner, observer, planned, &commands[index]).await;
            if planned.key == keys::SWITCH {
                since = switched_at(&run.control).unwrap_or(since);
                previous = previous_release(&run.control, &plan.release.sha);
                if run.result.is_err() && !has_control(&run.control, "switched") {
                    // A disconnect after reading current can hide a successful rename.
                    new_or_unknown = if run.control.iter().any(|line| line.starts_with("previous=")) {
                        LiveRelease::Unknown
                    } else {
                        LiveRelease::Unchanged
                    };
                }
            }
            run.result
        };
        let Err(reason) = &result else {
            step::finish(observer, planned, started, &result);
            continue;
        };
        let cause = if new_or_unknown == LiveRelease::Unchanged {
            Cause::Unknown
        } else {
            plan.scripts
                .diagnose(runner, observer, planned, since, last_status, false)
                .await
        };
        step::finish(observer, planned, started, &result);
        failure = Some((planned.key, reason.clone(), cause));
        skip_from(observer, &steps[..7], index + 1, "An earlier step failed.");
        break;
    }

    let rollback_step = &steps[7];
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
        let why = if new_or_unknown == LiveRelease::Unchanged {
            "An earlier step failed."
        } else {
            "There is no previous release to go back to."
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
            (run.result, has_control(&run.control, "switched"))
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

/// The 4 steps that put a kept release back live (US-4). Migrations are not reversed.
#[derive(Debug, Clone)]
pub struct RollbackPlan {
    scripts: Scripts,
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
        /// Diagnosis after the switch.
        cause: Cause,
        /// The result of checking the chosen release, if switched.
        restored_healthy: Option<bool>,
    },
}

impl RollbackPlan {
    /// Builds the plan to put `sha`, a release kept on the server, back live.
    pub fn new(server: &ServerTarget, site: SiteTarget, sha: &str, options: DeployOptions) -> Result<Self, PlanError> {
        server.validate()?;
        validate_sha(sha)?;
        let scripts = Scripts::new(server, site, &options)?;
        let commands = vec![
            scripts.switch_command(sha),
            scripts.restart_command(),
            scripts.interrupt_command(),
        ];
        let mut steps: Vec<PlannedStep> = [
            (keys::SWITCH, "Switch to the chosen release"),
            (keys::RESTART, "Restart the app and workers"),
            (keys::SCHEDULE_INTERRUPT, "Interrupt the scheduler"),
        ]
        .into_iter()
        .zip(&commands)
        .zip(1u8..)
        .map(|(((key, label), command), position)| PlannedStep {
            position,
            key,
            label,
            command: command.display.clone(),
        })
        .collect();
        steps.push(scripts.health_step(4));
        Ok(Self {
            scripts,
            sha: sha.to_owned(),
            steps,
            commands,
            options,
        })
    }

    /// The 4 steps.
    pub fn steps(&self) -> &[PlannedStep] {
        &self.steps
    }
}

/// Puts a kept release back live: switch, restart, `schedule:interrupt`, health check.
///
/// When the health check fails, `current` stays on the chosen release: the owner asked for it.
pub async fn run_rollback<R, H, O>(plan: &RollbackPlan, runner: &R, health: &H, observer: &mut O) -> RollbackOutcome
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let steps = &plan.steps;
    let mut previous = None;
    let mut switched = false;
    let mut since = switch_time();
    let mut failure = None;
    for (index, (planned, command)) in steps.iter().zip(&plan.commands).enumerate() {
        let run = run_command_step(runner, observer, planned, command).await;
        if planned.key == keys::SWITCH {
            since = switched_at(&run.control).unwrap_or(since);
            switched = has_control(&run.control, "switched") || run.result.is_ok();
            previous = previous_release(&run.control, &plan.sha);
        }
        if let Err(reason) = run.result {
            if !switched {
                skip_from(observer, steps, index + 1, "An earlier step failed.");
                return RollbackOutcome::Failed {
                    step: planned.key,
                    reason,
                    switched,
                    cause: Cause::Unknown,
                    restored_healthy: None,
                };
            }
            skip_from(observer, &steps[..3], index + 1, "An earlier step failed.");
            failure = Some((planned.key, reason));
            break;
        }
    }

    let planned = &steps[3];
    let started = step::start(observer, planned);
    if let Err((reason, cause)) = plan
        .scripts
        .check_restored(runner, health, observer, planned, &plan.options, since)
        .await
    {
        step::finish(observer, planned, started, &Err(reason.clone()));
        let (step, reason) = match failure {
            Some((key, earlier)) => (key, format!("{reason}. {earlier}")),
            None => (planned.key, reason),
        };
        return RollbackOutcome::Failed {
            step,
            reason: with_findings(reason, &cause),
            switched,
            cause,
            restored_healthy: Some(false),
        };
    }
    step::finish(observer, planned, started, &Ok(()));
    if let Some((step, reason)) = failure {
        return RollbackOutcome::Failed {
            step,
            reason,
            switched,
            cause: Cause::Unknown,
            restored_healthy: Some(true),
        };
    }
    RollbackOutcome::Succeeded {
        sha: plan.sha.clone(),
        previous,
    }
}

fn skip_from<O: Observer + ?Sized>(observer: &mut O, steps: &[PlannedStep], from: usize, why: &str) {
    for planned in steps.iter().skip(from) {
        step::skip(observer, planned, why);
    }
}

/// Reads `previous=<sha>` from the switch step. Anything that is not a valid sha, or is the
/// release just deployed, means there is nothing to go back to.
fn previous_release(control: &[String], new_sha: &str) -> Option<String> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("previous="))
        .filter(|sha| validate_sha(sha).is_ok() && *sha != new_sha)
        .map(str::to_owned)
}

struct HealthReport {
    result: Result<(), String>,
    last_status: Option<u16>,
}

/// Polls the health URL until it answers `200` or the time runs out.
async fn health_check<H, O>(
    site: &SiteTarget,
    options: &DeployOptions,
    health: &H,
    observer: &mut O,
    planned: &PlannedStep,
) -> HealthReport
where
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let mut last_status = None;
    let url = site.health_url();
    let deadline = Instant::now() + options.health_timeout;
    let needed = options.health_passes.max(1);
    let mut attempt = 0u32;
    let mut in_a_row = 0u32;
    let mut ever_up = false;
    let result = loop {
        attempt += 1;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let last = match tokio::time::timeout(remaining.max(Duration::from_millis(1)), health.check(&url)).await {
            Ok(Ok(response)) if response.is_up() => {
                last_status = Some(response.status);
                in_a_row += 1;
                ever_up = true;
                step::say(
                    observer,
                    planned,
                    format!(
                        "Attempt {attempt}: GET {url} answered 200 in {} ms ({in_a_row} of {needed} in a row)",
                        response.elapsed.as_millis()
                    ),
                );
                if in_a_row >= needed {
                    break Ok(());
                }
                "answered 200".to_owned()
            }
            other => {
                in_a_row = 0;
                let last = match other {
                    Ok(Ok(response)) => {
                        last_status = Some(response.status);
                        format!("answered {}", response.status)
                    }
                    Ok(Err(error)) => error.to_string(),
                    Err(_) => "did not answer in time".to_owned(),
                };
                step::say(observer, planned, format!("Attempt {attempt}: GET {url} {last}"));
                last
            }
        };
        if Instant::now() + options.health_interval >= deadline {
            let seconds = options.health_timeout.as_secs();
            break Err(if ever_up {
                format!(
                    "{url} answered 200 but did not stay up: it must answer 200 {needed} times in a row within \
                     {seconds} seconds (last: {last})"
                )
            } else {
                format!("{url} did not answer 200 within {seconds} seconds (last: {last})")
            });
        }
        tokio::time::sleep(options.health_interval).await;
    };
    HealthReport { result, last_status }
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
    root: bool,
    agent: bool,
    keep_releases: usize,
    command_timeout: Duration,
}

impl Scripts {
    fn new(server: &ServerTarget, site: SiteTarget, options: &DeployOptions) -> Result<Self, PlanError> {
        site.validate()?;
        if site.runtime == Runtime::Php {
            return Err(PlanError::UnsupportedRuntime(Runtime::Php));
        }
        if options.keep_releases < 2 {
            return Err(ValidationError::KeepReleases.into());
        }
        Ok(Self {
            site,
            root: !server.needs_sudo(),
            agent: server.user == crate::agent::USER,
            keep_releases: options.keep_releases,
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
        let check = health_check(&self.site, options, health, observer, planned).await;
        if let Err(error) = check.result {
            let cause = self
                .diagnose(runner, observer, planned, since, check.last_status, true)
                .await;
            return Err((format!("{RESTORED_FAILED}. {error}"), cause));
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
        last_status: Option<u16>,
        restored: bool,
    ) -> Cause {
        let mut cause = diagnosis::inspect(runner, &self.site, self.agent, self.root, since)
            .await
            .unwrap_or_else(|| {
                step::say(observer, planned, "Diagnosis unavailable.".into());
                Cause::Unknown
            });
        if let Some(status) = last_status {
            cause.add_health_response(&self.site.health_path, status);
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

    fn command(&self, key: &str, script: String, display: String, timeout: Duration) -> RemoteCommand {
        RemoteCommand {
            key: format!("deploy.{key}"),
            script,
            display,
            stdin: None,
            timeout,
        }
    }

    fn health_step(&self, position: u8) -> PlannedStep {
        PlannedStep {
            position,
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

    /// The lines every script starts with. `sha` may be empty for scripts that do not need it.
    fn header(&self, sha: &str) -> String {
        format!(
            "set -eu\n\
             umask 027\n\
             fail() {{ printf '%s\\n' \"$*\" >&2; exit 1; }}\n\
             base={base}\n\
             bin={bin}\n\
             sha={sha}\n\
             rel=\"releases/$sha\"\n\
             cd \"$base\" || fail \"The site directory $base does not exist.\"\n",
            base = quote(&self.site.base_dir),
            bin = quote(&self.site.binary_name),
            sha = quote(sha),
        )
    }

    fn download(&self, release: &Release) -> String {
        let scheme = if release.artifact_url.starts_with("file:") {
            "=file"
        } else {
            "=https"
        };
        let rust = self.site.runtime == Runtime::Rust;
        let views_check = if rust {
            "[ -d \"$tmp/resources/views\" ] || fail \"The artifact has no resources/views/ directory, which a Laravel for Rust app reads at runtime.\"\n"
        } else {
            ""
        };
        let views_kept = if rust {
            " && [ -d \"$rel/resources/views\" ]"
        } else {
            ""
        };
        self.as_app(format!(
            r#"{header}mkdir -p releases shared/storage
# Partial downloads that a killed deploy left behind.
find releases -maxdepth 1 -name '.partial-*' -mmin +1440 -exec rm -rf {{}} + 2>/dev/null || true
if [ -f "$rel/.sokmo-release" ]; then
  if [ -x "$rel/$bin" ] && [ -d "$rel/public" ]{views_kept}; then
    echo "Release $sha is already on the server; using it as it is."
    exit 0
  fi
  echo "Release $sha is on the server but incomplete; downloading it again."
fi
if [ -L current ] && [ "$(basename "$(readlink current)")" = "$sha" ]; then
  fail "current points at the incomplete release $sha. Point it at a complete release first."
fi
tmp="releases/.partial-$sha"
rm -rf -- "$tmp"
mkdir -- "$tmp"
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
echo "Downloading the artifact"
# The signed URL arrives on standard input as curl config. It stays in a file only the app user
# can read, inside the partial release, and goes once the download is done.
src="$tmp/.source"
(umask 077; cat > "$src")
get() {{ curl --disable --fail --silent --show-error --location --proto {scheme} --proto-redir {scheme} --retry 3 --connect-timeout 15 --config "$src" "$@"; }}
# One connection to GitHub's artifact storage can be slow from far away (about 180 KB/s from
# Singapore), so a large artifact downloads in parallel byte ranges when the storage serves them.
size=$(get --range 0-0 --output /dev/null --dump-header - | tr -d '\r' | awk 'tolower($1) == "content-range:" {{ n = split($3, a, "/"); print a[n] }}' | tail -n 1)
case "$size" in ''|*[!0-9]*) size=0 ;; esac
parts={parts}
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
echo "Downloaded $(wc -c < "$tmp/.artifact" | tr -d ' ') bytes"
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
[ -f "$tmp/$bin" ] || fail "The artifact has no file named $bin at its top level."
chmod 0755 "$tmp/$bin"
[ -d "$tmp/public" ] || fail "The artifact has no public/ directory."
{views_check}printf '%s\n' "$sha" > "$tmp/.sokmo-release"
rm -rf -- "$rel"
mv -T -- "$tmp" "$rel"
trap - EXIT HUP INT TERM
echo "Release $sha is ready in $rel"
"#,
            header = self.header(&release.sha),
            scheme = quote(scheme),
            parts = DOWNLOAD_PARTS,
            sha256 = quote(release.artifact_sha256.as_deref().unwrap_or_default()),
            parallel_from = PARALLEL_DOWNLOAD_FROM,
        ))
    }

    fn link_shared(&self, sha: &str) -> String {
        self.as_app(format!(
            r#"{header}[ -f "$rel/.sokmo-release" ] || fail "Release $sha was not downloaded completely."
[ -f shared/.env ] || fail "shared/.env is missing. Save the site's environment before deploying."
mkdir -p shared/storage
rm -rf -- "$rel/storage" "$rel/.env"
ln -s "$base/shared/.env" "$rel/.env"
ln -s "$base/shared/storage" "$rel/storage"
echo "Linked shared/.env and shared/storage into $rel"
if ! grep -Eq '^APP_KEY=.*[[:alnum:]]' shared/.env; then
  out=$(cd "$rel" && "./$bin" key:generate --show </dev/null)
  key=$(printf '%s\n' "$out" | tail -n 1)
  case "$key" in
    base64:?*) ;;
    *) fail "key:generate --show did not print a key." ;;
  esac
  (umask 077; {{ grep -v '^APP_KEY=' shared/.env || true; printf 'APP_KEY=%s\n' "$key"; }} > shared/.env.sokmo-new)
  mv -f shared/.env.sokmo-new shared/.env
  echo "Generated APP_KEY on the server and saved it in shared/.env. It is not shown here."
fi
"#,
            header = self.header(sha),
        ))
    }

    fn migrate(&self, sha: &str) -> String {
        self.as_app(format!(
            r#"{header}[ -f "$rel/.sokmo-release" ] || fail "Release $sha was not downloaded completely."
cd "$rel"
"./$bin" migrate --force </dev/null
"#,
            header = self.header(sha),
        ))
    }

    fn switch_command(&self, sha: &str) -> RemoteCommand {
        let body = format!(
            r#"{header}keep={keep}
[ -f "$rel/.sokmo-release" ] || fail "Release $sha was not downloaded completely, so current stays where it is."
[ -x "$rel/$bin" ] || fail "Release $sha has no binary named $bin."
[ -L "$rel/.env" ] || fail "Release $sha is not linked to shared/.env."
previous=''
if [ -L current ]; then
  previous=$(basename "$(readlink current)")
  if [ "$previous" != "$sha" ] && {{ [ ! -f "releases/$previous/.sokmo-release" ] || [ ! -x "releases/$previous/$bin" ]; }}; then
    echo "current pointed at $previous, which is not a complete release, so there is nothing to roll back to."
    previous=''
  fi
elif [ -e current ]; then
  fail "current is not a symlink. Move it away by hand."
fi
echo "sokmo:previous=$previous"
touch "$rel/.sokmo-release"
ln -sfn "$rel" current.sokmo-new
mv -T -- current.sokmo-new current
echo "sokmo:switched"
echo "sokmo:switched_at=$(date +%s)"
echo "current now points at $rel"
n=0
for marker in $(ls -1t releases/*/.sokmo-release 2>/dev/null || true); do
  name=${{marker#releases/}}
  name=${{name%/.sokmo-release}}
  case "$name" in
    ''|*[!0-9a-f]*) continue ;;
  esac
  n=$((n + 1))
  if [ "$n" -le "$keep" ] || [ "$name" = "$sha" ] || [ "$name" = "$previous" ]; then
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
            header = self.header(sha),
            keep = self.keep_releases,
        );
        self.command(
            keys::SWITCH,
            self.as_app(body),
            format!("ln -sfn releases/{sha} current.sokmo-new && mv -T current.sokmo-new current"),
            self.command_timeout,
        )
    }

    fn restart_units(&self) -> String {
        if self.agent {
            return format!("{} unit {} restart all", crate::agent::HELPER, self.site.id);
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

    fn restart_command(&self) -> RemoteCommand {
        let mut display = String::new();
        if self.site.runtime == Runtime::Go {
            display.push_str(&format!("./{} queue:restart; ", self.site.binary_name));
        }
        display.push_str(&self.restart_units());
        let script = format!("set -eu\n{}", self.restart_lines());
        let timeout = self.command_timeout.max(crate::site::UNIT_RESTART_TIMEOUT);
        self.command(keys::RESTART, script, display, timeout)
    }

    /// `schedule:interrupt` only writes a signal to the cache for a `schedule:run` that repeats
    /// sub-minute tasks. A failure (such as a cache that keeps nothing) says nothing about the
    /// release, so it is a warning: the scheduler picks the new release up at the next minute.
    fn interrupt_body(&self) -> String {
        format!(
            "{}cd \"$base/current\"\n\"./$bin\" schedule:interrupt </dev/null || echo {} >&2\n",
            self.header(""),
            quote("schedule:interrupt failed; the scheduler picks up the release at the next minute."),
        )
    }

    fn interrupt_command(&self) -> RemoteCommand {
        let display = format!("./{} schedule:interrupt", self.site.binary_name);
        self.command(
            keys::SCHEDULE_INTERRUPT,
            self.as_app(self.interrupt_body()),
            display,
            self.command_timeout,
        )
    }

    fn rollback(&self, previous: &str) -> String {
        let switch_back = format!(
            r#"{header}[ -x "$rel/$bin" ] || fail "The previous release $sha is gone, so there is nothing to go back to."
ln -sfn "$rel" current.sokmo-new
mv -T -- current.sokmo-new current
echo "sokmo:switched"
echo "sokmo:switched_at=$(date +%s)"
if [ -f "$rel/.sokmo-release" ]; then touch "$rel/.sokmo-release"; fi
echo "current points back at $rel"
"#,
            header = self.header(previous),
        );
        format!(
            "set -eu\n{switch_back}\n{restart}{interrupt}\n",
            switch_back = self.app_line(&switch_back),
            restart = self.restart_lines(),
            interrupt = self.app_line(&self.interrupt_body()),
        )
    }
}

#[cfg(test)]
mod tests;
