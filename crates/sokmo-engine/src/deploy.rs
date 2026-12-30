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
use crate::runner::{RemoteCommand, Runner};
use crate::shell::quote;
use crate::site::{APP_KEY_EMPTY, APP_KEY_GIVEN, APP_KEY_LINE, LOCK_ENV};
use crate::step::{self, Observer, PlannedStep, StepEvent, run_command_step};
use crate::target::{
    Release, Runtime, ServerTarget, SiteTarget, parse_built_with, parse_release_folder, redact_url, release_folder,
    validate_artifact_url, validate_sha, validate_sha256,
};
use crate::trial::{self, Trial};
use crate::web_server::WebServer;

mod deadline;
mod health;
mod migrate;
mod reach;
mod run;
mod scripts;

pub use run::{run_deploy, run_rollback};

use health::{Answered, health_check};
pub use migrate::migration_failure;

pub use reach::{DomainProblem, DomainTrouble};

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
    /// Whether the agent can say that PHP goes on without a reload, see
    /// [`KEEPS_PHP_AGENT`](crate::php::cache::KEEPS_PHP_AGENT). Only for a release that is tried.
    pub keeps_php: bool,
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
            keeps_php: false,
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
        let download = scripts.download_command(&release, &folder, &options);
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
            self.rollback_timeout(),
        ))
    }

    /// For PHP: empties its cache of older releases, without losing a request. An agent that can leaves that out while
    /// it is safe. A rollback and a saved environment always reload, because their files changed.
    fn reload_command(&self) -> Option<RemoteCommand> {
        self.scripts.site.php?;
        let reload = self.scripts.unit(if self.scripts.keeps_php {
            "refresh web"
        } else {
            "reload web"
        });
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

/// The check cannot tell a problem of the server from one of the release or of the public address.
pub const RESTORED_FAILED: &str = "Rolled back, but the check of the restored release failed";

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
    /// Whether the agent decides if PHP reloads after a deploy.
    keeps_php: bool,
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
        let tries = options.try_release && site.php.is_some();
        Ok(Self {
            tries,
            keeps_php: tries && options.keeps_php,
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

    fn download_command(&self, release: &Release, folder: &str, options: &DeployOptions) -> RemoteCommand {
        let mut download = self.command(
            keys::DOWNLOAD,
            self.download(release, options.built_here.as_deref()),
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
        download
    }
}

#[cfg(test)]
mod tests;
