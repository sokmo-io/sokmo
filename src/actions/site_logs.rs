//! Log lines: one read of a site's journal, and what the live stream makes of the entries of any log.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::agent::{JOURNAL_AGENT, ServerLog};
use sokmo_engine::{OutputStream, RunningCommand, SiteTarget};
use tokio::time::Instant;

use crate::actions::example_answers;
use crate::actions::log_sources::{Loaded, agent_version};
use crate::models::{DaemonKind, Server, Site};
use crate::services::{commands, remote::Remote};
use crate::support::redact::{Redactor, Seams, hide};

/// How long a line that may end with the start of a secret waits for the next one.
const SEAM_WAIT: Duration = Duration::from_millis(250);
/// And how many lines wait behind it at most.
const MOST_WAITING: usize = 500;
const MOST_WAITING_BYTES: usize = 1024 * 1024;
/// No reader asks for more at once.
const MOST_ENTRIES: usize = 2000;
/// One entry has at most 16 KB, so its lines have 8 letters each before this cuts anything.
const MOST_ENTRY_LINES: usize = 2000;
/// The names of units end long before this.
const MAX_PROCESS: usize = 255;
const MAX_LINE: usize = 2048;

#[derive(Default, Serialize)]
pub struct Journal {
    lines: VecDeque<Line>,
    cursor: Option<String>,
    missing: bool,
}

impl Journal {
    pub(super) fn example(lines: Vec<Line>, cursor: &str) -> Self {
        Self {
            lines: lines.into(),
            cursor: Some(cursor.to_owned()),
            missing: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub t: Timestamp,
    pub msg: String,
    /// What the journal says about a line of a server's own log. A site's lines are all alike to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<Level>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Warn,
    Err,
}

/// One journal entry without its secrets. A message can have several lines.
#[derive(Clone, Debug)]
pub struct Entry {
    pub cursor: String,
    pub lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(rename = "__CURSOR")]
    cursor: String,
    #[serde(rename = "__REALTIME_TIMESTAMP")]
    micros: String,
    #[serde(rename = "_SYSTEMD_UNIT", default)]
    unit: Option<String>,
    #[serde(rename = "SYSLOG_IDENTIFIER", default)]
    program: Option<serde_json::Value>,
    #[serde(rename = "PRIORITY", default)]
    priority: Option<serde_json::Value>,
    #[serde(rename = "MESSAGE")]
    message: Option<serde_json::Value>,
}

/// Why the server gave no log, without the site's secrets.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Unread(String);

/// A page only says that the log could not be read.
fn unreadable(error: laravel::Error) -> laravel::Error {
    if error.is::<Unread>() {
        laravel::abort(502)
    } else {
        error
    }
}

pub async fn read(
    remote: &dyn Remote,
    site: &Site,
    kind: DaemonKind,
    lines: u32,
    since: Option<&str>,
) -> laravel::Result<Journal> {
    read_site(remote, site, kind, lines, since).await.map_err(unreadable)
}

/// The newest lines as text with their time, oldest first, for a program that reads them.
pub async fn tail(remote: &dyn Remote, site: &Site, kind: DaemonKind, lines: u32) -> laravel::Result<Vec<String>> {
    let log = read_site(remote, site, kind, lines, None).await?;
    if log.missing {
        return Err(Unread("the site has no such process.".to_owned()).into());
    }
    Ok(log
        .lines
        .iter()
        .map(|line| format!("{} {}", line.t, line.msg))
        .collect())
}

async fn read_site(
    remote: &dyn Remote,
    site: &Site,
    kind: DaemonKind,
    lines: u32,
    since: Option<&str>,
) -> laravel::Result<Journal> {
    if kind == DaemonKind::Worker && site.workers == 0 {
        return Ok(Journal {
            missing: true,
            ..Default::default()
        });
    }
    if example_answers::owner().await?.is_some() {
        return Ok(example_answers::journal(kind, since));
    }
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let redactor = Redactor::for_site(site);
    let connection = remote
        .connect_for_poll(&server)
        .await
        .map_err(|error| Unread(redactor.redact(&error.to_string())))?;
    let limit = lines.clamp(1, 2000);
    let command = commands::journal_entries(&target, kind, limit, since, connection.agent());
    let running = connection
        .runner
        .run(&command)
        .await
        .map_err(|error| Unread(redactor.redact(&error.to_string())))?;
    let cleaner = Cleaner::new(&target, kind, redactor);
    let missing = missing_file(&target, kind);
    let log = collect(running, Some(&missing), cleaner, limit as usize).await;
    // Asked first: the agent can be newer than when Sokmo last looked.
    if log.is_err() && agent_version(&server).is_some_and(|version| version < JOURNAL_AGENT) {
        let (major, minor, patch) = JOURNAL_AGENT;
        return Err(Unread(format!(
            "it needs sokmo-agent {major}.{minor}.{patch} or later. Update the agent on the server page."
        ))
        .into());
    }
    log
}

/// The newest lines of a log of a server itself.
pub async fn newest(remote: &dyn Remote, source: &Loaded, lines: u32) -> laravel::Result<Journal> {
    if example_answers::owner().await?.is_some() {
        return Ok(example_answers::server_journal());
    }
    let connection = remote
        .connect_for_poll(&source.server)
        .await
        .map_err(|_| laravel::abort(502))?;
    let limit = lines.clamp(1, 2000);
    let command = source.read(limit);
    let running = connection.runner.run(&command).await.map_err(|_| laravel::abort(502))?;
    collect(running, None, source.cleaner(), limit as usize)
        .await
        .map_err(unreadable)
}

/// What the agent says when the site has no such unit: a missing managed file stops its
/// registration check before journalctl runs.
pub fn missing_file(target: &SiteTarget, kind: DaemonKind) -> String {
    let unit = match kind {
        DaemonKind::Scheduler => target.scheduler_unit(),
        _ => kind.unit_name(target.slug()),
    };
    format!("Error: Missing managed file /etc/systemd/system/{unit}")
}

async fn collect(
    mut running: RunningCommand,
    missing_file: Option<&str>,
    mut cleaner: Cleaner,
    limit: usize,
) -> laravel::Result<Journal> {
    let mut log = Journal::default();
    let mut missing_unit = false;
    let mut entries = 0;
    let mut said = String::new();
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stderr {
            missing_unit |= Some(line.text.as_str()) == missing_file;
            if !line.text.trim().is_empty() {
                said = line.text;
            }
        } else if line.text == "not-found" {
            log.missing = true;
        } else if !line.text.is_empty() {
            entries += 1;
            if entries > limit.max(MOST_ENTRIES) {
                return Err(Unread("the server sent more lines than Sokmo asked for.".to_owned()).into());
            }
            if !cleaner.push(&line.text) {
                return Err(Unread("the server sent a line that is not an entry of a log.".to_owned()).into());
            }
            log.append(cleaner.ready(), limit);
        }
    }
    log.append(cleaner.rest(), limit);
    let exit = running.wait().await.map_err(|error| Unread(error.to_string()))?;
    if !exit.success() {
        if missing_unit {
            return Ok(Journal {
                missing: true,
                ..Default::default()
            });
        }
        let said = cleaner.redactor.redact(&said);
        return Err(Unread(format!("journalctl failed with {}: {said}", exit.describe())).into());
    }
    Ok(log)
}

impl Journal {
    fn append(&mut self, entries: Vec<Entry>, limit: usize) {
        for entry in entries {
            self.lines.extend(entry.lines);
            self.cursor = Some(entry.cursor);
        }
        let over = self.lines.len().saturating_sub(limit);
        self.lines.drain(..over);
    }
}

/// Turns what journalctl prints into entries without secrets. An entry stays here for a moment when
/// its end may be the start of a secret that goes on in the next one.
pub struct Cleaner {
    redactor: Redactor,
    workers: Vec<String>,
    /// Set for a log of several programs: a line says who wrote it, except the one the log is named after.
    server: Option<ServerLog>,
    seams: Seams,
    waiting: VecDeque<Waiting>,
    waiting_bytes: usize,
    next_line: u64,
}

struct Waiting {
    cursor: String,
    t: Timestamp,
    process: String,
    prefix: String,
    level: Option<Level>,
    lines: Vec<(u64, String, Vec<Range<usize>>)>,
    since: Instant,
    open: bool,
}

impl Waiting {
    fn first_line(&self) -> u64 {
        self.lines[0].0
    }

    fn bytes(&self) -> usize {
        self.lines.iter().map(|line| line.1.len() + 64).sum()
    }

    fn hide(&mut self, id: u64, part: Range<usize>) {
        // The lines of an entry have numbers in a row.
        let at = (id - self.first_line()) as usize;
        let Some((_, _, hidden)) = self.lines.get_mut(at) else {
            return;
        };
        match hidden.last_mut() {
            Some(last) if last.end == part.start => last.end = part.end,
            _ => hidden.push(part),
        }
    }
}

impl Cleaner {
    pub fn new(target: &SiteTarget, kind: DaemonKind, redactor: Redactor) -> Self {
        let workers = match kind {
            DaemonKind::Worker => target.worker_units(),
            _ => vec![],
        };
        Self::with(workers, redactor)
    }

    pub fn for_server(log: ServerLog, redactor: Redactor) -> Self {
        Self {
            server: Some(log),
            ..Self::with(vec![], redactor)
        }
    }

    fn with(workers: Vec<String>, redactor: Redactor) -> Self {
        Self {
            seams: Seams::new(&redactor),
            redactor,
            workers,
            server: None,
            waiting: VecDeque::new(),
            waiting_bytes: 0,
            next_line: 0,
        }
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    pub fn redact_with(&mut self, redactor: Redactor) {
        if redactor != self.redactor {
            self.seams.look_for(&redactor);
            self.redactor = redactor;
        }
    }

    /// Takes one line of journalctl's JSON. `false` when it is not an entry.
    pub fn push(&mut self, json: &str) -> bool {
        let Some(mut entry) = self.parse(json) else {
            return false;
        };
        // Its process went on, so nothing before this waits for it any more.
        for waiting in self.waiting.iter_mut().filter(|old| old.process == entry.process) {
            waiting.open = false;
        }
        let mut open_from = None;
        for at in 0..entry.lines.len() {
            let (id, text, _) = &entry.lines[at];
            let seam = self.seams.next(&entry.process, *id, text);
            open_from = seam.open_from;
            for (id, part) in seam.hide {
                if id >= entry.first_line() {
                    entry.hide(id, part);
                } else if let Some(at) = self
                    .waiting
                    .partition_point(|old| old.first_line() <= id)
                    .checked_sub(1)
                {
                    self.waiting[at].hide(id, part);
                }
            }
        }
        self.waiting_bytes += entry.bytes();
        self.waiting.push_back(entry);
        if let Some(first) = open_from {
            let process = self.waiting.back().map(|entry| entry.process.clone());
            for old in self.waiting.iter_mut() {
                old.open |=
                    Some(&old.process) == process.as_ref() && old.lines.last().is_some_and(|line| line.0 >= first);
            }
        }
        true
    }

    /// The entries that are complete by now.
    pub fn ready(&mut self) -> Vec<Entry> {
        let mut entries = Vec::new();
        while let Some(first) = self.waiting.front() {
            let room = self.waiting.len() <= MOST_WAITING && self.waiting_bytes <= MOST_WAITING_BYTES;
            if first.open && room && first.since.elapsed() < SEAM_WAIT {
                break;
            }
            self.waiting_bytes -= first.bytes();
            entries.extend(self.waiting.pop_front().map(|entry| self.clean(entry)));
        }
        entries
    }

    /// When an entry that waits goes out even if nothing more comes.
    pub fn due(&self) -> Option<Instant> {
        self.waiting.front().map(|first| first.since + SEAM_WAIT)
    }

    /// Everything that is still here.
    pub fn rest(&mut self) -> Vec<Entry> {
        self.waiting_bytes = 0;
        std::mem::take(&mut self.waiting)
            .into_iter()
            .map(|entry| self.clean(entry))
            .collect()
    }

    fn clean(&self, entry: Waiting) -> Entry {
        let line = |(_, text, hidden): (u64, String, Vec<Range<usize>>)| {
            let shown = self.redactor.redact(&hide(&text, hidden));
            let mut msg = format!("{}{shown}", entry.prefix);
            msg.truncate(msg.floor_char_boundary(MAX_LINE));
            Line {
                t: entry.t,
                msg,
                level: entry.level,
            }
        };
        Entry {
            cursor: entry.cursor,
            lines: entry.lines.into_iter().map(line).collect(),
        }
    }

    fn parse(&mut self, json: &str) -> Option<Waiting> {
        let raw: Raw = serde_json::from_str(json).ok()?;
        if !sokmo_engine::agent::valid_journal_cursor(&raw.cursor) {
            return None;
        }
        let t = Timestamp::from_microsecond(raw.micros.parse().ok()?).ok()?;
        let mut process = raw.unit.unwrap_or_default();
        let mut level = None;
        let prefix = if let Some(log) = self.server {
            level = level_of(raw.priority.as_ref());
            let program = program_name(raw.program.as_ref());
            process = format!("{process} {program}");
            if program.is_empty() || main_programs(log).contains(&program.as_str()) {
                String::new()
            } else {
                format!("{program}: ")
            }
        } else if self.workers.len() > 1 {
            let index = self.workers.iter().position(|unit| *unit == process)?;
            format!("@{} ", index + 1)
        } else {
            String::new()
        };
        // journalctl encodes non-printable fields as byte arrays and oversized fields as null.
        let message = match raw.message {
            Some(serde_json::Value::String(text)) => text,
            Some(bytes @ serde_json::Value::Array(_)) => {
                let bytes = serde_json::from_value::<Vec<u8>>(bytes).ok()?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            _ => "[Journal message omitted]".to_owned(),
        };
        let message = match self.server.and_then(|_| structured(&message)) {
            Some((text, said)) => {
                level = level.max(said);
                text
            }
            None => message,
        };
        process.truncate(process.floor_char_boundary(MAX_PROCESS));
        let mut texts: Vec<String> = message.splitn(MOST_ENTRY_LINES + 1, '\n').map(str::to_owned).collect();
        if let Some(rest) = texts.get_mut(MOST_ENTRY_LINES) {
            *rest = format!("[{} more lines]", rest.split('\n').count());
        }
        let lines = texts
            .into_iter()
            .map(|text| {
                self.next_line += 1;
                (self.next_line, text, vec![])
            })
            .collect();
        Some(Waiting {
            cursor: raw.cursor,
            t,
            process,
            prefix,
            level,
            lines,
            since: Instant::now(),
            open: false,
        })
    }
}

fn main_programs(log: ServerLog) -> &'static [&'static str] {
    match log {
        ServerLog::WebServer => &["caddy", "nginx"],
        ServerLog::Postgresql => &["postgres"],
        ServerLog::Mysql => &["mysqld"],
        ServerLog::Mariadb => &["mariadbd"],
        ServerLog::System | ServerLog::Agent => &[],
    }
}

/// A program chooses its own name, so only what a name is made of stays.
fn program_name(name: Option<&serde_json::Value>) -> String {
    let name = name.and_then(serde_json::Value::as_str).unwrap_or_default();
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@' | '/'))
        .take(48)
        .collect()
}

/// Caddy writes JSON. What happened comes first, then the part of Caddy, then the rest as it was.
fn structured(message: &str) -> Option<(String, Option<Level>)> {
    let mut fields: serde_json::Map<String, serde_json::Value> = serde_json::from_str(message).ok()?;
    if !fields.get("msg")?.is_string() || !fields.get("level")?.is_string() {
        return None;
    }
    // The journal has the time.
    fields.remove("ts");
    let mut take = |name| match fields.remove(name) {
        Some(serde_json::Value::String(text)) => text,
        _ => String::new(),
    };
    let (text, level, logger) = (take("msg"), take("level"), take("logger"));
    let level = match level.as_str() {
        "warn" => Some(Level::Warn),
        "error" | "dpanic" | "panic" | "fatal" => Some(Level::Err),
        _ => None,
    };
    let rest = if fields.is_empty() {
        String::new()
    } else {
        serde_json::Value::Object(fields).to_string()
    };
    let parts = [text, logger, rest];
    let parts: Vec<_> = parts
        .iter()
        .filter(|part| !part.is_empty())
        .map(String::as_str)
        .collect();
    Some((parts.join("  "), level))
}

/// The levels of syslog: 3 is an error, and lower is worse.
fn level_of(priority: Option<&serde_json::Value>) -> Option<Level> {
    match priority?.as_str()?.parse::<u8>().ok()? {
        0..=3 => Some(Level::Err),
        4 => Some(Level::Warn),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sokmo_engine::{CommandExit, OutputLine};

    fn entry(cursor: &str, unit: &str, message: &str) -> String {
        serde_json::json!({
            "__CURSOR": cursor, "__REALTIME_TIMESTAMP": "1704067200000000",
            "_SYSTEMD_UNIT": unit, "MESSAGE": message,
        })
        .to_string()
    }

    fn shown(entries: Vec<Entry>) -> Vec<String> {
        entries
            .into_iter()
            .flat_map(|entry| entry.lines)
            .map(|line| line.msg)
            .collect()
    }

    #[tokio::test]
    async fn a_secret_that_arrives_in_two_entries_is_never_shown() {
        let mut cleaner = Cleaner::with(vec![], Redactor::for_environment("TOKEN=abcdef-123456"));
        assert!(cleaner.push(&entry("s=1", "web", "starting")));
        assert_eq!(shown(cleaner.ready()), ["starting"]);

        assert!(cleaner.push(&entry("s=2", "web", "two\nlines, key abcdef")));
        assert!(cleaner.ready().is_empty(), "it waits for what comes next");
        assert!(cleaner.push(&entry("s=3", "web", "-123456 ok")));
        assert_eq!(
            shown(cleaner.ready()),
            ["two", "lines, key [redacted]", "[redacted] ok"]
        );
        assert!(cleaner.due().is_none());

        // An ordinary line that only looks like it goes out by itself, and what then follows is still hidden.
        assert!(cleaner.push(&entry("s=4", "web", "abc")));
        assert!(cleaner.ready().is_empty());
        tokio::time::sleep_until(cleaner.due().unwrap()).await;
        assert_eq!(shown(cleaner.ready()), ["abc"]);
        assert!(cleaner.push(&entry("s=5", "web", "def-123456")));
        assert_eq!(shown(cleaner.ready()), ["[redacted]"]);
        assert!(!cleaner.push("{\"__CURSOR\":\"s=6\",\"MESSA"));
    }

    #[tokio::test]
    async fn a_line_of_a_servers_log_says_who_wrote_it_and_how_bad_it_is() {
        let entry = |program: serde_json::Value, priority: &str, message: &str| {
            serde_json::json!({
                "__CURSOR": "s=1", "__REALTIME_TIMESTAMP": "1704067200000000",
                "SYSLOG_IDENTIFIER": program, "PRIORITY": priority, "MESSAGE": message,
            })
            .to_string()
        };
        let read = |log, lines: Vec<String>| {
            let mut cleaner = Cleaner::for_server(log, Redactor::for_environment("TOKEN=abcdef-123456"));
            assert!(lines.iter().all(|line| cleaner.push(line)));
            let lines = cleaner.rest().into_iter().flat_map(|entry| entry.lines);
            lines.map(|line| (line.msg, line.level)).collect::<Vec<_>>()
        };
        let system = vec![
            entry("kernel".into(), "3", "Out of memory: Killed process 71 (shop)"),
            entry(
                "systemd".into(),
                "4",
                "shop-web.service: Failed with result 'exit-code'.",
            ),
            entry("odd\nname: [x]".into(), "6", "abcdef-123456"),
            entry(serde_json::Value::Null, "", "nobody"),
        ];
        assert_eq!(
            read(ServerLog::System, system),
            [
                (
                    "kernel: Out of memory: Killed process 71 (shop)".into(),
                    Some(Level::Err)
                ),
                (
                    "systemd: shop-web.service: Failed with result 'exit-code'.".into(),
                    Some(Level::Warn)
                ),
                ("oddnamex: [redacted]".into(), None),
                ("nobody".into(), None),
            ]
        );
        let caddy = |message: &str| entry("caddy".into(), "6", message);
        let web_server = vec![
            caddy(
                r#"{"level":"error","ts":1.5,"logger":"http.log.error","msg":"no answer","request":{"uri":"/?t=abcdef-123456"}}"#,
            ),
            caddy(r#"{"level":"info","ts":1.5,"msg":"shutdown complete"}"#),
            caddy(r#"{"msg":7}"#),
        ];
        assert_eq!(
            read(ServerLog::WebServer, web_server),
            [
                (
                    r#"no answer  http.log.error  {"request":{"uri":"/?t=[redacted]"}}"#.into(),
                    Some(Level::Err)
                ),
                ("shutdown complete".into(), None),
                (r#"{"msg":7}"#.into(), None),
            ]
        );
        let postgresql = vec![
            entry("postgres".into(), "4", "ERROR:  relation \"x\" does not exist"),
            entry("systemd".into(), "6", "Started postgresql@18-main.service."),
        ];
        assert_eq!(
            read(ServerLog::Postgresql, postgresql),
            [
                ("ERROR:  relation \"x\" does not exist".into(), Some(Level::Warn)),
                ("systemd: Started postgresql@18-main.service.".into(), None),
            ]
        );
    }

    #[tokio::test]
    async fn a_missing_worker_template_is_distinct_from_an_unreadable_journal() {
        let missing = "Error: Missing managed file /etc/systemd/system/shop-worker@.service";
        let failed =
            |message: &str| RunningCommand::finished(vec![OutputLine::stderr(message)], CommandExit { code: Some(1) });
        let cleaner = || Cleaner::with(vec![], Redactor::default());
        assert!(
            collect(failed(missing), Some(missing), cleaner(), 200)
                .await
                .unwrap()
                .missing
        );
        let unreadable = collect(failed("Permission denied"), Some(missing), cleaner(), 200).await;
        assert!(unreadable.is_err());
    }

    #[tokio::test]
    async fn the_journal_keeps_the_redacted_tail_and_the_last_cursor() {
        let redactor =
            Redactor::for_environment("TOKEN=private-key\nDATABASE_URL=postgres://user:pa%2Fss@localhost/db");
        let entry = |cursor, unit, message| OutputLine::stdout(entry(cursor, unit, message));
        let output = vec![
            OutputLine::stderr("private-key"),
            entry("s=a;i=1", "worker@2", "old\nprivate-key pa/ss"),
            entry("s=a;i=2", "worker@1", &format!("pa%2Fss {}", "🐈".repeat(600))),
        ];
        let command = RunningCommand::finished(output, CommandExit { code: Some(0) });
        let workers = vec!["worker@1".into(), "worker@2".into()];
        let log = collect(command, None, Cleaner::with(workers, redactor), 2)
            .await
            .unwrap();
        assert_eq!(log.lines.len(), 2);
        assert_eq!(log.lines[0].msg, "@2 [redacted] [redacted]");
        assert_eq!(log.lines[1].msg, format!("@1 [redacted] {}", "🐈".repeat(508)));
        assert_eq!(log.lines[1].t.to_string(), "2024-01-01T00:00:00Z");
        assert_eq!(log.cursor.as_deref(), Some("s=a;i=2"));
    }

    #[tokio::test]
    async fn a_server_that_sends_more_than_asked_is_not_read_to_the_end() {
        let sent = |count: usize| {
            let line = OutputLine::stdout(entry("s=a;i=1", "", "line"));
            let running = RunningCommand::finished(vec![line; count], CommandExit { code: Some(0) });
            collect(running, None, Cleaner::with(vec![], Redactor::default()), 100)
        };
        assert_eq!(sent(2_000).await.unwrap().lines.len(), 100);
        assert!(sent(2_001).await.is_err());
    }

    #[test]
    fn what_waits_has_a_limit() {
        let mut cleaner = Cleaner::with(vec![], Redactor::for_environment("TOKEN=not-a-real-one"));
        cleaner.push(&entry("s=a;i=1", "", &"x\n".repeat(3_000)));
        let lines = &cleaner.ready()[0].lines;
        assert_eq!(lines.len(), 2_001);
        assert_eq!(lines[2_000].msg, "[1001 more lines]");
        // Each of these ends like the start of the secret, so each could wait.
        for _ in 0..200 {
            cleaner.push(&entry("s=a;i=2", "", &format!("{} not-a-real", "x".repeat(10_000))));
        }
        assert!(cleaner.waiting_bytes > MOST_WAITING_BYTES);
        cleaner.ready();
        assert!(cleaner.waiting_bytes <= MOST_WAITING_BYTES && !cleaner.waiting.is_empty());
        cleaner.rest();
        assert_eq!(cleaner.waiting_bytes, 0);
    }
}
