//! Provisioning a fresh Ubuntu 24.04 or 26.04 LTS server (US-1).
//!
//! The 8 steps each run one script from `ops/provision/`, found by its number:
//!
//! | # | Key | Script |
//! |---|---|---|
//! | 1 | `connect` | `01-*.sh` |
//! | 2 | `packages` | `02-*.sh` |
//! | 3 | `sokmo_user` | `03-*.sh` |
//! | 4 | `ssh_keys_only` | `04-*.sh` |
//! | 5 | `postgresql` | `05-*.sh` |
//! | 6 | `firewall` | `06-*.sh` |
//! | 7 | `caddy`, or the server's other [`WebServer`] | [`WebServer::script`] |
//! | 8 | `agent` | `08-agent.sh` |
//!
//! The panel runs step 8 separately because it streams a binary and changes identities.
//! Each script runs with `bash -c`, as the SSH user (through `sudo -n` when that user is not
//! root), with the plan's `SOKMO_*` variables set. Re-running provision skips the steps that
//! finished in an earlier run.
//!
//! A new server can restart once at the end of step 2, to use the updates of Ubuntu before anything
//! of Sokmo runs on it. The script decides and restarts. Here the step goes on until the server
//! answers with another boot ID.

use std::path::Path;
use std::time::Duration;

use tokio::time::Instant;

use crate::error::{PlanError, RunnerError, ScriptsError, ValidationError};
use crate::runner::{OutputStream, RemoteCommand, Runner};
use crate::shell::quote;
use crate::step::{self, Observer, PlannedStep, StepEvent};
use crate::target::ServerTarget;
use crate::web_server::WebServer;

/// The keys and labels of the 8 steps, in order, on a server with Caddy.
pub const PROVISION_STEPS: [(&str, &str); 8] = [
    ("connect", "Connect to the server"),
    ("packages", "Install base packages"),
    ("sokmo_user", "Create the sokmo user"),
    ("ssh_keys_only", "Allow SSH keys only"),
    ("postgresql", "Install PostgreSQL"),
    ("firewall", "Open ports 22, 80 and 443"),
    ("caddy", "Install Caddy"),
    ("agent", "Switch to the Sokmo agent"),
];

/// Services installed on a server, also saved for future agent upgrades.
#[derive(Debug, Default, Clone, Copy, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvisionRole {
    /// Sites with local PostgreSQL.
    #[default]
    AppDatabase,
    /// Sites without local PostgreSQL.
    App,
    /// PostgreSQL without web services.
    Database,
}

impl ProvisionRole {
    /// Stable value used by the shell scripts and the agent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppDatabase => "app_database",
            Self::App => "app",
            Self::Database => "database",
        }
    }

    /// Whether a step runs for this role.
    pub fn needs(self, key: &str) -> bool {
        match self {
            Self::AppDatabase => true,
            Self::App => key != "postgresql",
            Self::Database => key.parse::<WebServer>().is_err(),
        }
    }

    /// Whether the server has sites, and so a web server.
    pub fn has_sites(self) -> bool {
        self != Self::Database
    }

    /// Count any role skips immediately following the last finished step.
    pub fn progress(self, completed: u8) -> u8 {
        let mut count = completed;
        while let Some((key, _)) = PROVISION_STEPS.get(usize::from(count)) {
            if self.needs(key) {
                break;
            }
            count += 1;
        }
        count
    }

    /// Keep the original positions even for steps that do not apply.
    pub fn steps(self, web_server: WebServer) -> [(&'static str, &'static str); 8] {
        let mut steps = PROVISION_STEPS;
        steps[6] = (web_server.as_str(), web_server.install_label());
        if self == Self::Database {
            steps[5].1 = "Allow SSH only";
        }
        steps
    }
}

/// One provision script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionScript {
    /// The file name, such as `03-sokmo-user.sh`.
    pub name: String,
    /// The bash script.
    pub contents: String,
}

/// The 8 provision scripts, in step order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionScripts {
    scripts: Vec<ProvisionScript>,
}

impl ProvisionScripts {
    /// Takes the 8 scripts in order. Their names must start with `01-` to `08-` and end in `.sh`.
    pub fn new(scripts: Vec<ProvisionScript>) -> Result<Self, ScriptsError> {
        if scripts.len() != PROVISION_STEPS.len() {
            return Err(ScriptsError::Count(scripts.len()));
        }
        for (index, script) in scripts.iter().enumerate() {
            let prefix = format!("{:02}-", index + 1);
            if !is_script_name(&script.name) || !script.name.starts_with(&prefix) {
                return Err(ScriptsError::Name(script.name.clone()));
            }
            if script.contents.trim().is_empty() || script.contents.contains('\0') {
                return Err(ScriptsError::Content(script.name.clone()));
            }
        }
        Ok(Self { scripts })
    }

    /// Reads `01-*.sh` to `08-*.sh` from `dir`, such as the repository's `ops/provision/`. Of the
    /// scripts that install a web server it takes the one for `web_server`.
    pub fn from_dir(dir: &Path, web_server: WebServer) -> Result<Self, ScriptsError> {
        let read_error = |path: &Path, source| ScriptsError::Read {
            path: path.to_owned(),
            source,
        };
        let mut names = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| read_error(dir, e))? {
            let entry = entry.map_err(|e| read_error(dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let other = |server: &WebServer| *server != web_server && server.script() == name;
            if is_script_name(&name) && !WebServer::ALL.iter().any(other) {
                names.push(name);
            }
        }
        let mut scripts = Vec::with_capacity(PROVISION_STEPS.len());
        for number in 1..=PROVISION_STEPS.len() {
            let prefix = format!("{number:02}-");
            let mut matching = names.iter().filter(|name| name.starts_with(&prefix));
            let Some(name) = matching.next() else {
                return Err(ScriptsError::Missing {
                    dir: dir.to_owned(),
                    prefix,
                });
            };
            if matching.next().is_some() {
                return Err(ScriptsError::Duplicate {
                    dir: dir.to_owned(),
                    prefix,
                });
            }
            let path = dir.join(name);
            let contents = std::fs::read_to_string(&path).map_err(|e| read_error(&path, e))?;
            scripts.push(ProvisionScript {
                name: name.clone(),
                contents,
            });
        }
        Self::new(scripts)
    }

    /// The scripts, in step order.
    pub fn scripts(&self) -> &[ProvisionScript] {
        &self.scripts
    }
}

/// `NN-name.sh`, with a plain name.
fn is_script_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    name.len() > 6
        && name.len() <= 128
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b'-'
        && name.ends_with(".sh")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// How a provision run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionOutcome {
    /// Every step has finished, now or in an earlier run. The server is ready.
    Succeeded,
    /// A step failed. Run provision again with `completed_steps = position - 1` to continue.
    Failed {
        /// The failed step's place, from 1.
        position: u8,
        /// The failed step's key.
        step: &'static str,
        /// What went wrong.
        reason: String,
    },
}

/// The place of the step that installs the updates of Ubuntu.
const PACKAGES: u8 = 2;

/// How long a server that restarts may stay away.
#[derive(Debug, Clone, Copy)]
pub struct RestartWait {
    /// A machine of its own checks its memory and disks first, which can take minutes.
    pub limit: Duration,
    /// The pause between two questions.
    pub pause: Duration,
}

impl Default for RestartWait {
    fn default() -> Self {
        Self {
            limit: Duration::from_secs(10 * 60),
            pause: Duration::from_secs(5),
        }
    }
}

/// The 7 steps that prepare a fresh server.
#[derive(Debug, Clone)]
pub struct ProvisionPlan {
    role: ProvisionRole,
    steps: Vec<PlannedStep>,
    commands: Vec<RemoteCommand>,
    owner_keys: Option<Vec<String>>,
    sign_in: bool,
    restart: RestartWait,
    restarted_before: bool,
}

impl ProvisionPlan {
    /// How long each step may run by default. Installing packages on a small droplet is slow.
    pub const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);

    /// Builds the plan. `env` holds the variables every script gets, such as
    /// `SOKMO_PUBLIC_KEY`; names must look like `SOKMO_PUBLIC_KEY`.
    pub fn new(server: &ServerTarget, scripts: ProvisionScripts, env: &[(String, String)]) -> Result<Self, PlanError> {
        Self::for_role(server, scripts, env, ProvisionRole::default())
    }

    /// Build a plan with the services and firewall for the selected role.
    pub fn for_role(
        server: &ServerTarget,
        scripts: ProvisionScripts,
        env: &[(String, String)],
        role: ProvisionRole,
    ) -> Result<Self, PlanError> {
        server.validate()?;
        if server.user == crate::agent::USER {
            return Err(ValidationError::AgentProvision.into());
        }
        let mut assignments = String::new();
        for (name, value) in env {
            validate_env(name, value)?;
            assignments.push_str(&format!(" {name}={}", quote(value)));
        }
        if role != ProvisionRole::AppDatabase {
            assignments.push_str(&format!(" SOKMO_SERVER_ROLE={}", quote(role.as_str())));
        }
        assignments.push_str(&web_server_env(role, server.web_server));
        let sudo = if server.needs_sudo() { "sudo -n " } else { "" };
        let mut steps = Vec::with_capacity(PROVISION_STEPS.len());
        let mut commands = Vec::with_capacity(PROVISION_STEPS.len());
        for ((position, (key, label)), script) in
            (1u8..).zip(role.steps(server.web_server)).zip(&scripts.scripts).take(7)
        {
            let display = format!("bash ops/provision/{}", script.name);
            // Read before sudo, which drops the variable: the address this server sees the panel come from.
            let (seen, send) = if key == "firewall" {
                ("seen=${SSH_CONNECTION:-}\n", " SOKMO_PANEL_SEEN=\"${seen%% *}\"")
            } else {
                ("", "")
            };
            let line = format!(
                "set -eu\n{seen}{sudo}env{assignments}{send} bash -c {} {}\n",
                quote(&script.contents),
                quote(&script.name)
            );
            commands.push(RemoteCommand {
                key: format!("provision.{key}"),
                script: line,
                display: display.clone(),
                stdin: None,
                timeout: Self::DEFAULT_STEP_TIMEOUT,
            });
            steps.push(PlannedStep {
                position,
                key,
                label,
                command: display,
            });
        }
        Ok(Self {
            role,
            steps,
            commands,
            owner_keys: None,
            sign_in: false,
            restart: RestartWait::default(),
            restarted_before: false,
        })
    }

    /// Require a personal key on root before making changes, including on a resumed run.
    pub fn require_owner_key(mut self, keys: Vec<String>, panel: Option<&str>) -> Self {
        self.owner_keys = Some(
            keys.into_iter()
                .filter(|key| panel.is_some_and(|own| own != key))
                .collect(),
        );
        self
    }

    /// Require also that somebody signed in with such a key. On root it shows only its public half.
    pub fn require_sign_in(mut self) -> Self {
        self.sign_in = true;
        self
    }

    /// Waits this long for a server that restarts, instead of the default.
    pub fn with_restart_wait(mut self, wait: RestartWait) -> Self {
        self.restart = wait;
        self
    }

    /// An earlier run restarted the server and did not see it again. Its packages are installed, so
    /// step 2 only waits until it answers.
    pub fn after_restart(mut self) -> Self {
        self.restarted_before = true;
        self
    }

    /// Gives every step `timeout` instead of the default.
    pub fn with_step_timeout(mut self, timeout: Duration) -> Self {
        for command in &mut self.commands {
            command.timeout = timeout;
        }
        self
    }

    /// The 7 steps.
    pub fn steps(&self) -> &[PlannedStep] {
        &self.steps
    }

    /// The command for each step, in order.
    pub fn commands(&self) -> &[RemoteCommand] {
        &self.commands
    }
}

/// What the scripts get when the server's web server is not the one they take without it.
pub(crate) fn web_server_env(role: ProvisionRole, web_server: WebServer) -> String {
    if web_server.is_default() || !role.has_sites() {
        return String::new();
    }
    format!(" SOKMO_WEB_SERVER={}", quote(web_server.as_str()))
}

fn validate_env(name: &str, value: &str) -> Result<(), ValidationError> {
    let mut bytes = name.bytes();
    let ok = matches!(bytes.next(), Some(b'A'..=b'Z' | b'_'))
        && bytes.all(|b| matches!(b, b'A'..=b'Z' | b'0'..=b'9' | b'_'))
        && name.len() <= 64;
    if !ok {
        return Err(ValidationError::EnvName(name.to_owned()));
    }
    if value.contains('\0') {
        return Err(ValidationError::EnvValue(name.to_owned()));
    }
    Ok(())
}

/// Runs the plan, skipping the first `completed_steps` steps (the `servers.provision_step`
/// column), and stops at the first failure.
pub async fn run_provision<R, O>(
    plan: &ProvisionPlan,
    runner: &R,
    observer: &mut O,
    completed_steps: u8,
) -> ProvisionOutcome
where
    R: Runner + ?Sized,
    O: Observer + ?Sized,
{
    let mut offset = 0;
    // A wait for the restart comes before the check of the owner's key, which needs the server. It is a part of
    // step 2, so that step is reported here and not again below.
    let mut waited = false;
    let mut packages_started = None;
    if plan.restarted_before && completed_steps + 1 == PACKAGES {
        let packages = &plan.steps[usize::from(completed_steps)];
        let started = step::start(observer, packages);
        match wait_for_restart(runner, observer, packages, plan.restart, None).await {
            // Another machine by now, rebuilt since then: its packages are still to come.
            Ok(Seen::NeverRestarted) => packages_started = Some(started),
            Ok(Seen::Ready) => {
                step::finish(observer, packages, started, &Ok(()));
                waited = true;
            }
            Err(reason) => {
                step::finish(observer, packages, started, &Err(reason.clone()));
                return ProvisionOutcome::Failed {
                    position: PACKAGES,
                    step: packages.key,
                    reason,
                };
            }
        }
    }
    if completed_steps < 4
        && let Some(keys) = &plan.owner_keys
    {
        let connect = &plan.steps[0];
        let started = step::start(observer, connect);
        let wanted: Vec<String> = keys
            .iter()
            .flat_map(|key| [format!("root-key {key}"), format!("signed-in {key}")])
            .collect();
        let run = step::run_command_wanting(runner, observer, connect, &plan.commands[0], &wanted).await;
        let result = run.result.and_then(|()| {
            let said = |mark: &str, key: &str| run.control.iter().any(|line| line.strip_prefix(mark) == Some(key));
            let mut on_root = keys.iter().filter(|key| said("root-key ", key)).peekable();
            if on_root.peek().is_none() {
                Err("Setup stopped before changing SSH passwords. Add an owner's SSH key to Settings and root's authorized_keys, or confirm provider console access. Then retry.".to_owned())
            } else if plan.sign_in && !on_root.any(|key| said("signed-in ", key)) {
                Err("Setup stopped before changing SSH passwords. Sign in once with your key, so you are not locked out, or confirm provider console access. Then retry.".to_owned())
            } else {
                Ok(())
            }
        });
        step::finish(observer, connect, started, &result);
        // The page adds up the time of the steps, so the check counts for one of them.
        packages_started = packages_started.map(|at| at + started.elapsed());
        if let Err(reason) = result {
            if packages_started.is_some() {
                step::skip(observer, &plan.steps[1], "An earlier step failed.");
            }
            return ProvisionOutcome::Failed {
                position: 1,
                step: "connect",
                reason,
            };
        }
        offset = 1;
    }
    let mut outcome = ProvisionOutcome::Succeeded;
    for (planned, command) in plan.steps.iter().zip(&plan.commands).skip(offset) {
        if waited && planned.position == PACKAGES {
            continue;
        }
        if !plan.role.needs(planned.key) {
            step::skip(observer, planned, "Not needed for this role.");
        } else if planned.position <= completed_steps {
            step::skip(observer, planned, "Done in an earlier run.");
        } else if outcome != ProvisionOutcome::Succeeded {
            step::skip(observer, planned, "An earlier step failed.");
        } else {
            let started = packages_started
                .take_if(|_| planned.position == PACKAGES)
                .unwrap_or_else(|| step::start(observer, planned));
            if let Err(reason) = run_step(plan, runner, observer, planned, command, started).await {
                outcome = ProvisionOutcome::Failed {
                    position: planned.position,
                    step: planned.key,
                    reason,
                };
            }
        }
    }
    outcome
}

async fn run_step(
    plan: &ProvisionPlan,
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
    started: Instant,
) -> Result<(), String> {
    let run = step::run_command(runner, observer, step, command).await;
    let boot = run.control.iter().find_map(|line| line.strip_prefix("restarting "));
    let result = match boot {
        // The connection can end with the server, so how the script ended says nothing.
        Some(boot) if step.position == PACKAGES => {
            observer.on_event(StepEvent::Restarting { position: PACKAGES });
            wait_for_restart(runner, observer, step, plan.restart, Some(boot))
                .await
                .map(|_| ())
        }
        _ => run.result,
    };
    step::finish(observer, step, started, &result);
    result
}

/// What a server says about its last start.
struct Boot {
    now: String,
    /// The one that step 2 ended. `-` on a server that it did not restart.
    before: String,
    state: String,
}

/// Prints `sokmo:boot <boot ID> <boot ID that step 2 ended> <state>`, once everything has started.
const ASK_BOOT: &str = r#"now=$(cat /proc/sys/kernel/random/boot_id) || exit 1
before=$(cat /var/lib/sokmo-setup-restart 2>/dev/null || :)
state=$(systemctl is-system-running 2>/dev/null || :)
case $state in
    initializing | starting) state=$(timeout 60 systemctl is-system-running --wait 2>/dev/null || :) ;;
esac
printf 'sokmo:boot %s %s %s\n' "$now" "${before:--}" "${state:-unknown}"
"#;

/// `None` while the server does not answer. Only a wrong host key is an error: waiting does not help there.
async fn ask_boot(runner: &(impl Runner + ?Sized)) -> Result<Option<Boot>, RunnerError> {
    let command = RemoteCommand {
        key: "provision.boot".into(),
        script: ASK_BOOT.into(),
        display: "Ask whether the server is back".into(),
        stdin: None,
        timeout: Duration::from_secs(75),
    };
    let Ok(mut running) = runner.run(&command).await else {
        return Ok(None);
    };
    let mut boot = None;
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stdout
            && let Some(answer) = line.text.strip_prefix("sokmo:boot ")
        {
            let mut words = answer.split_whitespace().map(str::to_owned);
            boot = words
                .next()
                .zip(words.next())
                .zip(words.next())
                .map(|((now, before), state)| Boot { now, before, state });
        }
    }
    match running.wait().await {
        Err(error @ RunnerError::HostKeyMismatch { .. }) => Err(error),
        Ok(exit) if exit.success() => Ok(boot),
        _ => Ok(None),
    }
}

enum Seen {
    Ready,
    /// It answers, and step 2 has never restarted it.
    NeverRestarted,
}

/// Waits until the server answers with another boot ID than `ended`. Without `ended` an earlier run
/// asked for the restart, and a server that runs is enough, also when the restart did not happen.
async fn wait_for_restart(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    wait: RestartWait,
    ended: Option<&str>,
) -> Result<Seen, String> {
    let started = Instant::now();
    let mut answers = false;
    let back = async {
        loop {
            let boot = ask_boot(runner).await.map_err(|error| error.to_string())?;
            answers = boot.is_some();
            if let Some(boot) = boot {
                if ended.is_none() && boot.before == "-" {
                    return Ok(None);
                }
                if boot.now != ended.unwrap_or(&boot.before) {
                    let after = match ended {
                        Some(_) => format!(" after {} seconds", started.elapsed().as_secs()),
                        None => String::new(),
                    };
                    return Ok(Some(format!("[ok] The server is back{after}")));
                }
                if ended.is_none() && boot.state != "stopping" {
                    return Ok(Some(
                        "[warn] The server did not restart. Setup goes on without it.".to_owned(),
                    ));
                }
            }
            tokio::time::sleep(wait.pause).await;
        }
    };
    let result: Result<Result<Option<String>, String>, _> = tokio::time::timeout(wait.limit, back).await;
    if let Ok(result) = result {
        let Some(line) = result? else {
            return Ok(Seen::NeverRestarted);
        };
        step::say(observer, step, line);
        return Ok(Seen::Ready);
    }
    let minutes = wait.limit.as_secs().div_ceil(60);
    Err(if answers {
        format!(
            "The server should restart once to use its updates, but it still runs as before after {minutes} minutes. \
             Press Retry: setup goes on without the restart."
        )
    } else {
        format!(
            "The server restarted to use its updates and has not answered for {minutes} minutes. Open its console at \
             your provider, and start the server there if it is off. Then press Retry: setup goes on with the next \
             step and does not restart the server again."
        )
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::runner::{FakeResponse, FakeRunner, LocalRunner};
    use crate::step::{StepEvent, StepStatus};

    fn server(user: &str) -> ServerTarget {
        ServerTarget {
            host: "203.0.113.10".into(),
            port: 22,
            user: user.into(),
            key_path: "/tmp/key".into(),
            web_server: WebServer::Caddy,
        }
    }

    fn scripts() -> ProvisionScripts {
        let names = [
            "connect",
            "packages",
            "sokmo-user",
            "ssh-keys-only",
            "postgresql",
            "firewall",
            "caddy",
            "agent",
        ];
        ProvisionScripts::new(
            names
                .iter()
                .enumerate()
                .map(|(i, name)| ProvisionScript {
                    name: format!("{:02}-{name}.sh", i + 1),
                    contents: format!("echo step {}", i + 1),
                })
                .collect(),
        )
        .unwrap()
    }

    fn statuses(events: &[StepEvent]) -> Vec<StepStatus> {
        events
            .iter()
            .filter_map(|e| match e {
                StepEvent::Finished { status, .. } => Some(*status),
                _ => None,
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn reported_steps_match_the_plan_for_every_setup_option() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/provision");
        for web_server in WebServer::ALL {
            let target = ServerTarget {
                web_server,
                ..server("root")
            };
            let scripts = ProvisionScripts::from_dir(&dir, web_server).unwrap();
            for role in [ProvisionRole::AppDatabase, ProvisionRole::App, ProvisionRole::Database] {
                let plan = ProvisionPlan::for_role(&target, scripts.clone(), &[], role).unwrap();
                let owner = plan.clone().require_owner_key(vec!["owner".into()], Some("panel"));
                for plan in [plan, owner.clone(), owner.require_sign_in()] {
                    for plan in [plan.clone(), plan.after_restart()] {
                        for completed in 0..=7 {
                            check_reports(&plan, completed).await;
                        }
                    }
                }
            }
        }
    }

    async fn check_reports(plan: &ProvisionPlan, completed: u8) {
        let runner = FakeRunner::new();
        runner.on_key("provision.boot", boot("new", "old", "running"));
        runner.on_key(
            "provision.connect",
            FakeResponse::ok()
                .stdout("sokmo:root-key owner")
                .stdout("sokmo:signed-in owner"),
        );
        let mut events = Vec::new();
        let outcome = run_provision(plan, &runner, &mut |event| events.push(event), completed).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
        let reports: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                StepEvent::Started { position, key, .. } => Some((*position, *key, StepStatus::Running)),
                StepEvent::Finished {
                    position, key, status, ..
                } => Some((*position, *key, *status)),
                _ => None,
            })
            .collect();
        let mut expected = Vec::new();
        let mut commands = Vec::new();
        // A retry first waits for the server, or it could not check anything on it.
        let retry = plan.restarted_before && completed == 1;
        if retry {
            commands.push("provision.boot".to_owned());
            expected.extend([(2, "packages", StepStatus::Running), (2, "packages", StepStatus::Ok)]);
        }
        for step in plan.steps().iter().filter(|step| !retry || step.position != 2) {
            let recheck = step.position == 1 && plan.owner_keys.is_some() && completed < 4;
            if !plan.role.needs(step.key) || (step.position <= completed && !recheck) {
                expected.push((step.position, step.key, StepStatus::Skipped));
                continue;
            }
            expected.push((step.position, step.key, StepStatus::Running));
            expected.push((step.position, step.key, StepStatus::Ok));
            commands.push(format!("provision.{}", step.key));
        }
        assert_eq!(reports, expected);
        assert_eq!(runner.keys(), commands);
    }

    #[tokio::test]
    async fn owner_access_is_checked_before_changes_and_again_on_resume() {
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[])
            .unwrap()
            .require_owner_key(vec!["SHA256:panel".into(), "SHA256:owner".into()], Some("SHA256:panel"));
        for completed in [0, 3] {
            for key in ["SHA256:panel", "SHA256:unrelated", ""] {
                let runner = FakeRunner::new();
                runner.on_key(
                    "provision.connect",
                    FakeResponse::ok().stdout(format!("sokmo:root-key {key}")),
                );
                let outcome = run_provision(&plan, &runner, &mut |_| {}, completed).await;
                assert!(matches!(outcome, ProvisionOutcome::Failed { position: 1, .. }));
                assert_eq!(runner.keys(), ["provision.connect"]);
            }
            let runner = FakeRunner::new();
            runner.on_key(
                "provision.connect",
                FakeResponse::ok().stdout("sokmo:root-key SHA256:owner"),
            );
            let mut events = Vec::new();
            assert_eq!(
                run_provision(&plan, &runner, &mut |e| events.push(e), completed).await,
                ProvisionOutcome::Succeeded
            );
            assert!(runner.keys().iter().any(|k| k == "provision.ssh_keys_only"));
            assert!(!events.iter().any(|e| matches!(e, StepEvent::Output { .. })));
        }
    }

    #[tokio::test]
    async fn the_key_on_root_has_to_be_the_one_that_signed_in() {
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[])
            .unwrap()
            .require_owner_key(vec!["SHA256:owner".into(), "SHA256:old".into()], Some("SHA256:panel"))
            .require_sign_in();
        for (signed_in, starts) in [
            (&[][..], false),
            (&["old"], false),
            (&["panel"], false),
            (&["old", "owner"], true),
        ] {
            for completed in [0, 3] {
                let runner = FakeRunner::new();
                let mut answer = FakeResponse::ok().stdout("sokmo:root-key SHA256:owner");
                for key in signed_in {
                    answer = answer.stdout(format!("sokmo:signed-in SHA256:{key}"));
                }
                runner.on_key("provision.connect", answer);
                let outcome = run_provision(&plan, &runner, &mut |_| {}, completed).await;
                assert_eq!(outcome == ProvisionOutcome::Succeeded, starts, "{signed_in:?}");
                if let ProvisionOutcome::Failed { reason, .. } = outcome {
                    assert!(reason.contains("Sign in once with your key"), "{reason}");
                    assert_eq!(runner.keys(), ["provision.connect"]);
                }
            }
        }
    }

    #[tokio::test]
    async fn an_owner_key_is_found_anywhere_in_a_long_list() {
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[])
            .unwrap()
            .require_owner_key(vec!["SHA256:600".into()], Some("SHA256:panel"))
            .require_sign_in();
        let mut answer = FakeResponse::ok();
        for mark in ["root-key", "signed-in"] {
            for key in 0..1_200 {
                answer = answer.stdout(format!("sokmo:{mark} SHA256:{key}"));
            }
        }
        let runner = FakeRunner::new();
        runner.on_key("provision.connect", answer);
        let outcome = run_provision(&plan, &runner, &mut |_| {}, 0).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
    }

    #[tokio::test]
    async fn runs_the_seven_steps_before_enrollment_in_order() {
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[]).unwrap();
        let runner = FakeRunner::new();
        let mut events = Vec::new();
        let outcome = run_provision(&plan, &runner, &mut |e| events.push(e), 0).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
        assert_eq!(
            runner.keys(),
            [
                "provision.connect",
                "provision.packages",
                "provision.sokmo_user",
                "provision.ssh_keys_only",
                "provision.postgresql",
                "provision.firewall",
                "provision.caddy"
            ]
        );
        assert_eq!(statuses(&events), [StepStatus::Ok; 7]);
        assert_eq!(plan.steps()[2].command, "bash ops/provision/03-sokmo-user.sh");
    }

    #[tokio::test]
    async fn roles_skip_only_the_unneeded_service_and_keep_step_positions() {
        for (role, skipped) in [(ProvisionRole::App, 5), (ProvisionRole::Database, 7)] {
            assert_eq!(role.progress(skipped as u8 - 1), skipped as u8);
            assert_eq!(role.progress(0), 0);
            let plan = ProvisionPlan::for_role(&server("root"), scripts(), &[], role).unwrap();
            let runner = FakeRunner::new();
            let mut events = Vec::new();
            let outcome = run_provision(&plan, &runner, &mut |e| events.push(e), 0).await;
            assert_eq!(outcome, ProvisionOutcome::Succeeded);
            let mut expected = [StepStatus::Ok; 7];
            expected[skipped - 1] = StepStatus::Skipped;
            assert_eq!(statuses(&events), expected);
            assert_eq!(
                runner.keys(),
                PROVISION_STEPS[..7]
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| index + 1 != skipped)
                    .map(|(_, (key, _))| format!("provision.{key}"))
                    .collect::<Vec<_>>()
            );
            assert!(
                plan.commands()[5]
                    .script
                    .contains(&format!("SOKMO_SERVER_ROLE='{}'", role.as_str()))
            );
            let retry = FakeRunner::new();
            run_provision(&plan, &retry, &mut |_| {}, 5).await;
            assert_eq!(retry.keys()[0], "provision.firewall");
            assert_eq!(retry.keys().len(), if role == ProvisionRole::App { 2 } else { 1 });
        }
    }

    #[tokio::test]
    async fn stops_at_a_failure_and_resumes_from_it() {
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[]).unwrap();
        let runner = FakeRunner::new();
        runner.on_key(
            "provision.postgresql",
            FakeResponse::exit(100).stderr("E: Unable to locate package"),
        );
        let mut events = Vec::new();
        let outcome = run_provision(&plan, &runner, &mut |e| events.push(e), 0).await;
        let ProvisionOutcome::Failed { position, step, reason } = outcome else {
            panic!("expected a failure")
        };
        assert_eq!((position, step), (5, "postgresql"));
        assert!(reason.contains("Unable to locate package"), "{reason}");
        assert_eq!(runner.keys().len(), 5);
        use StepStatus::{Failed, Ok, Skipped};
        assert_eq!(statuses(&events), [Ok, Ok, Ok, Ok, Failed, Skipped, Skipped]);

        // The next run continues from the failed step and does not redo the others.
        let retry = FakeRunner::new();
        let mut events = Vec::new();
        let outcome = run_provision(&plan, &retry, &mut |e| events.push(e), position - 1).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
        assert_eq!(
            retry.keys(),
            ["provision.postgresql", "provision.firewall", "provision.caddy"]
        );
        assert_eq!(statuses(&events), [Skipped, Skipped, Skipped, Skipped, Ok, Ok, Ok]);
    }

    #[test]
    fn quotes_variables_and_uses_sudo_for_other_users() {
        let env = [(
            "SOKMO_PUBLIC_KEY".to_owned(),
            "ssh-ed25519 AAAA panel@sokmo'; reboot; '".to_owned(),
        )];
        assert!(ProvisionPlan::new(&server("sokmo"), scripts(), &env).is_err());
        let plan = ProvisionPlan::new(&server("ubuntu"), scripts(), &env).unwrap();
        let script = &plan.commands()[0].script;
        assert!(script.starts_with(
            "set -eu\nsudo -n env SOKMO_PUBLIC_KEY='ssh-ed25519 AAAA panel@sokmo'\\''; reboot; '\\''' bash -c "
        ));
        let root = ProvisionPlan::new(&server("root"), scripts(), &env).unwrap();
        assert!(!root.commands()[0].script.contains("sudo"));

        for name in ["lower", "A-B", "1ABC", "A B", "PATH=x", ""] {
            let env = [(name.to_owned(), "v".to_owned())];
            assert!(
                ProvisionPlan::new(&server("root"), scripts(), &env).is_err(),
                "{name:?} passed"
            );
        }
    }

    #[tokio::test]
    async fn scripts_run_verbatim_in_bash() {
        let mut list = scripts().scripts().to_vec();
        list[0].contents = "set -eu\necho \"key=$SOKMO_PUBLIC_KEY\"\necho 'it'\"'\"'s $HOME' \"$0\"\n".into();
        let scripts = ProvisionScripts::new(list).unwrap();
        let env = [("SOKMO_PUBLIC_KEY".to_owned(), "ssh-ed25519 AAAA x'y $(id)".to_owned())];
        let plan = ProvisionPlan::new(&server("root"), scripts, &env)
            .unwrap()
            .with_step_timeout(Duration::from_secs(10));
        let mut output = Vec::new();
        let observer = &mut |event| {
            if let StepEvent::Output { position: 1, line, .. } = event {
                output.push(line.text);
            }
        };
        let outcome = run_provision(&plan, &LocalRunner::new(), observer, 0).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
        assert_eq!(output, ["key=ssh-ed25519 AAAA x'y $(id)", "it's $HOME 01-connect.sh"]);
    }

    #[cfg(unix)]
    #[test]
    fn postgres_only_adds_an_assigned_private_address_on_database_hosts() {
        let script = include_str!("../../../ops/provision/05-postgresql.sh");
        let check =
            &script[script.find("role=${SOKMO_SERVER_ROLE").unwrap()..script.find("# Passwords are stored").unwrap()];
        for (role, private, expected) in [
            ("app_database", "10.1.2.3", "localhost"),
            ("database", "", "localhost"),
            ("database", "10.1.2.3", "localhost,10.1.2.3"),
            ("database", "192.168.1.1", ""),
            ("database", "203.0.113.1", ""),
        ] {
            let output = std::process::Command::new("bash")
                .env("SOKMO_SERVER_ROLE", role)
                .env("SOKMO_PRIVATE_IPV4", private)
                .args([
                    "-c",
                    &format!(
                        r#"set -eu
state=/nonexistent
fail() {{ exit "$1"; }}
ip() {{ echo '2: eth1 inet 10.1.2.3/24'; echo '1: eth0 inet 203.0.113.1/24'; }}
listen=localhost
{check}
listen=$desired
{check}
echo "$desired""#
                    ),
                ])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(if expected.is_empty() { 3 } else { 0 }));
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
        }
    }

    /// A server that was in Sokmo before can still serve the databases of sites on other servers.
    #[cfg(unix)]
    #[test]
    fn postgres_keeps_what_an_earlier_agent_opened_and_nothing_else() {
        let script = include_str!("../../../ops/provision/05-postgresql.sh");
        let part = |from: &str, to: &str| &script[script.find(from).unwrap()..script.find(to).unwrap()];
        let listen = part("role=${SOKMO_SERVER_ROLE", "# Passwords are stored");
        let rules = part(
            "# The database and the address of every opening",
            "# Bootstrap the administrative mapping",
        );
        let state = std::env::temp_dir().join(format!("sokmo-earlier-agent-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("databases.json"),
            r#"[{"site":{"name":"shop"},"source":"10.1.2.9","access":"Active"},
                {"site":{"name":"blog","kind":"postgresql"},"source":"10.1.2.9","access":"Active"},
                {"site":{"name":"gone"},"source":"10.1.2.7","access":"Revoking"},
                {"site":{"name":"wiki","kind":"mysql"},"source":"10.1.2.6","access":"Active"}]"#,
        )
        .unwrap();
        let run = |part: &str, values: &[(&str, &str)]| {
            let output = std::process::Command::new("bash")
                .env("state", &state)
                .env("SOKMO_SERVER_ROLE", "database")
                .envs(values.iter().copied())
                .args([
                    "-c",
                    &format!(
                        r#"set -eu
fail() {{ exit "$1"; }}
ip() {{ echo '2: eth1 inet 10.1.2.3/24'; echo '1: eth0 inet 203.0.113.1/24'; }}
pg_version=18 desired=
{part}
echo "ok $desired""#
                    ),
                ])
                .output()
                .unwrap();
            assert!(matches!(output.status.code(), Some(0 | 3)), "{output:?}");
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        let both = "localhost,10.1.2.3,203.0.113.1";
        let opened = "9 host 10.1.2.9 255.255.255.255 scram-sha-256 shop ";
        assert_eq!(run(listen, &[("listen", both)]), None, "no agent was here");
        assert_eq!(run(rules, &[("rules", opened)]), None, "no agent was here");
        assert_eq!(run(listen, &[("listen", "")]), None);
        std::fs::write(state.join("configured"), "").unwrap();
        for (now, private, expected) in [
            (both, "", Some(both)),
            ("localhost", "", Some("localhost")),
            (
                "localhost,203.0.113.1",
                "10.1.2.3",
                Some("localhost,203.0.113.1,10.1.2.3"),
            ),
            ("localhost, 10.1.2.3", "10.1.2.3", Some("localhost, 10.1.2.3")),
            ("*", "", None),
            ("", "", None),
            ("  ", "", None),
            ("localhost,0.0.0.0", "", None),
            ("localhost,198.51.100.1", "", None),
        ] {
            let said = run(listen, &[("listen", now), ("SOKMO_PRIVATE_IPV4", private)]);
            assert_eq!(said, expected.map(|expected| format!("ok {expected}")), "{now}");
        }
        for (rule, accepted) in [
            (opened, true),
            ("9 hostssl 10.1.2.9 255.255.255.255 scram-sha-256 blog ", true),
            ("9 host 10.1.2.9 255.255.255.255 scram-sha-256 all ", false),
            ("9 host 10.1.2.9 255.255.255.0 scram-sha-256 shop ", false),
            ("9 host 10.1.2.9 255.255.255.255 trust shop ", false),
            ("9 host 10.1.2.8 255.255.255.255 scram-sha-256 shop ", false),
            ("9 host 10.1.2.7 255.255.255.255 scram-sha-256 gone ", false),
            ("9 host 10.1.2.6 255.255.255.255 scram-sha-256 wiki ", false),
            ("9 host 127.0.0.1 255.255.255.255 scram-sha-256 all ", true),
            ("9 host 127.0.0.1 255.255.255.255 md5 all ", false),
            ("9 local - - peer all ", true),
            ("9 - - - - - authentication option not known", false),
        ] {
            assert_eq!(run(rules, &[("rules", rule)]).is_some(), accepted, "{rule}");
        }
        std::fs::remove_dir_all(state).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn firewall_only_adds_web_ports_for_app_hosts() {
        let script = include_str!("../../../ops/provision/06-firewall.sh");
        let rules = script.split_once("# Rules first").unwrap().1;
        let rules = &rules[rules.find("for port in").unwrap()..rules.find("ufw --force enable").unwrap()];
        for (role, already_set) in [
            (ProvisionRole::AppDatabase, false),
            (ProvisionRole::App, true),
            (ProvisionRole::Database, false),
        ] {
            let output = std::process::Command::new("bash")
                .env("SOKMO_SERVER_ROLE", role.as_str())
                .args([
                    "-c",
                    &format!(
                        "set -eu\nssh_ports=(22)\nkeep_open=(3306@203.0.113.9)\nufw() {{ echo \"$*\" >&2; }}\ngrep() {{ {already_set}; }}\n{rules}"
                    ),
                ])
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{log}");
            assert!(log.contains("allow 22/tcp"));
            assert_eq!(log.contains("default deny incoming"), !already_set);
            assert!(!log.contains("5432"));
            // One address keeps the old database, before everybody else is shut out.
            let kept = log.find("allow from 203.0.113.9 to any port 3306 proto tcp").unwrap();
            assert!(log.find("default deny incoming").is_none_or(|deny| kept < deny));
            for port in ["80/tcp", "443/tcp", "443/udp"] {
                assert_eq!(log.contains(port), role != ProvisionRole::Database);
            }
        }
    }

    /// A port that is missing here locks everybody out of the server.
    #[cfg(unix)]
    #[test]
    fn the_firewall_opens_every_port_that_ssh_has() {
        let script = include_str!("../../../ops/provision/06-firewall.sh");
        let (_, find) = script.split_once("install -d -m 755 /run/sshd\n").unwrap();
        let (find, _) = find.split_once("wanted_ports=").unwrap();
        let root = std::env::temp_dir().join(format!("sokmo-ssh-ports-{}", std::process::id()));
        std::fs::create_dir_all(root.join("default")).unwrap();
        std::fs::write(root.join("default/ufw"), "IPV6=yes\n").unwrap();
        let program = format!(
            r#"set -Eeuo pipefail
# The bash of macOS has no mapfile.
type mapfile >/dev/null 2>&1 || mapfile() {{ eval "$2=()"; while IFS= read -r line; do eval "$2+=(\"\$line\")"; done; }}
info() {{ :; }}; warn() {{ :; }}; fail() {{ echo "$2"; exit "$1"; }}
sshd() {{ [[ $* == -T && -n $READS ]] || return 255; printf '%b' "$READS"; }}
systemctl() {{
  case $* in
    "is-active --quiet ssh.socket") [[ -n $SOCKET ]] ;;
    # systemd tells what a stopped socket would open too.
    "show -p Listen --value ssh.socket") printf '%b' "${{SOCKET:-0.0.0.0:9999 (Stream)}}" ;;
  esac
}}
# Without -p it names no program.
ss() {{ [[ $* == -Hltnp ]] || return 1; printf '%b' "$LISTENS"; }}
exec 3>&1
ufw() {{ echo "$1 $2" >&3; }}
{}"#,
            find.replace("/usr/sbin/sshd", "sshd").replace("/etc/", "./")
        );
        // sshd's own answer, the two files, ssh.socket, what listens now, and the connection of this session.
        let opens = |[reads, main, extra, socket, listens, connection]: [&str; 6]| {
            std::fs::create_dir_all(root.join("ssh/sshd_config.d")).unwrap();
            std::fs::write(root.join("ssh/sshd_config"), main).unwrap();
            std::fs::write(root.join("ssh/sshd_config.d/50-port.conf"), extra).unwrap();
            let mut bash = std::process::Command::new("bash");
            bash.current_dir(&root)
                .args(["-c", &program])
                .env_remove("SSH_CONNECTION");
            bash.envs([("READS", reads), ("SOCKET", socket), ("LISTENS", listens)]);
            if !connection.is_empty() {
                bash.env("SSH_CONNECTION", connection);
            }
            let output = bash.output().unwrap();
            assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
            (
                output.status.code(),
                String::from_utf8(output.stdout).unwrap().trim_end().replace('\n', ", "),
            )
        };
        let listens = "LISTEN 0 128 [::]:2022 [::]:* users:((\"sshd\",pid=7,fd=3))\n\
                       LISTEN 0 511 0.0.0.0:8080 0.0.0.0:* users:((\"nginx\",pid=8,fd=6))\n";
        let session = "198.51.100.7 50000 203.0.113.9 2023";
        for (from, ports) in [
            // What sshd itself says counts, and not the files.
            (
                ["port 2222\naddressfamily any\n", "Port 22", "", "", "", ""],
                "allow 2222/tcp",
            ),
            // Without its answer, the files count.
            (["", "#Port 22\nPort 2222\n", "", "", "", ""], "allow 2222/tcp"),
            (["", "UsePAM yes\n", "port 2200\n", "", "", ""], "allow 2200/tcp"),
            (
                ["port 22\nport 2222\n", "", "", "", "", ""],
                "allow 22/tcp, allow 2222/tcp",
            ),
            (
                ["", "Port 2222\n", "Port 2200\n", "", "", ""],
                "allow 2200/tcp, allow 2222/tcp",
            ),
            (
                [
                    "port 22\n",
                    "",
                    "",
                    "0.0.0.0:2222 (Stream)\n[::]:2222 (Stream)\n2223 (Stream)\n/run/ssh (Stream)\n",
                    "",
                    "",
                ],
                "allow 22/tcp, allow 2222/tcp, allow 2223/tcp",
            ),
            (["port 22\n", "", "", "", listens, ""], "allow 22/tcp, allow 2022/tcp"),
            (["port 22\n", "", "", "", "", session], "allow 22/tcp, allow 2023/tcp"),
            (
                ["port 22\n", "", "", "[::]:2222 (Stream)\n", listens, session],
                "allow 22/tcp, allow 2022/tcp, allow 2023/tcp, allow 2222/tcp",
            ),
            (["", "", "", "", "", ""], "allow 22/tcp"),
        ] {
            assert_eq!(opens(from), (Some(0), ports.into()), "{from:?}");
        }
        let (code, said) = opens(["port 22\nport 5432\n", "", "", "", "", ""]);
        assert_eq!(code, Some(3));
        assert!(said.contains("Move SSH off PostgreSQL port 5432"), "{said}");
        assert!(!said.contains("allow 5432"), "{said}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_firewall_keeps_a_port_open_only_for_an_address() {
        let script = include_str!("../../../ops/provision/06-firewall.sh");
        let check = &script[script.find("read -r -a keep_open").unwrap()..script.find("# The SSH ports come").unwrap()];
        for (rules, passes) in [
            ("3306@203.0.113.9 3306@2001:db8::9", true),
            ("3306", false),
            ("3306@203.0.113.9 70000@203.0.113.9", false),
            ("3306@any", false),
            ("3306@999.1.1.1", false),
            ("03306@203.0.113.9;id", false),
        ] {
            let output = std::process::Command::new("bash")
                .env("SOKMO_KEEP_OPEN", rules)
                .args([
                    "-c",
                    &format!("set -eu\nfail() {{ echo \"$2\" >&2; exit \"$1\"; }}\n{check}"),
                ])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(if passes { 0 } else { 2 }), "{rules}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_firewall_step_hears_where_the_panel_comes_from() {
        let mut list = scripts().scripts().to_vec();
        list[5].contents = "echo \"[$SOKMO_PANEL_SEEN]\"".into();
        // Like sudo on a server, which drops what it does not know.
        let sudo = "sudo() { shift; env -u SSH_CONNECTION \"$@\"; }\n";
        for user in ["root", "ubuntu"] {
            let plan = ProvisionPlan::new(&server(user), ProvisionScripts::new(list.clone()).unwrap(), &[]).unwrap();
            assert!(plan.commands().iter().all(|command| {
                command.script.contains("SOKMO_PANEL_SEEN=") == (command.key == "provision.firewall")
            }));
            for (connection, seen) in [
                (Some("198.51.100.7 50000 203.0.113.9 22"), "[198.51.100.7]"),
                (Some("2001:db8::7 50000 2001:db8::9 22"), "[2001:db8::7]"),
                (None, "[]"),
            ] {
                let mut bash = std::process::Command::new("bash");
                bash.env_remove("SSH_CONNECTION")
                    .args(["-c", &format!("{sudo}{}", plan.commands()[5].script)]);
                if let Some(connection) = connection {
                    bash.env("SSH_CONNECTION", connection);
                }
                let output = bash.output().unwrap();
                assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
                assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), seen, "{user}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn fail2ban_spares_the_panel_and_nobody_else() {
        let script = include_str!("../../../ops/provision/06-firewall.sh");
        let check = &script[script.find("panel_ips=${").unwrap()..script.find("read -r -a keep_open").unwrap()];
        let list = script.lines().find(|line| line.starts_with("ignoreip = ")).unwrap();
        let list = list.trim_end_matches('"');
        let own = "127.0.0.1/8 ::1";
        let jail = std::env::temp_dir().join(format!("sokmo-jail-{}", std::process::id()));
        let spares = |set: &str, seen: Option<&str>| {
            let mut bash = std::process::Command::new("bash");
            bash.env("SOKMO_PANEL_IP", set)
                .env("SSH_CONNECTION", "192.0.2.50 50000 203.0.113.9 22")
                .env("jail", &jail)
                .env_remove("SOKMO_PANEL_SEEN")
                .args(["-c", &format!("set -eu\n{check}\necho \"{list}\"")]);
            if let Some(seen) = seen {
                bash.env("SOKMO_PANEL_SEEN", seen);
            }
            let output = bash.output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        };
        for (set, seen, spared) in [
            ("", Some("198.51.100.7"), "127.0.0.1/8 ::1 198.51.100.7"),
            ("", Some("2001:db8::7"), "127.0.0.1/8 ::1 2001:db8::7"),
            // What the owner set counts alone.
            (
                "203.0.113.0/24, 2001:db8::/64",
                Some("198.51.100.7"),
                "127.0.0.1/8 ::1 203.0.113.0/24 2001:db8::/64",
            ),
            // By hand: the person at the keyboard is not the panel.
            ("", None, own),
            ("", Some(""), own),
            ("", Some("0.0.0.0/0"), own),
            ("", Some("999.1.1.1"), own),
            ("", Some("fe80::1%eth0"), own),
            ("", Some("198.51.100.7\nenabled = false"), own),
        ] {
            assert_eq!(spares(set, seen), format!("ignoreip = {spared}"), "{set:?} {seen:?}");
        }

        // A run by hand keeps the list, and a new address of the panel takes its place.
        for known in [
            "ignoreip = 127.0.0.1/8 ::1 198.51.100.7 2001:db8::7",
            "ignoreip = 127.0.0.1/8 ::1",
        ] {
            std::fs::write(&jail, format!("[sshd]\n{known}\n")).unwrap();
            assert_eq!(spares("", None), known);
            assert_eq!(
                spares("", Some("198.51.100.8")),
                "ignoreip = 127.0.0.1/8 ::1 198.51.100.8"
            );
        }
        std::fs::remove_file(&jail).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn standalone_scripts_share_the_ubuntu_check() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/provision");
        let scripts = ProvisionScripts::from_dir(&dir, WebServer::Caddy).unwrap();
        let nginx = ProvisionScripts::from_dir(&dir, WebServer::Nginx).unwrap();
        assert_eq!(nginx.scripts()[6].name, "07-nginx.sh");
        let first = &scripts.scripts()[0].contents;
        let (_, start) = first.split_once("# BEGIN UBUNTU CHECK\n").unwrap();
        let (check, _) = start.split_once("# END UBUNTU CHECK").unwrap();
        let installer = include_str!("../../../ops/install.sh");
        let all = scripts.scripts().iter().chain([&nginx.scripts()[6]]);
        for script in all.map(|s| s.contents.as_str()).chain([installer]) {
            assert!(script.contains(check) && script.contains("check_ubuntu || exit 2"));
        }
        let pg = &scripts.scripts()[4].contents;
        let suite = pg.lines().find(|line| line.starts_with("Suites: ")).unwrap();
        for (id, version, codename, accepted) in [
            ("ubuntu", "24.04", "noble", true),
            ("ubuntu", "26.04", "resolute", true),
            ("ubuntu", "22.04", "jammy", false),
            ("ubuntu", "25.10", "questing", false),
            ("debian", "26.04", "resolute", false),
        ] {
            let fixture = format!("ID={id}\nVERSION_ID='{version}'\nVERSION_CODENAME={codename}");
            let check = check.replace("/etc/os-release", "/dev/stdin");
            let output = std::process::Command::new("bash")
                .args([
                    "-c",
                    &format!("set -eu\n{check}\ncheck_ubuntu <<'OS' || exit 2\n{fixture}\nOS\necho \"{suite}\""),
                ])
                .output()
                .unwrap();
            if accepted {
                assert!(output.status.success());
                assert_eq!(
                    String::from_utf8_lossy(&output.stdout),
                    format!("Suites: {codename}-pgdg\n")
                );
            } else {
                assert_eq!(output.status.code(), Some(2));
                assert!(String::from_utf8_lossy(&output.stderr).contains(&format!("This server runs {id} {version}.")));
            }
        }
    }

    #[test]
    fn loads_the_real_ops_scripts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/provision");
        if !dir.is_dir() {
            eprintln!("ops/provision is not there; skipping");
            return;
        }
        let scripts = ProvisionScripts::from_dir(&dir, WebServer::Caddy).unwrap();
        assert_eq!(scripts.scripts().len(), 8);
        let env = [("SOKMO_PUBLIC_KEY".to_owned(), "ssh-ed25519 AAAA sokmo".to_owned())];
        let plan = ProvisionPlan::new(&server("root"), scripts, &env).unwrap();
        assert_eq!(plan.steps()[0].command, "bash ops/provision/01-connect.sh");
    }

    #[cfg(unix)]
    #[test]
    fn step_8_installs_no_agent_that_refuses_the_sites_of_a_root_server() {
        let script = include_str!("../../../ops/provision/08-agent.sh");
        let block = &script[script.find("if [[ ${SOKMO_IMPORTS:-} ]]").unwrap()
            ..script.find("if [[ $role != app_database ]]").unwrap()];
        let (major, minor, patch) = crate::agent::IMPORT_AGENT;
        let needed = format!("{major}.{minor}.{patch}");
        for (imports, offered, installs) in [
            ("1:owner-1", "0.15.0", false),
            ("1:owner-1", &*needed, true),
            ("", "0.15.0", true),
        ] {
            let program = format!(
                "set -euo pipefail\nfail() {{ echo \"$1\" >&2; exit 1; }}\n\
                 apt-cache() {{ echo '  Candidate: {offered}'; }}\n\
                 dpkg() {{ [[ $4 == {needed} && $2 == \"$4\" ]]; }}\n\
                 apt-get() {{ echo installed >&2; }}\n{block}"
            );
            let output = std::process::Command::new("bash")
                .env("SOKMO_IMPORTS", imports)
                .args(["-c", &program])
                .output()
                .unwrap();
            let said = String::from_utf8(output.stderr).unwrap();
            assert_eq!(
                (output.status.success(), said.contains("installed")),
                (installs, installs),
                "{said}"
            );
            assert_eq!(
                said.contains(&format!("needs sokmo-agent {needed} or later")),
                !installs
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn step_8_records_another_web_server_and_never_changes_it_under_sites() {
        let script = include_str!("../../../ops/provision/08-agent.sh");
        let block = &script[script.find("web_server=${SOKMO_WEB_SERVER").unwrap()
            ..script.find("printf '\"%s\"\\n' \"$role\"").unwrap()];
        // The Mac's `mv` has no `-T`.
        let block = block.replace("mv -fT", "mv -f");
        let state = std::env::temp_dir().join(format!("sokmo-engine-step-8-{}", std::process::id()));
        let file = state.join("web_server.json");
        for (asked, recorded, sites, result) in [
            (None, None, true, Ok(None)),
            (None, Some("caddy"), true, Ok(None)),
            (Some("nginx"), None, false, Ok(Some("\"nginx\"\n"))),
            (Some("nginx"), Some("nginx"), true, Ok(Some("\"nginx\"\n"))),
            (
                Some("nginx"),
                None,
                true,
                Err("sites on Caddy. Add it to Sokmo again with Caddy."),
            ),
            (
                None,
                Some("nginx"),
                true,
                Err("sites on Nginx. Add it to Sokmo again with Nginx."),
            ),
            (None, Some("nginx"), false, Ok(None)),
            (Some("other"), None, false, Err("Unknown web server.")),
        ] {
            let _ = std::fs::remove_dir_all(&state);
            std::fs::create_dir_all(state.join("sites")).unwrap();
            if let Some(name) = recorded {
                std::fs::write(&file, format!("\"{name}\"\n")).unwrap();
            }
            if sites {
                std::fs::write(state.join("sites/1.json"), "{}").unwrap();
            }
            let program = format!(
                "set -euo pipefail\nfail() {{ echo \"$1\" >&2; exit 1; }}\nrole=app authorized=$state/key\n{block}"
            );
            let mut bash = std::process::Command::new("bash");
            bash.env_remove("SOKMO_WEB_SERVER").env("state", &state);
            if let Some(name) = asked {
                bash.env("SOKMO_WEB_SERVER", name);
            }
            let output = bash.args(["-c", &program]).output().unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            match result {
                Ok(contents) => {
                    assert!(output.status.success(), "{asked:?} {recorded:?}: {error}");
                    assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), contents);
                }
                Err(reason) => {
                    assert!(
                        !output.status.success() && error.contains(reason),
                        "{asked:?} {recorded:?}: {error}"
                    );
                    assert_eq!(file.exists(), recorded.is_some());
                }
            }
        }
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn only_a_server_with_another_web_server_gets_its_name() {
        let target = ServerTarget {
            web_server: WebServer::Nginx,
            ..server("root")
        };
        let has_name = |target: &ServerTarget, role| {
            let plan = ProvisionPlan::for_role(target, scripts(), &[], role).unwrap();
            plan.commands()[0].script.contains(" SOKMO_WEB_SERVER='nginx' bash -c ")
        };
        for role in [ProvisionRole::AppDatabase, ProvisionRole::App, ProvisionRole::Database] {
            assert_eq!(has_name(&target, role), role.has_sites());
            assert!(!has_name(&server("root"), role));
        }

        let agent =
            |web_server| crate::agent::bootstrap("ssh-ed25519 AAAA", "", ProvisionRole::App, web_server, None).script;
        assert!(agent(WebServer::Nginx).contains(" SOKMO_SERVER_ROLE='app' SOKMO_WEB_SERVER='nginx' bash -c "));
        assert!(agent(WebServer::Caddy).contains(" SOKMO_SERVER_ROLE='app' bash -c "));
    }

    #[test]
    fn loads_scripts_by_number_from_a_directory() {
        let dir = std::env::temp_dir().join(format!("sokmo-engine-provision-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["connect", "packages", "user", "ssh", "pg", "ufw", "caddy", "agent"]
            .iter()
            .enumerate()
        {
            std::fs::write(dir.join(format!("{:02}-{name}.sh", i + 1)), format!("echo {name}\n")).unwrap();
        }
        std::fs::write(dir.join("README.md"), "not a script").unwrap();
        let loaded = ProvisionScripts::from_dir(&dir, WebServer::Caddy).unwrap();
        assert_eq!(loaded.scripts()[4].name, "05-pg.sh");
        assert_eq!(loaded.scripts()[4].contents, "echo pg\n");

        std::fs::write(dir.join("05-postgres.sh"), "echo again").unwrap();
        assert!(matches!(
            ProvisionScripts::from_dir(&dir, WebServer::Caddy),
            Err(ScriptsError::Duplicate { .. })
        ));
        std::fs::remove_file(dir.join("05-postgres.sh")).unwrap();
        std::fs::remove_file(dir.join("07-caddy.sh")).unwrap();
        let missing = ProvisionScripts::from_dir(&dir, WebServer::Caddy).unwrap_err();
        assert!(missing.to_string().contains("07-"), "{missing}");
        let _ = std::fs::remove_dir_all(&dir);

        let mut bad = scripts().scripts().to_vec();
        bad.swap(0, 1);
        assert!(matches!(ProvisionScripts::new(bad), Err(ScriptsError::Name(_))));
        let mut empty = scripts().scripts().to_vec();
        empty[3].contents = "  \n".into();
        assert!(matches!(ProvisionScripts::new(empty), Err(ScriptsError::Content(_))));
    }

    fn boot(now: &str, before: &str, state: &str) -> FakeResponse {
        FakeResponse::ok().stdout(format!("sokmo:boot {now} {before} {state}"))
    }

    /// A plan whose step 2 restarts the server, and what it answers from then on.
    fn restarting() -> (ProvisionPlan, FakeRunner) {
        let runner = FakeRunner::new();
        // The connection ended with the server.
        runner.on_key(
            "provision.packages",
            FakeResponse::exit(255)
                .stdout("[ok] Packages ready")
                .stdout("sokmo:restarting old"),
        );
        (ProvisionPlan::new(&server("root"), scripts(), &[]).unwrap(), runner)
    }

    fn output(events: &[StepEvent]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                StepEvent::Output { line, .. } => Some(format!("{}\n", line.text)),
                _ => None,
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_server_restarts_once_inside_step_two() {
        let (plan, runner) = restarting();
        let asked = std::sync::atomic::AtomicU32::new(0);
        runner.on(
            move |command| {
                command.key == "provision.boot" && asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 2
            },
            FakeResponse::exit(255).stderr("Connection refused"),
        );
        runner.on_key("provision.boot", boot("new", "old", "running"));
        let mut events = Vec::new();
        let outcome = run_provision(&plan, &runner, &mut |event| events.push(event), 0).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
        assert_eq!(
            runner.keys()[..6],
            [
                "provision.connect",
                "provision.packages",
                "provision.boot",
                "provision.boot",
                "provision.boot",
                "provision.sokmo_user",
            ]
        );
        assert_eq!(statuses(&events), [StepStatus::Ok; 7]);
        let restarts = events
            .iter()
            .filter(|event| matches!(event, StepEvent::Restarting { position: 2 }));
        assert_eq!(restarts.count(), 1);
        let shown = output(&events);
        assert!(shown.contains("[ok] The server is back after 10 seconds"), "{shown}");
        assert!(!shown.contains("refused") && !shown.contains("sokmo:"), "{shown}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_stays_away_stops_the_setup_after_ten_minutes() {
        for (answer, says) in [
            (FakeResponse::exit(255), "has not answered for 10 minutes"),
            (boot("old", "old", "running"), "still runs as before after 10 minutes"),
        ] {
            let (plan, runner) = restarting();
            runner.on_key("provision.boot", answer);
            let mut events = Vec::new();
            let started = Instant::now();
            let outcome = run_provision(&plan, &runner, &mut |event| events.push(event), 0).await;
            assert_eq!(started.elapsed().as_secs(), 600);
            let ProvisionOutcome::Failed { position, step, reason } = outcome else {
                panic!("{outcome:?}");
            };
            assert_eq!((position, step), (2, "packages"));
            assert!(reason.contains(says) && reason.contains("Retry"), "{reason}");
            assert_eq!(
                statuses(&events)[..3],
                [StepStatus::Ok, StepStatus::Failed, StepStatus::Skipped]
            );
            assert!(!runner.keys().contains(&"provision.sokmo_user".to_owned()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_after_the_restart_only_waits() {
        for (now, before, state, says) in [
            ("new", "old", "running", "[ok] The server is back"),
            ("old", "old", "running", "[warn] The server did not restart."),
        ] {
            let (plan, runner) = restarting();
            runner.on_key("provision.boot", boot(now, before, state));
            let mut events = Vec::new();
            let plan = plan.after_restart();
            let outcome = run_provision(&plan, &runner, &mut |event| events.push(event), 1).await;
            assert_eq!(outcome, ProvisionOutcome::Succeeded);
            assert_eq!(runner.keys()[..2], ["provision.boot", "provision.sokmo_user"]);
            let shown = output(&events);
            assert!(shown.contains(says), "{shown}");
        }

        // A machine that is about to go down is not back yet.
        let (plan, runner) = restarting();
        runner.on_key("provision.boot", boot("old", "old", "stopping"));
        let outcome = run_provision(&plan.after_restart(), &runner, &mut |_| {}, 1).await;
        assert!(matches!(outcome, ProvisionOutcome::Failed { position: 2, .. }));

        // Step 2 is done, so nothing waits.
        let (plan, runner) = restarting();
        run_provision(&plan.after_restart(), &runner, &mut |_| {}, 2).await;
        assert_eq!(runner.keys()[0], "provision.sokmo_user");
    }

    #[tokio::test(start_paused = true)]
    async fn a_machine_that_never_restarted_gets_its_packages() {
        let runner = FakeRunner::new();
        runner.on_key("provision.boot", boot("other", "-", "running"));
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[])
            .unwrap()
            .after_restart();
        let mut events = Vec::new();
        let outcome = run_provision(&plan, &runner, &mut |event| events.push(event), 1).await;
        assert_eq!(outcome, ProvisionOutcome::Succeeded);
        let started = |event: &&StepEvent| matches!(event, StepEvent::Started { position: 2, .. });
        assert_eq!(events.iter().filter(started).count(), 1);
        assert_eq!(statuses(&events)[..2], [StepStatus::Skipped, StepStatus::Ok]);
        assert_eq!(
            runner.keys()[..3],
            ["provision.boot", "provision.packages", "provision.sokmo_user"]
        );
    }

    /// Takes 5 seconds for the first look, 30 for the access check and 60 for the packages.
    struct Slow(FakeRunner);

    #[async_trait::async_trait]
    impl Runner for Slow {
        async fn run(
            &self,
            command: &RemoteCommand,
        ) -> Result<crate::runner::RunningCommand, crate::error::RunnerError> {
            let seconds = match command.key.as_str() {
                "provision.boot" => 5,
                "provision.connect" => 30,
                "provision.packages" => 60,
                _ => 0,
            };
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            self.0.run(command).await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_access_check_does_not_count_for_the_packages_too() {
        let runner = FakeRunner::new();
        runner.on_key("provision.boot", boot("other", "-", "running"));
        runner.on_key("provision.connect", FakeResponse::ok().stdout("sokmo:root-key owner"));
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[])
            .unwrap()
            .after_restart()
            .require_owner_key(vec!["owner".into()], Some("panel"));
        let mut took = Vec::new();
        let mut observer = |event| {
            if let StepEvent::Finished { position, duration, .. } = event {
                took.push((position, duration.as_secs()));
            }
        };
        run_provision(&plan, &Slow(runner), &mut observer, 1).await;
        assert_eq!(took[..2], [(1, 30), (2, 65)]);
    }

    #[tokio::test(start_paused = true)]
    async fn packages_do_not_look_busy_after_a_failed_access_check() {
        let runner = FakeRunner::new();
        runner.on_key("provision.boot", boot("other", "-", "running"));
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[])
            .unwrap()
            .after_restart()
            .require_owner_key(vec!["owner".into()], Some("panel"));
        let mut events = Vec::new();
        let outcome = run_provision(&plan, &runner, &mut |event| events.push(event), 1).await;
        assert!(matches!(outcome, ProvisionOutcome::Failed { position: 1, .. }));
        assert_eq!(statuses(&events), [StepStatus::Failed, StepStatus::Skipped]);
    }

    #[tokio::test]
    async fn a_failed_step_two_without_a_restart_stays_a_failure() {
        let runner = FakeRunner::new();
        runner.on_key("provision.packages", FakeResponse::exit(1).stderr("no space left"));
        let plan = ProvisionPlan::new(&server("root"), scripts(), &[]).unwrap();
        let outcome = run_provision(&plan, &runner, &mut |_| {}, 0).await;
        assert!(matches!(outcome, ProvisionOutcome::Failed { position: 2, .. }));
        assert!(!runner.keys().contains(&"provision.boot".to_owned()));
    }

    /// A new server installs its own updates first, and apt refuses everybody else meanwhile.
    #[cfg(unix)]
    #[test]
    fn step_two_waits_for_the_first_start_of_the_server_before_apt() {
        let script = include_str!("../../../ops/provision/02-packages.sh");
        let (_, part) = script.split_once("# A fresh droplet runs cloud-init").unwrap();
        let (part, _) = part.split_once("\n# The programs of a database").unwrap();
        let run = |has: &str, ends: &str| {
            let output = std::process::Command::new("bash")
                .env("HAS", has)
                .env("ENDS", ends)
                .args([
                    "-c",
                    &format!(
                        r#"set -Eeuo pipefail
exec 3>&1
info() {{ :; }}; warn() {{ echo "[warn] $*"; }}
command() {{ [[ "$*" == "-v $HAS" ]]; }}
timeout() {{ echo "$*" >&3; return "$ENDS"; }}
wait_for_apt() {{ echo wait_for_apt; }}; recover_dpkg() {{ echo recover_dpkg; }}; apt_update() {{ echo apt_update; }}
#{part}"#
                    ),
                ])
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap()
        };
        let (waits, apt) = (
            "600 cloud-init status --wait\n",
            "wait_for_apt\nrecover_dpkg\napt_update\n",
        );
        assert_eq!(run("cloud-init", "0"), format!("{waits}{apt}"));
        // 2 is a finish with complaints, and 124 the end of the ten minutes.
        for ends in ["2", "124"] {
            let warned = "[warn] cloud-init did not report a clean finish; continuing.\n";
            assert_eq!(run("cloud-init", ends), format!("{waits}{warned}{apt}"));
        }
        assert_eq!(run("", "0"), apt);
    }

    /// The end of the real step 2, on a machine made of files in a folder.
    #[test]
    fn step_two_restarts_only_a_machine_that_nobody_used() {
        const SCRIPT: &str = include_str!("../../../ops/provision/02-packages.sh");
        let rest = SCRIPT.split("# BEGIN NEW SERVER").nth(1).unwrap();
        let root = std::env::temp_dir().join(format!("sokmo-engine-new-server-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = |name: &str, before: &str| {
            let dir = root.join(name);
            let at = dir.to_str().unwrap();
            let script = ["/var/", "/proc/"].iter().fold(rest.to_owned(), |script, from| {
                script.replace(from, &format!("{at}{from}"))
            });
            let setup = format!(
                r#"set -Eeuo pipefail
info() {{ echo "[info] $*"; }}
ok() {{ echo "[ok] $*"; }}
warn() {{ echo "[warn] $*"; }}
id() {{ return 1; }}
dpkg-query() {{ printf 'not-installed\n'; return 1; }}
wait_for_apt() {{ apt_busy=; }}
sync() {{ :; }}
systemd-run() {{ echo "ran $*"; }}
mkdir -p {at}/var/run {at}/var/lib/cloud/instances/i-1/sem {at}/var/spool/cron/crontabs
mkdir -p {at}/proc/self {at}/proc/sys/kernel/random {at}/proc/10 {at}/proc/20
echo boot-1 >{at}/proc/sys/kernel/random/boot_id
echo 0::/user.slice/user-0.slice/session-2.scope | tee {at}/proc/self/cgroup >{at}/proc/10/cgroup
echo apt-get >{at}/proc/10/comm
echo 0::/user.slice/user-0.slice/session-1.scope >{at}/proc/20/cgroup
echo bash >{at}/proc/20/comm
touch {at}/var/run/reboot-required {at}/var/lib/cloud/instances/i-1/sem/config_ssh
touch -t 202601010000 {at}/var/lib/cloud/instances/i-1/sem/agent_of_the_provider
SOKMO_RESTART_NEW_SERVER=1
{before}
"#
            );
            let result = std::process::Command::new("bash")
                .arg("-c")
                .arg(setup.replace("{at}", at) + &script)
                .env("AT", at)
                .output()
                .unwrap();
            let shown = String::from_utf8(result.stdout).unwrap();
            assert!(
                result.status.success(),
                "{name}: {shown}{}",
                String::from_utf8_lossy(&result.stderr)
            );
            shown
        };

        let first = run("new", "");
        assert!(
            first.contains("ran --quiet --collect --no-block /bin/sh -c sleep 3; systemctl reboot"),
            "{first}"
        );
        assert!(first.ends_with("sokmo:restarting boot-1\n"), "{first}");
        assert!(!first.contains("[warn]"), "{first}");
        // The same machine again: once is enough.
        let again = run("new", "");
        assert!(!again.contains("ran ") && again.contains("[warn]"), "{again}");

        for (name, before) in [
            ("not asked", "SOKMO_RESTART_NEW_SERVER="),
            ("in Sokmo before", "id() { echo 1001; }"),
            ("a copy of a used server", "mkdir $AT/var/lib/cloud/instances/i-0"),
            ("no cloud-init", "rm -r $AT/var/lib/cloud"),
            (
                "an empty first start",
                "rm $AT/var/lib/cloud/instances/i-1/sem/config_ssh",
            ),
            (
                "two days old",
                "touch -t 202601010000 $AT/var/lib/cloud/instances/i-1/sem/config_apt",
            ),
            (
                "a stopped database",
                "dpkg-query() { printf 'not-installed\\ninstalled\\n'; return 1; }",
            ),
            ("a job in cron", "touch $AT/var/spool/cron/crontabs/root"),
            ("an import in tmux", "echo mysql >$AT/proc/20/comm"),
            ("apt still busy", "wait_for_apt() { apt_busy=apt-daily.service; }"),
            ("no systemd-run", "systemd-run() { return 1; }"),
        ] {
            let folder = name.replace(' ', "-");
            let shown = run(&folder, before);
            assert!(!shown.contains("ran ") && !shown.contains("sokmo:"), "{name}: {shown}");
            assert!(
                shown.contains("[warn] The updates work fully after a restart"),
                "{name}: {shown}"
            );
        }

        let quiet = run("no-flag", "rm $AT/var/run/reboot-required");
        assert_eq!(quiet, "[ok] Packages ready\n");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_server_tells_its_boot_and_the_one_that_ended() {
        let root = std::env::temp_dir().join(format!("sokmo-engine-boot-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let ask = || {
            let script = ASK_BOOT
                .replace("/proc/sys/kernel/random/boot_id", "$AT/now")
                .replace("/var/lib/sokmo-setup-restart", "$AT/before");
            let result = std::process::Command::new("bash")
                .arg("-c")
                .arg(format!("systemctl() {{ echo degraded; return 1; }}\n{script}"))
                .env("AT", &root)
                .output()
                .unwrap();
            (result.status.success(), String::from_utf8(result.stdout).unwrap())
        };
        assert!(!ask().0);
        std::fs::write(root.join("now"), "b\n").unwrap();
        assert_eq!(ask(), (true, "sokmo:boot b - degraded\n".to_owned()));
        std::fs::write(root.join("before"), "a\n").unwrap();
        assert_eq!(ask(), (true, "sokmo:boot b a degraded\n".to_owned()));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
