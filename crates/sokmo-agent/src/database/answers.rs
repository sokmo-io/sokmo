//! `database answers` and `database start <program>`: whether each program takes connections, and what
//! its own log says when it does not start.
//!
//! The panel asks the first one every minute, also on a server of 1 GB. So it starts one small program
//! for each database program, waits for no lock, and looks at systemd only when something is wrong.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use sokmo_engine::agent::ServerLog;
use sokmo_engine::database::{DatabaseKind, POSTGRES_VERSIONS};
use sokmo_engine::database_programs::{DatabaseAnswer, DatabaseAnswers, DatabaseStart};
use sokmo_engine::look::{UnitLook, UnitState};

use super::{Program, ready};
use crate::host::{self, Host};
use crate::php::dpkg_is_busy;
use crate::system::start_again::clear_tries;
use crate::updates::{self, DPKG_LOCK};
use crate::{JOURNALCTL, SYSTEMCTL, logs, look, system};

const TIMEOUT: &str = "/usr/bin/timeout";
const PATIENCE: &str = "5";
/// Repairing the data after a crash takes most of it.
const START: Duration = Duration::from_secs(45);
const LINES: usize = 8;
const LINE: usize = 400;

/// A program of this server, and what tells whether it takes connections.
struct Asked {
    kind: DatabaseKind,
    unit: String,
    question: Vec<String>,
}

impl Asked {
    /// `pg_isready` ends with 0 also when every connection is in use, and it needs no password. As
    /// `postgres`, because PostgreSQL would log a refusal for any other user. `setpriv` and not
    /// `runuser`: that one writes two lines about a session into the journal each time.
    fn postgresql(host: &impl Host) -> Result<Self> {
        let major = major(host)?;
        let question = [
            PATIENCE,
            "/usr/bin/setpriv",
            "--reuid=postgres",
            "--regid=postgres",
            "--init-groups",
            "--",
            &format!("/usr/lib/postgresql/{major}/bin/pg_isready"),
            "--quiet",
            "--host=/var/run/postgresql",
            "--port=5432",
            "--username=postgres",
            "--dbname=postgres",
            "--timeout=4",
        ];
        Ok(Self {
            kind: DatabaseKind::Postgresql,
            unit: format!("postgresql@{major}-main.service"),
            question: question.map(str::to_owned).into(),
        })
    }

    /// `mysqladmin ping` ends with 0 for every answer of the server, also "too many connections".
    fn other(kind: DatabaseKind) -> Result<Self> {
        let program = Program::of(kind)?;
        let mut question = vec![
            PATIENCE,
            program.admin,
            // Must come first. Without it, files of root could change what this does.
            "--no-defaults",
            "--protocol=socket",
            "--user=root",
            "--connect-timeout=4",
        ];
        question.extend(program.socket_options);
        question.push("ping");
        Ok(Self {
            kind,
            unit: program.unit.to_owned(),
            question: question.into_iter().map(str::to_owned).collect(),
        })
    }

    fn find(host: &impl Host, kind: DatabaseKind) -> Result<Self> {
        let here = match kind {
            DatabaseKind::Postgresql => system::role(host)?.needs("postgresql"),
            other => ready(host)?.is_some_and(|installed| installed.kind == other),
        };
        ensure!(here, "{} is not on this server", kind.name());
        match kind {
            DatabaseKind::Postgresql => Self::postgresql(host),
            other => Self::other(other),
        }
    }

    fn answers(&self, host: &impl Host) -> Result<bool> {
        let args: Vec<&str> = self.question.iter().map(String::as_str).collect();
        Ok(host.outcome(TIMEOUT, &args)?.0)
    }

    fn shown(&self, host: &impl Host) -> Result<String> {
        let args = [
            "show",
            "--timestamp=unix",
            "-p",
            "ActiveState,SubState,StateChangeTimestamp",
            "--",
            &self.unit,
        ];
        host.exec(SYSTEMCTL, &args)
    }

    fn unit(&self, host: &impl Host) -> Result<Option<UnitLook>> {
        Ok(look::unit(&self.shown(host)?))
    }
}

/// The version of the cluster on port 5432. `pg_lsclusters` takes longer than everything else here, so
/// it is asked only on a server with two versions.
fn major(host: &impl Host) -> Result<String> {
    let mut found = Vec::new();
    for version in POSTGRES_VERSIONS.map(|version| version.to_string()) {
        if host.exists(&format!("/etc/postgresql/{version}/main/postgresql.conf"))? {
            found.push(version);
        }
    }
    if found.len() == 1 {
        return Ok(found.remove(0));
    }
    let clusters = host.exec(TIMEOUT, &[PATIENCE, "/usr/bin/pg_lsclusters", "--no-header"])?;
    clusters
        .lines()
        .find_map(|line| match line.split_whitespace().collect::<Vec<_>>()[..] {
            [version, "main", "5432", ..] => found.contains(&version.to_owned()).then(|| version.to_owned()),
            _ => None,
        })
        .context("No PostgreSQL on port 5432")
}

/// What one program does not tell never hides the other.
pub fn read(host: &impl Host) -> Result<DatabaseAnswers> {
    read_beside(host, Path::new(DPKG_LOCK))
}

fn read_beside(host: &impl Host, dpkg: &Path) -> Result<DatabaseAnswers> {
    let uptime = host.config("/proc/uptime")?.context("Missing /proc/uptime")?;
    let uptime = uptime.split('.').next().context("Invalid /proc/uptime")?.parse()?;
    let mut asked = Vec::new();
    if system::role(host).is_ok_and(|role| role.needs("postgresql")) {
        asked.push(Asked::postgresql(host));
    }
    if let Some(installed) = ready(host).ok().flatten() {
        asked.push(Asked::other(installed.kind));
    }
    let mut programs = Vec::new();
    for asked in asked.into_iter().filter_map(Result::ok) {
        let Ok(answers) = asked.answers(host) else { continue };
        let unit = if answers { None } else { asked.unit(host).ok().flatten() };
        programs.push(DatabaseAnswer {
            kind: asked.kind,
            answers,
            state: unit.map(|unit| unit.state),
            since: unit.and_then(|unit| unit.since),
        });
    }
    // Looked at last: work that began while a program was asked can be why it was silent.
    let busy = programs.iter().any(|program| !program.answers) && at_work(host, dpkg);
    Ok(DatabaseAnswers {
        uptime,
        busy,
        programs: programs.into(),
    })
}

/// Whether Sokmo or apt works on this server now, so that a program can be away on purpose. A dpkg lock that
/// cannot be read counts as work: the panel excuses a silent program for a few minutes only.
fn at_work(host: &impl Host, dpkg: &Path) -> bool {
    let held = |name: &str| matches!(host::try_lock(host.lock_dir().join(name)), Ok(None));
    held("sokmo-agent.lock") || held("sokmo-configure.lock") || dpkg_is_busy(dpkg).unwrap_or(true)
}

/// Whether the last start failed, and systemd waits before the next one.
fn between_tries(shown: &str) -> bool {
    shown.lines().any(|line| line == "SubState=auto-restart")
}

/// Starts a program that does not take connections, and waits until it does. One that runs and is
/// silent all the same gets a restart: a start would do nothing.
pub fn start(host: &impl Host, kind: DatabaseKind) -> Result<DatabaseStart> {
    start_within(host, kind, START)
}

pub(super) fn start_within(host: &impl Host, kind: DatabaseKind, patience: Duration) -> Result<DatabaseStart> {
    let _locks = host::site_locks(host)?;
    let asked = Asked::find(host, kind)?;
    let started = DatabaseStart {
        answers: true,
        starting: false,
        log: Vec::new(),
    };
    // It can be back since the page was loaded.
    if asked.answers(host)? {
        return Ok(started);
    }
    let since = updates::now()?;
    // First, because systemd can begin its next try at any moment, and a restart would end that one.
    clear_tries(host, &asked.unit)?;
    let shown = asked.shown(host)?;
    let runs = look::unit(&shown).is_some_and(|unit| unit.state == UnitState::Running);
    // Between two tries a start would wait for the next one: systemd 255 of Ubuntu 24.04 does that.
    let verb = if runs || between_tries(&shown) {
        "restart"
    } else {
        "start"
    };
    host.exec(SYSTEMCTL, &["--no-block", verb, &asked.unit])?;

    let give_up = Instant::now() + patience;
    let (mut state, mut failed);
    loop {
        std::thread::sleep(host.session_poll_interval());
        if asked.answers(host)? {
            return Ok(started);
        }
        let shown = asked.shown(host)?;
        state = look::unit(&shown).map(|unit| unit.state);
        failed = matches!(state, Some(UnitState::Failed | UnitState::Stopped)) || between_tries(&shown);
        let over = failed && !queued(host, &asked.unit)?;
        if over || Instant::now() >= give_up {
            break;
        }
    }
    Ok(DatabaseStart {
        answers: false,
        starting: !failed && matches!(state, Some(UnitState::Running | UnitState::Restarting)),
        log: last_words(host, kind, since).unwrap_or_default(),
    })
}

/// Whether systemd has not come to the start yet.
fn queued(host: &impl Host, unit: &str) -> Result<bool> {
    let job = host.exec(SYSTEMCTL, &["show", "--property=Job", "--value", "--", unit])?;
    Ok(!matches!(job.trim(), "" | "0"))
}

/// The lines since the start that say what is wrong, or the last ones when none does.
fn last_words(host: &impl Host, kind: DatabaseKind, since: u64) -> Result<Vec<String>> {
    let log = match kind {
        DatabaseKind::Postgresql => ServerLog::Postgresql,
        DatabaseKind::Mysql => ServerLog::Mysql,
        DatabaseKind::Mariadb => ServerLog::Mariadb,
    };
    let source = logs::source(host, log)?;
    let since = format!("--since=@{since}");
    let mut args = vec![
        "--no-pager",
        "--quiet",
        "-o",
        "json",
        "-n",
        "200",
        &since,
        source.fields,
    ];
    args.extend(source.filters.iter().map(String::as_str));
    let entries = source.shown(host.exec(JOURNALCTL, &args)?);
    let lines: Vec<String> = entries
        .lines()
        .filter_map(|entry| {
            let entry: serde_json::Value = serde_json::from_str(entry).ok()?;
            let line: String = entry["MESSAGE"]
                .as_str()?
                .chars()
                .filter(|letter| !letter.is_control())
                .take(LINE)
                .collect();
            (!line.trim().is_empty()).then_some(line)
        })
        .collect();
    let tells = |line: &&String| {
        ["ERROR", "FATAL", "PANIC", "HINT", "could not", "No space left"]
            .iter()
            .any(|word| line.contains(word))
    };
    let telling: Vec<String> = lines.iter().filter(tells).cloned().collect();
    let mut shown = if telling.is_empty() { lines } else { telling };
    // The first error is usually the reason, and the ones after it follow from it.
    if shown.len() > LINES {
        let end = shown.split_off(shown.len() - LINES / 2);
        shown.truncate(LINES / 2);
        shown.extend(end);
    }
    shown.dedup();
    Ok(shown)
}

#[cfg(test)]
mod tests;
