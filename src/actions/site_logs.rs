use std::collections::VecDeque;

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::{OutputStream, RunningCommand};

use crate::models::{DaemonKind, Server, Site};
use crate::services::{commands, remote::Remote};
use crate::support::redact::Redactor;

#[derive(Default, Serialize)]
pub struct Journal {
    lines: VecDeque<Line>,
    cursor: Option<String>,
    missing: bool,
}

#[derive(Serialize)]
struct Line {
    t: Timestamp,
    msg: String,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "__CURSOR")]
    cursor: String,
    #[serde(rename = "__REALTIME_TIMESTAMP")]
    micros: String,
    #[serde(rename = "_SYSTEMD_UNIT")]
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
    let workers = if kind == DaemonKind::Worker {
        target.worker_units()
    } else {
        vec![]
    };
    let unit = match kind {
        DaemonKind::Scheduler => target.scheduler_unit(),
        _ => kind.unit_name(target.slug()),
    };
    collect(running, &unit, &workers, &Redactor::for_site(site), limit as usize).await
}

async fn collect(
    mut running: RunningCommand,
    unit: &str,
    workers: &[String],
    redactor: &Redactor,
    limit: usize,
) -> laravel::Result<Journal> {
    let mut log = Journal::default();
    // A missing managed file stops the agent's registration check before journalctl runs.
    let missing_file = format!("Error: Missing managed file /etc/systemd/system/{unit}");
    let mut missing_unit = false;
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stderr {
            missing_unit |= line.text == missing_file;
            continue;
        }
        if line.text.is_empty() {
            continue;
        }
        if line.text == "not-found" {
            log.missing = true;
            continue;
        }
        let entry: Entry = serde_json::from_str(&line.text).map_err(|_| laravel::abort(502))?;
        let prefix = if workers.len() > 1 {
            let index = workers
                .iter()
                .position(|unit| Some(unit) == entry.unit.as_ref())
                .ok_or_else(|| laravel::abort(502))?;
            format!("@{} ", index + 1)
        } else {
            String::new()
        };
        log.append(entry, &prefix, redactor, limit)?;
    }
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
    fn append(&mut self, entry: Entry, prefix: &str, redactor: &Redactor, limit: usize) -> laravel::Result<()> {
        if !sokmo_engine::agent::valid_journal_cursor(&entry.cursor) {
            return Err(laravel::abort(502));
        }
        let t = entry
            .micros
            .parse()
            .ok()
            .and_then(|us| Timestamp::from_microsecond(us).ok())
            .ok_or_else(|| laravel::abort(502))?;
        // journalctl encodes non-printable fields as byte arrays and oversized fields as null.
        let message = match entry.message {
            Some(serde_json::Value::String(text)) => text,
            Some(bytes @ serde_json::Value::Array(_)) => {
                let bytes = serde_json::from_value::<Vec<u8>>(bytes).map_err(|_| laravel::abort(502))?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            _ => "[Journal message omitted]".to_owned(),
        };
        for line in message.split('\n') {
            let mut msg = format!("{prefix}{}", redactor.redact(line));
            msg.truncate(msg.floor_char_boundary(2048));
            if self.lines.len() == limit {
                self.lines.pop_front();
            }
            self.lines.push_back(Line { t, msg });
        }
        self.cursor = Some(entry.cursor);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sokmo_engine::{CommandExit, OutputLine};

    #[tokio::test]
    async fn a_missing_worker_template_is_distinct_from_an_unreadable_journal() {
        let unit = "shop-worker@.service";
        let failed =
            |message: &str| RunningCommand::finished(vec![OutputLine::stderr(message)], CommandExit { code: Some(1) });
        let redactor = Redactor::default();
        let command = failed("Error: Missing managed file /etc/systemd/system/shop-worker@.service");
        assert!(collect(command, unit, &[], &redactor, 200).await.unwrap().missing);
        assert!(
            collect(failed("Permission denied"), unit, &[], &redactor, 200)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_journal_keeps_the_redacted_tail_and_the_last_cursor() {
        let redactor =
            Redactor::for_environment("TOKEN=private-key\nDATABASE_URL=postgres://user:pa%2Fss@localhost/db");
        let entry = |cursor: &str, unit: &str, message: &str| {
            OutputLine::stdout(
                serde_json::json!({
                    "__CURSOR": cursor, "__REALTIME_TIMESTAMP": "1704067200000000",
                    "_SYSTEMD_UNIT": unit, "MESSAGE": message,
                })
                .to_string(),
            )
        };
        let output = vec![
            OutputLine::stderr("private-key"),
            entry("s=a;i=1", "worker@2", "old\nprivate-key pa/ss"),
            entry("s=a;i=2", "worker@1", &format!("pa%2Fss {}", "🐈".repeat(600))),
        ];
        let command = RunningCommand::finished(output, CommandExit { code: Some(0) });
        let log = collect(
            command,
            "worker@",
            &["worker@1".into(), "worker@2".into()],
            &redactor,
            2,
        )
        .await
        .unwrap();
        assert_eq!(log.lines.len(), 2);
        assert_eq!(log.lines[0].msg, "@2 [redacted] [redacted]");
        assert_eq!(log.lines[1].msg, format!("@1 [redacted] {}", "🐈".repeat(508)));
        assert_eq!(log.lines[1].t.to_string(), "2024-01-01T00:00:00Z");
        assert_eq!(log.cursor.as_deref(), Some("s=a;i=2"));
    }
}
