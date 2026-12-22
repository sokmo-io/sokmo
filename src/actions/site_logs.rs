//! A site's log lines: one read of the journal, and what the live stream makes of its entries.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::{OutputStream, RunningCommand, SiteTarget};
use tokio::time::Instant;

use crate::models::{DaemonKind, Server, Site};
use crate::services::{commands, remote::Remote};
use crate::support::redact::{Redactor, Seams, hide};

/// How long a line that may end with the start of a secret waits for the next one.
const SEAM_WAIT: Duration = Duration::from_millis(250);
/// And how many lines wait behind it at most.
const MOST_WAITING: usize = 500;
const MAX_LINE: usize = 2048;

#[derive(Default, Serialize)]
pub struct Journal {
    lines: VecDeque<Line>,
    cursor: Option<String>,
    missing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub t: Timestamp,
    pub msg: String,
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
    #[serde(rename = "MESSAGE")]
    message: Option<serde_json::Value>,
}

pub async fn read(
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
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote
        .connect_for_poll(&server)
        .await
        .map_err(|_| laravel::abort(502))?;
    let limit = lines.clamp(1, 2000);
    let command = commands::journal_entries(&target, kind, limit, since, connection.agent());
    let running = connection.runner.run(&command).await.map_err(|_| laravel::abort(502))?;
    let cleaner = Cleaner::new(&target, kind, Redactor::for_site(site));
    collect(running, &missing_file(&target, kind), cleaner, limit as usize).await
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
    missing_file: &str,
    mut cleaner: Cleaner,
    limit: usize,
) -> laravel::Result<Journal> {
    let mut log = Journal::default();
    let mut missing_unit = false;
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stderr {
            missing_unit |= line.text == missing_file;
        } else if line.text == "not-found" {
            log.missing = true;
        } else if !line.text.is_empty() {
            if !cleaner.push(&line.text) {
                return Err(laravel::abort(502));
            }
            log.append(cleaner.ready(), limit);
        }
    }
    log.append(cleaner.rest(), limit);
    if !running.wait().await.map_err(|_| laravel::abort(502))?.success() {
        if missing_unit {
            return Ok(Journal {
                missing: true,
                ..Default::default()
            });
        }
        return Err(laravel::abort(502));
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
    seams: Seams,
    waiting: VecDeque<Waiting>,
    next_line: u64,
}

struct Waiting {
    cursor: String,
    t: Timestamp,
    process: String,
    prefix: String,
    lines: Vec<(u64, String, Vec<Range<usize>>)>,
    since: Instant,
    open: bool,
}

impl Cleaner {
    pub fn new(target: &SiteTarget, kind: DaemonKind, redactor: Redactor) -> Self {
        let workers = match kind {
            DaemonKind::Worker => target.worker_units(),
            _ => vec![],
        };
        Self::with(workers, redactor)
    }

    fn with(workers: Vec<String>, redactor: Redactor) -> Self {
        Self {
            redactor,
            workers,
            seams: Seams::default(),
            waiting: VecDeque::new(),
            next_line: 0,
        }
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    pub fn redact_with(&mut self, redactor: Redactor) {
        self.redactor = redactor;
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
            let seam = self.seams.next(&entry.process, *id, text, &self.redactor);
            open_from = seam.open_from;
            for (id, part) in seam.hide {
                let lines = self.waiting.iter_mut().flat_map(|old| &mut old.lines);
                if let Some((_, _, hidden)) = lines.chain(&mut entry.lines).find(|line| line.0 == id) {
                    hidden.push(part);
                }
            }
        }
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
            if first.open && self.waiting.len() <= MOST_WAITING && first.since.elapsed() < SEAM_WAIT {
                break;
            }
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
            Line { t: entry.t, msg }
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
        let process = raw.unit.unwrap_or_default();
        let prefix = if self.workers.len() > 1 {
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
        let lines = message
            .split('\n')
            .map(|line| {
                self.next_line += 1;
                (self.next_line, line.to_owned(), vec![])
            })
            .collect();
        Some(Waiting {
            cursor: raw.cursor,
            t,
            process,
            prefix,
            lines,
            since: Instant::now(),
            open: false,
        })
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
    async fn a_missing_worker_template_is_distinct_from_an_unreadable_journal() {
        let missing = "Error: Missing managed file /etc/systemd/system/shop-worker@.service";
        let failed =
            |message: &str| RunningCommand::finished(vec![OutputLine::stderr(message)], CommandExit { code: Some(1) });
        let cleaner = || Cleaner::with(vec![], Redactor::default());
        assert!(collect(failed(missing), missing, cleaner(), 200).await.unwrap().missing);
        let unreadable = collect(failed("Permission denied"), missing, cleaner(), 200).await;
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
        let log = collect(command, "", Cleaner::with(workers, redactor), 2).await.unwrap();
        assert_eq!(log.lines.len(), 2);
        assert_eq!(log.lines[0].msg, "@2 [redacted] [redacted]");
        assert_eq!(log.lines[1].msg, format!("@1 [redacted] {}", "🐈".repeat(508)));
        assert_eq!(log.lines[1].t.to_string(), "2024-01-01T00:00:00Z");
        assert_eq!(log.cursor.as_deref(), Some("s=a;i=2"));
    }
}
