//! Remote commands the engine has no plan for: the site's database, reading `APP_KEY`
//! back, the units' state, their journals and restarts.
//!
//! Every value placed in a script is validated first and then quoted with the engine's
//! [`quote`](sokmo_engine::shell::quote). Secrets travel on standard input, never in the script,
//! so they stay out of process lists.

use std::time::Duration;

use sokmo_engine::agent::{HELPER, ServerLog, SiteDatabaseRequest, follow};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::shell::quote;
use sokmo_engine::{OutputLine, OutputRoom, OutputStream, RemoteCommand, Runner, RunnerError, SiteTarget};

use crate::models::DaemonKind;

/// What a command printed, and whether it exited with 0.
pub struct Captured {
    pub succeeded: bool,
    pub lines: Vec<String>,
    pub exit: String,
    /// ssh ended itself, not the command: it could not connect, or the connection broke.
    pub disconnected: bool,
    /// The time was over on the server. What it began there can go on.
    pub timed_out: bool,
}

impl Captured {
    /// The last line printed, for error messages.
    pub fn last_line(&self) -> &str {
        self.lines
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(String::as_str)
            .unwrap_or_default()
    }
}

/// The answer about 400 sites has less than 1 MB.
const CAPTURE_ROOM: OutputRoom = OutputRoom::new(50_000, 8 * 1024 * 1024);

/// Runs a command and collects its output (standard output and standard error, in order).
pub async fn capture(runner: &dyn Runner, command: &RemoteCommand) -> laravel::Result<Captured> {
    capture_output(runner, command, false).await
}

/// Successful data responses must not include diagnostics from SSH or OpenSSL, and must be whole.
pub async fn capture_data(runner: &dyn Runner, command: &RemoteCommand) -> laravel::Result<Captured> {
    capture_output(runner, command, true).await
}

async fn capture_output(runner: &dyn Runner, command: &RemoteCommand, data: bool) -> laravel::Result<Captured> {
    let mut running = runner.run(command).await?;
    let mut lines = Vec::new();
    let mut room = CAPTURE_ROOM;
    while let Some(line) = running.next_line().await {
        if !room.take(&line) {
            return Err(laravel::Error::msg("The answer of the server was too long."));
        }
        lines.push(line);
    }
    let exit = running.wait().await?;
    let answer = |line: &OutputLine| line.stream == OutputStream::Stdout;
    if data && exit.success() && lines.iter().any(|line| answer(line) && line.cut) {
        return Err(laravel::Error::msg("The answer of the server was too long."));
    }

    Ok(Captured {
        succeeded: exit.success(),
        lines: lines
            .into_iter()
            .filter(|line| !data || !exit.success() || answer(line))
            .map(|line| line.text)
            .collect(),
        exit: exit.describe(),
        // 255 is ssh's own error. Without a code, a signal ended ssh, and the server goes on.
        disconnected: matches!(exit.code, None | Some(255)),
        timed_out: exit.code == Some(124),
    })
}

/// Whether this error came before the command could run. After any other one, nobody knows what the server did.
pub fn never_ran(error: &laravel::Error) -> bool {
    matches!(
        error.downcast_ref::<RunnerError>(),
        Some(
            RunnerError::Refused(_)
                | RunnerError::Spawn { .. }
                | RunnerError::Invalid(_)
                | RunnerError::HostKeyMismatch { .. }
        )
    )
}

pub async fn require(connection: &super::remote::Connection, command: &RemoteCommand) -> laravel::Result<Captured> {
    let result = capture(&*connection.runner, command).await?;
    if !result.succeeded {
        return Err(laravel::Error::msg(format!(
            "{} failed ({}): {}",
            command.display,
            result.exit,
            result.last_line()
        )));
    }
    Ok(result)
}

/// The part of the first setup script that the connect script and single questions use too.
pub fn connect_checks() -> &'static str {
    let (_, checks) = include_str!("../../ops/provision/01-connect.sh")
        .split_once("# BEGIN CONNECT CHECKS\n")
        .expect("missing connect checks");
    let (checks, _) = checks
        .split_once("# END CONNECT CHECKS")
        .expect("unterminated connect checks");
    checks
}

/// Does nothing. An answer shows that the panel can sign in.
pub fn sign_in() -> RemoteCommand {
    RemoteCommand {
        key: "server.sign_in".into(),
        display: "sign in".into(),
        stdin: None,
        timeout: Duration::from_secs(15),
        script: "true\n".into(),
    }
}

/// Which keys signed in on the server lately, one on a line.
pub fn signed_in_keys() -> RemoteCommand {
    RemoteCommand {
        key: "server.signed_in_keys".into(),
        display: "see which SSH keys signed in".into(),
        stdin: None,
        timeout: Duration::from_secs(30),
        script: format!("{}\nsigned_in_keys\n", connect_checks()),
    }
}

pub fn add_root_key(key: &crate::models::ParsedKey) -> RemoteCommand {
    let body = key.line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    RemoteCommand {
        key: "server.root_key.add".into(),
        display: "add and verify a root SSH key".into(),
        stdin: Some(format!("{body} sokmo:{}\n", key.fingerprint).into_bytes()),
        timeout: Duration::from_secs(30),
        script: r#"set -eu
umask 077
dir=/root/.ssh
file=$dir/authorized_keys
[ ! -L "$dir" ] && [ ! -L "$file" ] || exit 1
mkdir -p "$dir"
[ ! -e "$file" ] || [ -f "$file" ] || exit 1
: >> "$file"
chown root:root "$dir" "$file"
chmod 700 "$dir"
chmod 600 "$file"
read -r kind blob tag
# Never turn a restricted grant into unrestricted root access.
if ! awk -v kind="$kind" -v blob="$blob" '
    /^[[:space:]]*#/ {next}
    {for (i=2; i<=NF; i++) if ($(i-1)==kind && $i==blob) found=1}
    END {exit !found}' "$file"; then
    if [ -n "$(tail -c 1 "$file")" ]; then printf '\n' >> "$file"; fi
    printf '%s %s %s\n' "$kind" "$blob" "$tag" >> "$file"
fi
awk -v kind="$kind" -v blob="$blob" '$1==kind && $2==blob {print $1, $2}' "$file" |
    ssh-keygen -lf - -E sha256 2>/dev/null | awk '{print $2}'
"#
        .into(),
    }
}

/// Takes one key off root, and leaves every other line as it is.
pub fn remove_root_key(key: &crate::models::ParsedKey) -> RemoteCommand {
    let body = key.line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    RemoteCommand {
        key: "server.root_key.remove".into(),
        display: "take Sokmo's SSH key off root".into(),
        stdin: Some(format!("{body}\n").into_bytes()),
        timeout: Duration::from_secs(30),
        script: r#"set -eu
umask 077
file=/root/.ssh/authorized_keys
[ -f "$file" ] && [ ! -L "$file" ] && [ ! -L /root/.ssh ] || exit 1
read -r kind blob
new=$(mktemp /root/.ssh/authorized_keys.XXXXXXXX)
trap 'rm -f "$new"' EXIT
awk -v kind="$kind" -v blob="$blob" '!($1==kind && $2==blob)' "$file" > "$new"
chown --reference="$file" "$new"
chmod --reference="$file" "$new"
mv -f "$new" "$file"
"#
        .into(),
    }
}

fn database_request(kind: DatabaseKind, password: &str) -> laravel::Result<Vec<u8>> {
    let password = password.to_owned();
    Ok(serde_json::to_vec(&SiteDatabaseRequest { password, kind })?)
}

pub fn agent_database(id: u64, kind: DatabaseKind, password: &str) -> laravel::Result<RemoteCommand> {
    Ok(RemoteCommand {
        key: "site.database".into(),
        script: format!("{HELPER} db create {id}"),
        display: format!("create database for site {id}"),
        stdin: Some(database_request(kind, password)?),
        timeout: Duration::from_secs(60),
    })
}

pub use sokmo_engine::database::{database_name, is_identifier};

/// Creates the role and database `name` (the role owns the database) and sets the role's password,
/// as the `postgres` superuser. The role carries `owner` in its comment, so a second run for the same
/// site carries on where the first stopped, while a role or database of that name that Sokmo did not
/// make for this site stops the setup instead of being taken over.
pub fn create_database(name: &str, password: &str, owner: &str) -> laravel::Result<RemoteCommand> {
    let sql = sokmo_engine::database::database_sql(name, password, owner).map_err(laravel::Error::msg)?;
    Ok(RemoteCommand {
        key: "site.database".to_owned(),
        script: "set -eu\ncd /\nexec runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 -d postgres\n".to_owned(),
        display: format!("create the PostgreSQL role and database {name}"),
        stdin: Some(sql.into_bytes()),
        timeout: Duration::from_secs(60),
    })
}

/// Prints where `current` leads, and then for each part of the app that runs the folder it was started
/// from: `web /home/shop/shop/releases/abc1234`, or `web ?` when that could not be read. A PHP site's web pages follow the link by themselves.
/// It fails while another command can still change the answer: one goes on after its connection broke.
pub fn read_current(site: &SiteTarget, agent: bool) -> RemoteCommand {
    let web = site.php.is_none().then(|| ("web", site.web_unit()));
    let workers = site.worker_units().into_iter().map(|unit| ("worker", unit));
    let running: String = web
        .into_iter()
        .chain(workers)
        .map(|(part, unit)| format!("runs {part} {}\n", quote(&unit)))
        .collect();
    let body = format!(
        "set -eu
cd {}
if [ -d releases ]; then
    exec 9< releases
    flock -s -n 9
    {}
fi
if [ -L current ]; then
    test -f current/.sokmo-release
    target=$(readlink -- current)
    printf '%s\\n' \"${{target##*/}}\" | cmp -s - current/.sokmo-release
    printf '%s\\n' \"$target\"
elif [ ! -e current ]; then
    echo absent
else
    exit 1
fi
runs() {{
    pid=$(systemctl show -p MainPID --value -- \"$2\" 2>/dev/null) || pid='?'
    case $pid in
    0) return 0 ;;
    '' | *[!0-9]*) folder='?' ;;
    *) folder=$(readlink -- \"/proc/$pid/cwd\" 2>/dev/null) || folder='?' ;;
    esac
    printf '%s %s\\n' \"$1\" \"$folder\"
}}
{running}",
        quote(&site.base_dir),
        sokmo_engine::deploy::live_rests(site),
    );
    RemoteCommand {
        key: "site.current".into(),
        script: format!(
            "set -eu\nexec {} -c {}\n",
            sokmo_engine::deploy::as_user_prefix(!agent, &site.user),
            quote(&body)
        ),
        display: "read the current release".into(),
        stdin: None,
        timeout: Duration::from_secs(5),
    }
}

/// Prints the `APP_KEY=` line of the site's `shared/.env`, if it has one. Its output is a secret:
/// read it, never log it. It reads as the site's user, never as root: the site owns the file, so
/// it could be a link to a file only root may read.
pub fn read_app_key(site: &SiteTarget, agent: bool) -> RemoteCommand {
    let body = format!(
        // grep exits 1 for no match, which is fine, and 2 when it cannot read the file, which must
        // fail the command: the caller would otherwise save a new .env without the server's key.
        "set -eu\nf={}/shared/.env\n[ ! -L \"$f\" ] || exit 3\nif [ -f \"$f\" ]; then\n  line=$(grep -E '^APP_KEY=' \"$f\" || [ $? -eq 1 ])\n  printf '%s\\n' \"$line\" | tail -n 1\nfi\n",
        quote(&site.base_dir)
    );
    RemoteCommand {
        key: "site.app_key".to_owned(),
        script: format!(
            "set -eu\nexec {} -c {}\n",
            sokmo_engine::deploy::as_user_prefix(!agent, &site.user),
            quote(&body)
        ),
        display: "read APP_KEY from shared/.env (not shown)".to_owned(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// `systemctl restart` for the web unit or every worker instance, then one state line: `active`
/// when all of them are, otherwise the first other state.
pub fn restart_unit(site: &SiteTarget, kind: DaemonKind, agent: bool) -> laravel::Result<RemoteCommand> {
    let units = units(site, kind)?;
    if agent {
        let group = if kind == DaemonKind::Web { "web" } else { "workers" };
        let id = site.id;
        return Ok(RemoteCommand {
            key: "site.restart".into(),
            script: format!(
                "set -eu\n{HELPER} unit {id} restart {group}\nstates=$({HELPER} unit {id} is-active {group})\nstate=active\nfor now in $states; do if [ \"$now\" != active ]; then state=$now; break; fi; done\necho \"$state\""
            ),
            display: format!("restart {group}"),
            stdin: None,
            timeout: sokmo_engine::UNIT_RESTART_TIMEOUT,
        });
    }
    let quoted = units.iter().map(|unit| quote(unit)).collect::<Vec<_>>().join(" ");
    Ok(RemoteCommand {
        key: "site.restart".to_owned(),
        script: format!(
            "set -eu\nsystemctl restart {quoted}\nstate=active\nfor unit in {quoted}; do\n  \
             now=$(systemctl is-active \"$unit\" || true)\n  \
             if [ \"$state\" = active ] && [ \"$now\" != active ]; then state=$now; fi\ndone\necho \"$state\"\n"
        ),
        display: format!("systemctl restart {}", units.join(" ")),
        stdin: None,
        timeout: sokmo_engine::UNIT_RESTART_TIMEOUT,
    })
}

pub fn restart_environment(site: &SiteTarget, agent: bool) -> RemoteCommand {
    if agent {
        return sokmo_engine::agent::restart_environment(site);
    }
    let mut units = site.app_units();
    units.push(site.scheduler_timer());
    let script = format!(
        "systemctl restart {}",
        units.iter().map(|unit| quote(unit)).collect::<Vec<_>>().join(" ")
    );
    RemoteCommand {
        key: "site.restart".into(),
        script,
        display: "Restart web, workers and scheduler timer".into(),
        stdin: None,
        timeout: sokmo_engine::UNIT_RESTART_TIMEOUT,
    }
}

/// Lets a Laravel PHP site keep the `.env` that was just written, while its web pages go on with the old
/// one until the next reload. Other sites read it when they start.
pub fn cache_environment(site: &SiteTarget) -> Option<RemoteCommand> {
    site.php.map(|_| RemoteCommand {
        key: "site.optimize".into(),
        script: optimize(site),
        display: "Cache the configuration".into(),
        stdin: None,
        timeout: Duration::from_secs(120),
    })
}

fn optimize(site: &SiteTarget) -> String {
    use sokmo_engine::agent::{CURRENT, release_task};
    use sokmo_engine::laravel_php::ReleaseTask;
    release_task(site.id, CURRENT, ReleaseTask::Optimize)
}

/// PostgreSQL has the password, so nothing before this has to happen again.
pub const PASSWORD_SET: &str = "sokmo:password-set";
pub const APP_RESTARTED: &str = "sokmo:app-restarted";
pub const APP_NOT_RESTARTED: &str = "sokmo:app-not-restarted";

/// Sets the password of the site's database and restarts the app, which has it in its `.env`. One
/// command, because in between the running app cannot open a connection. `password` is `None` when the
/// database is on another server and has it already.
pub fn use_database_password(
    site: &SiteTarget,
    kind: DatabaseKind,
    password: Option<&str>,
    cached: bool,
) -> laravel::Result<RemoteCommand> {
    let id = site.id;
    let restart = restart_or_say(site, cached);
    let set = match password {
        Some(_) => format!("{HELPER} db create {id}\necho {PASSWORD_SET} || :\n"),
        None => String::new(),
    };
    Ok(RemoteCommand {
        key: "site.database.password".into(),
        // It goes on when the panel is gone and nobody reads what it prints.
        script: format!("set -eu\ntrap '' PIPE\n{set}{restart}"),
        display: format!("set the database password of site {id} and restart it"),
        stdin: match password {
            Some(password) => Some(database_request(kind, password)?),
            None => None,
        },
        timeout: restart_timeout(cached),
    })
}

/// Brings the `.env` that was just written into use. The web pages of a PHP site only reload, and other
/// sites restart. It says [`APP_RESTARTED`] when everything of the app has the new one.
pub fn use_environment(site: &SiteTarget) -> RemoteCommand {
    RemoteCommand {
        key: "site.environment.use".into(),
        script: format!("set -eu\ntrap '' PIPE\n{}", restart_or_say(site, false)),
        display: "Cache the configuration and restart the app".into(),
        stdin: None,
        timeout: restart_timeout(false),
    }
}

fn restart_timeout(cached: bool) -> Duration {
    let caching = if cached { 0 } else { 120 };
    sokmo_engine::UNIT_RESTART_TIMEOUT + Duration::from_secs(60 + caching)
}

/// `cached` when a Laravel PHP site has the new `.env` in its cache already.
fn restart_or_say(site: &SiteTarget, cached: bool) -> String {
    let id = site.id;
    let mut steps = Vec::new();
    if site.php.is_some() {
        if !cached {
            steps.push(optimize(site));
        }
        // Web pages first: a worker may take minutes to end its job.
        steps.push(format!("{HELPER} unit {id} reload web"));
        steps.push(format!("{HELPER} unit {id} restart workers"));
    } else {
        steps.push(format!("{HELPER} unit {id} restart environment"));
    }
    let steps: Vec<_> = steps.iter().map(|step| format!("{step} </dev/null")).collect();
    let steps = steps.join(" && ");
    format!("if {steps}; then echo {APP_RESTARTED}; else echo {APP_NOT_RESTARTED}; fi\n")
}

/// The state of the web unit and every worker instance, one `systemctl is-active` line each, then
/// the state of the scheduler timer.
pub fn unit_states(site: &SiteTarget, agent: bool) -> RemoteCommand {
    let mut units = site.app_units();
    units.push(site.scheduler_timer());
    RemoteCommand {
        key: "site.status".to_owned(),
        script: if agent {
            format!("{HELPER} unit {} is-active all", site.id)
        } else {
            format!(
                "systemctl is-active {} || true\n",
                units.iter().map(|unit| quote(unit)).collect::<Vec<_>>().join(" ")
            )
        },
        display: format!("systemctl is-active {}", units.join(" ")),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// [`unit_states`] of several sites at once, as blocks of `Id` and `ActiveState`.
pub fn all_unit_states<'a>(sites: impl Iterator<Item = &'a SiteTarget>) -> RemoteCommand {
    let units = sites
        .flat_map(|site| site.app_units().into_iter().chain([site.scheduler_timer()]))
        .map(|unit| quote(&unit))
        .collect::<Vec<_>>()
        .join(" ");
    RemoteCommand {
        key: "site.units".into(),
        script: format!("systemctl show --property=Id,ActiveState -- {units}\n"),
        display: "Check the units of the sites".into(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

pub fn schedulers(sites: &[SiteTarget]) -> RemoteCommand {
    let units = sites
        .iter()
        .flat_map(|site| [site.scheduler_unit(), site.scheduler_timer()])
        .map(|unit| quote(&unit))
        .collect::<Vec<_>>()
        .join(" ");
    RemoteCommand {
        key: "site.schedulers".into(),
        script: format!(
            "date +%s && systemctl show --timestamp=unix --all \
             --property=Id,LoadState,ActiveState,ActiveEnterTimestamp,Result,ExecMainStartTimestamp,ExecMainStatus -- {units}\n"
        ),
        display: "Check site schedulers".into(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

fn journal_source(kind: DaemonKind) -> &'static str {
    match kind {
        DaemonKind::Web => "web",
        DaemonKind::Worker => "worker",
        DaemonKind::Scheduler => "scheduler",
    }
}

pub fn journal_entries(
    site: &SiteTarget,
    kind: DaemonKind,
    lines: u32,
    since: Option<&str>,
    agent: bool,
) -> RemoteCommand {
    let source = journal_source(kind);
    let script = if agent {
        let cursor = since.map(|s| format!(" {}", quote(s))).unwrap_or_default();
        format!("{HELPER} journal {} {source} {lines} json{cursor}", site.id)
    } else {
        let unit = match kind {
            DaemonKind::Web => site.web_unit(),
            DaemonKind::Worker => site.worker_units()[0].clone(),
            DaemonKind::Scheduler => site.scheduler_unit(),
        };
        // All workers have one tag, also those with a number that the site does not have any more.
        let workers: String = match kind {
            DaemonKind::Worker => site
                .worker_units()
                .iter()
                .map(|unit| format!(" {}", quote(&format!("_SYSTEMD_UNIT={unit}"))))
                .collect(),
            DaemonKind::Web | DaemonKind::Scheduler => String::new(),
        };
        let cursor = since
            .map(|s| format!(" --after-cursor {}", quote(s)))
            .unwrap_or_default();
        format!(
            r#"uid=$(id -u {}) || exit 1
if [ "$(systemctl show --property=LoadState --value {})" = not-found ]; then echo not-found; fi
exec journalctl --no-pager -o json -n {lines} --quiet --output-fields=MESSAGE,_SYSTEMD_UNIT{cursor} "_UID=$uid" -t {}{workers}
"#,
            quote(&site.user),
            quote(&unit),
            quote(&kind.journal_tag(site.slug()))
        )
    };
    RemoteCommand {
        key: "site.journal".to_owned(),
        script,
        display: format!("journalctl {source} -n {lines}"),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// Follows a site's log. Start it with [`Runner::follow`](sokmo_engine::Runner::follow): it ends with its input.
pub fn follow_journal(site: &SiteTarget, kind: DaemonKind, lines: u32, after: Option<&str>) -> RemoteCommand {
    let source = journal_source(kind);
    let cursor = after.map(|cursor| format!(" {}", quote(cursor))).unwrap_or_default();
    RemoteCommand {
        key: "site.journal.follow".to_owned(),
        script: format!("{HELPER} journal {} {source} {lines} follow{cursor}", site.id),
        display: format!("journalctl {source} --follow"),
        stdin: None,
        // The agent ends first.
        timeout: follow::LONGEST + Duration::from_secs(60),
    }
}

/// The newest entries of a log of the server itself.
pub fn server_log(log: ServerLog, lines: u32) -> RemoteCommand {
    let log = log.as_str();
    RemoteCommand {
        key: "server.log".to_owned(),
        script: format!("{HELPER} log {log} {lines} json"),
        display: format!("journalctl {log} -n {lines}"),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// Follows a log of the server itself, like [`follow_journal`].
pub fn follow_server_log(log: ServerLog, lines: u32, after: Option<&str>) -> RemoteCommand {
    let log = log.as_str();
    let cursor = after.map(|cursor| format!(" {}", quote(cursor))).unwrap_or_default();
    RemoteCommand {
        key: "server.log.follow".to_owned(),
        script: format!("{HELPER} log {log} {lines} follow{cursor}"),
        display: format!("journalctl {log} --follow"),
        stdin: None,
        timeout: follow::LONGEST + Duration::from_secs(60),
    }
}

fn units(site: &SiteTarget, kind: DaemonKind) -> laravel::Result<Vec<String>> {
    match kind {
        DaemonKind::Web => Ok(vec![site.web_unit()]),
        DaemonKind::Worker => Ok(site.worker_units()),
        DaemonKind::Scheduler => Err(laravel::Error::msg(
            "The systemd timer runs the scheduler every minute. It picks up the current release automatically.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_key_command_appends_one_plain_line_and_verifies_the_file() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        let dir = tempfile::tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        let file = ssh.join("authorized_keys");
        let body = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv";
        let key = crate::models::parse_public_key(&format!("{body} old-comment")).unwrap();
        let command = add_root_key(&key);
        let script = command
            .script
            .replace("dir=/root/.ssh", "dir=.ssh")
            .replace("chown root:root", ":");
        let run = || {
            let mut child = Command::new("sh")
                .args(["-c", &script])
                .current_dir(dir.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(command.stdin.as_ref().unwrap())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        };
        let expected = format!("{body} sokmo:{}\n", key.fingerprint);
        assert_eq!(run(), key.fingerprint);
        assert_eq!(run(), key.fingerprint);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
        assert_eq!(ssh.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);

        for existing in [format!("{body} other-comment"), format!("from=\"localhost\" {body}")] {
            std::fs::write(&file, &existing).unwrap();
            assert_eq!(run() == key.fingerprint, existing.starts_with(body));
            assert_eq!(std::fs::read_to_string(&file).unwrap(), existing);
        }
        std::fs::write(&file, "# no final newline").unwrap();
        assert_eq!(run(), key.fingerprint);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("# no final newline\n{expected}")
        );
    }

    #[test]
    fn database_names_are_safe_identifiers() {
        assert_eq!(database_name(12), "site_12");
        let sql = String::from_utf8(
            create_database("site_12", "Pw123abc", "0193f2a1-7c4d")
                .unwrap()
                .stdin
                .unwrap(),
        )
        .unwrap();
        assert!(
            sql.contains("COMMENT ON ROLE %I IS %L', 'site_12', 'sokmo:0193f2a1-7c4d'"),
            "{sql}"
        );
        assert!(sql.contains("Sokmo did not make it for this site"), "{sql}");
        assert!(sql.contains("CREATE ROLE %I LOGIN CONNECTION LIMIT 31"));
        assert!(sql.contains("ALTER ROLE %I CONNECTION LIMIT 31"));
        assert!(sql.contains(")\\gexec\n"), "{sql}");
        assert!(create_database("site_12", "Pw123abc", "x'; DROP ROLE postgres; --").is_err());
        assert!(is_identifier(&database_name(u64::MAX)));
        assert!(!is_identifier("x\"; DROP"));
        assert!(create_database("bad name", "pw", "owner").is_err());
        assert!(create_database("shop", "pw'--", "owner").is_err());
    }

    #[test]
    fn the_password_travels_on_stdin_only() {
        let command = create_database("shop_example_com", "Secr3tPassw0rd", "owner").unwrap();
        assert!(!command.script.contains("Secr3tPassw0rd"));
        assert!(!command.display.contains("Secr3tPassw0rd"));
        let sql = String::from_utf8(command.stdin.unwrap()).unwrap();
        assert!(sql.contains("ALTER ROLE \"shop_example_com\" WITH LOGIN PASSWORD 'Secr3tPassw0rd';"));
    }
}

#[cfg(test)]
mod agent_tests {
    use super::*;

    #[tokio::test]
    async fn an_answer_that_was_cut_is_an_error_and_a_cut_log_line_is_not() {
        use sokmo_engine::{FakeResponse, FakeRunner};

        let mut long = FakeResponse::ok().stdout("{");
        long.output[0].cut = true;
        let runner = FakeRunner::new();
        runner.on_key("php.status", long);
        let command = sokmo_engine::php::status();
        assert!(capture(&runner, &command).await.unwrap().succeeded);
        let Err(error) = capture_data(&runner, &command).await else {
            panic!("a part of an answer was taken for all of it");
        };
        assert_eq!(error.to_string(), "The answer of the server was too long.");
    }

    #[tokio::test]
    async fn an_answer_without_an_end_is_not_kept() {
        use sokmo_engine::{FakeResponse, FakeRunner};

        let command = sokmo_engine::php::status();
        for (lines, fits) in [(49_999, true), (50_001, false)] {
            let mut answer = FakeResponse::ok();
            answer.output = vec![OutputLine::stdout(""); lines];
            let runner = FakeRunner::new();
            runner.on_key("php.status", answer);
            assert_eq!(capture(&runner, &command).await.is_ok(), fits, "{lines}");
        }
        let mut room = OutputRoom::new(3, 10);
        let said = |text: &str| OutputLine::stderr(text);
        assert!(room.take(&said("12345678")));
        assert!(!room.take(&said("123")) && !room.take(&said("")));
    }

    fn target() -> SiteTarget {
        SiteTarget {
            id: 42,
            database: "shop_2".into(),
            user: "shop".into(),
            domain: "app.example.com".into(),
            base_dir: "/home/shop/app".into(),
            runtime: sokmo_engine::Runtime::Rust,
            php: None,
            php_settings: Default::default(),
            php_extensions: Default::default(),
            port: 8101,
            health_path: "/up".into(),
            binary_name: "app".into(),
            aliases: vec![],
            www_redirect: false,
            redirects: Vec::new(),
            arrival: Default::default(),
            protection: Default::default(),
            workers: Default::default(),
        }
    }

    /// Runs the script with a stand-in for the agent that writes down what it was asked, and fails at
    /// commands that contain `fails`. Returns its answer, what the agent saw, and whether it ended well.
    fn change_password(site: &SiteTarget, password: Option<&str>, cached: bool, fails: &str) -> (String, String, bool) {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let dir = tempfile::tempdir().unwrap();
        let agent = format!(
            "#!/bin/sh\necho \"$* <$(cat)\" >> {}/seen\ncase \"$*\" in {fails}) exit 1;; esac\n",
            dir.path().display()
        );
        let helper = dir.path().join("agent");
        std::fs::write(&helper, agent).unwrap();
        let command = use_database_password(site, DatabaseKind::Postgresql, password, cached).unwrap();
        let script = command.script.replace(HELPER, &format!("sh {}", helper.display()));
        let mut child = Command::new("sh")
            .args(["-c", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = command.stdin.unwrap_or_default();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let out = child.wait_with_output().unwrap();
        let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap_or_default();
        (String::from_utf8(out.stdout).unwrap(), seen, out.status.success())
    }

    #[test]
    fn a_new_database_password_goes_only_to_the_agent_and_says_how_far_it_came() {
        let mut site = target();
        site.id = 7;
        let set = "db create 7 <{\"password\":\"abc\"}\n";
        let (out, seen, ok) = change_password(&site, Some("abc"), true, "none");
        assert_eq!((out.as_str(), ok), ("sokmo:password-set\nsokmo:app-restarted\n", true));
        assert_eq!(seen, format!("{set}unit 7 restart environment <\n"));

        let (out, _, ok) = change_password(&site, Some("abc"), true, "unit*");
        assert_eq!(
            (out.as_str(), ok),
            ("sokmo:password-set\nsokmo:app-not-restarted\n", true)
        );
        // Without the password in PostgreSQL the app keeps running as it is.
        let (out, seen, ok) = change_password(&site, Some("abc"), true, "db*");
        assert_eq!((out.as_str(), seen.as_str(), ok), ("", set, false));
        // Another server has the password already.
        let (_, seen, _) = change_password(&site, None, true, "none");
        assert_eq!(seen, "unit 7 restart environment <\n");

        site.php = Some(sokmo_engine::php::PhpVersion::V8_4);
        let (_, seen, _) = change_password(&site, Some("abc"), false, "none");
        let web = "unit 7 reload web <\nunit 7 restart workers <\n";
        assert_eq!(seen, format!("{set}site release 7 current optimize <\n{web}"));
        let (_, seen, _) = change_password(&site, Some("abc"), true, "none");
        assert_eq!(seen, format!("{set}{web}"));
    }

    #[test]
    fn read_current_distinguishes_absent_complete_and_broken_links() {
        use std::{fs, os::unix::fs::symlink, process::Command};

        let dir = tempfile::tempdir().unwrap();
        let mut site = target();
        site.base_dir = dir.path().display().to_string();
        let command = read_current(&site, true);
        let script = command.script.replace("sudo -n -u shop /usr/bin/dash", "sh");
        // Stands in for systemd and /proc: the web process runs the old release, and the worker is stopped.
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let tools = [
            ("systemctl", "case $6 in *-web.service) echo 41 ;; *) echo 0 ;; esac"),
            (
                "readlink",
                "case $2 in /proc/41/cwd) echo /srv/releases/old (deleted) ;; /proc/*) exit 1 ;; *) exec /usr/bin/readlink \"$2\" ;; esac",
            ),
        ];
        let flock = "[ -x /usr/bin/flock ] && exec /usr/bin/flock \"$@\"\nexec perl -e 'exit(syscall(131, 9, 5) != 0)'";
        for (name, body) in tools.into_iter().chain([("flock", flock)]) {
            let file = bin.join(name);
            sokmo_engine::runner::write_program(
                &file,
                format!("#!/bin/sh\n{}\n", body.replace("old (deleted)", "'old (deleted)'")),
            )
            .unwrap();
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let read = || {
            Command::new("sh")
                .args(["-c", &script])
                .env("PATH", &path)
                .output()
                .unwrap()
        };
        let web = "web /srv/releases/old (deleted)\n";
        assert_eq!(read().stdout, format!("absent\n{web}").as_bytes());
        symlink("releases/abc1234", dir.path().join("current")).unwrap();
        assert!(!read().status.success());
        let release = dir.path().join("releases/abc1234");
        fs::create_dir_all(&release).unwrap();
        assert!(!read().status.success());
        fs::write(release.join(".sokmo-release"), "abc1234-1\n").unwrap();
        assert!(!read().status.success());
        fs::write(release.join(".sokmo-release"), "abc1234\n").unwrap();
        let output = read();
        assert!(output.status.success());
        assert_eq!(output.stdout, format!("releases/abc1234\n{web}").as_bytes());

        // A switch without a connection can still be going on. Other readers are no reason to wait.
        let releases = fs::File::open(dir.path().join("releases")).unwrap();
        releases.lock().unwrap();
        assert!(!read().status.success());
        releases.unlock().unwrap();
        releases.lock_shared().unwrap();
        assert!(read().status.success());
        drop(releases);

        // systemd did not answer, or the folder of a running process could not be read.
        for tool in ["systemctl", "readlink"] {
            let file = bin.join(tool);
            let kept = fs::read(&file).unwrap();
            let body = if tool == "systemctl" {
                "exit 1".to_owned()
            } else {
                "case $2 in /proc/*) exit 1 ;; *) exec /usr/bin/readlink \"$2\" ;; esac".to_owned()
            };
            fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
            let said = String::from_utf8(read().stdout).unwrap();
            assert!(said.contains("web ?\n"), "{tool}: {said}");
            fs::write(&file, kept).unwrap();
        }

        let mut php = target();
        php.php = Some(sokmo_engine::php::PhpVersion::V8_4);
        let script = read_current(&php, true).script;
        assert!(!script.contains("-web.service") && script.contains("-artisan.service"));
    }

    #[test]
    fn the_agent_uses_only_the_helper_for_server_operations() {
        let site = target();
        assert_eq!(
            unit_states(&site, true).script,
            format!("{HELPER} unit 42 is-active all")
        );
        assert_eq!(
            journal_entries(&site, DaemonKind::Worker, 2000, Some("s=abc;i=1"), true).script,
            format!("{HELPER} journal 42 worker 2000 json 's=abc;i=1'")
        );
        // As root too, only the workers that the site has now: a higher number has no place in the log.
        let script = journal_entries(&site, DaemonKind::Worker, 2000, None, false).script;
        for unit in site.worker_units() {
            assert!(script.contains(&format!(" '_SYSTEMD_UNIT={unit}'")), "{script}");
        }
        let web = journal_entries(&site, DaemonKind::Web, 2000, None, false).script;
        assert!(!web.contains("'_SYSTEMD_UNIT="), "{web}");
        assert!(unit_states(&site, false).script.contains("'app-scheduler.timer'"));
        let restart = restart_unit(&site, DaemonKind::Worker, true).unwrap();
        assert!(restart.script.contains(&format!("{HELPER} unit 42 restart workers")));
        assert!(restart.script.contains(&format!("{HELPER} unit 42 is-active workers")));
        assert!(!restart.script.contains("systemctl"));
        assert!(restart_unit(&site, DaemonKind::Scheduler, true).is_err());
        let mysql = agent_database(42, DatabaseKind::Mysql, "secret").unwrap();
        assert_eq!(
            mysql.stdin.unwrap(),
            br#"{"password":"secret","kind":"mysql"}"#,
            "an agent that knows only PostgreSQL refuses this"
        );
        let db = agent_database(42, DatabaseKind::Postgresql, "secret").unwrap();
        assert_eq!(db.script, format!("{HELPER} db create 42"));
        assert_eq!(db.stdin.unwrap(), br#"{"password":"secret"}"#);
    }
}
