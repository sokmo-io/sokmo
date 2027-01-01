//! What the example servers of a demo would answer. No server is asked: there is none.

use laravel::time::{Timestamp, ToSpan};

use serde_json::json;
use sokmo_engine::agent::follow;
use sokmo_engine::{OutputLine, OutputStream, RunningCommand};
use tokio::sync::{mpsc, oneshot};

use crate::actions::site_domains::{DomainCheck, Seen};
use crate::actions::site_logs::{Journal, Line};
use crate::config::sokmo::Sokmo;
use crate::models::{DaemonKind, User};
use crate::services::dns;
use crate::services::site_data::Report;

const CURSOR: &str = "s=example;i=1";

const REQUESTS: [(&str, &str); 6] = [
    ("GET /", "200"),
    ("GET /products", "200"),
    ("GET /products/42", "200"),
    ("POST /cart", "303"),
    ("GET /up", "200"),
    ("GET /old-page", "404"),
];
const DOMAINS: [&str; 3] = ["shop", "api", "admin"];
const JOBS: [&str; 3] = ["SendOrderReceipt", "UpdateStock", "ResizeProductPhoto"];

/// The owner of the example team (`database/seeders/demo.rs`). Nobody can own an address at example.com, so a
/// panel with real people is never a demo.
const OWNER: &str = "asyraf@example.com";

/// Who everybody is in a demo. None on every other panel, also when it has the setting by mistake.
pub async fn owner() -> laravel::Result<Option<User>> {
    if !laravel::config().section::<Sokmo>().demo {
        return Ok(None);
    }
    // Boxed, because the steps of every page call it and share their stack with it.
    Box::pin(User::first_where(User::email.eq(OWNER))).await
}

/// An hour of a quiet log. Nothing comes after it.
pub fn journal(kind: DaemonKind, since: Option<&str>) -> Journal {
    let lines = match since {
        Some(_) => Vec::new(),
        None => (0..60_i64).rev().filter_map(|minutes| line(kind, minutes)).collect(),
    };
    Journal::example(lines, CURSOR)
}

fn line(kind: DaemonKind, minutes: i64) -> Option<Line> {
    let (n, ms) = (minutes.unsigned_abs() as usize, 4 + minutes * 7 % 23);
    let msg = match kind {
        DaemonKind::Web => {
            let (request, status) = REQUESTS[n % REQUESTS.len()];
            format!("{request} {status} {ms} ms")
        }
        DaemonKind::Worker => format!("{} done in {} ms", JOBS[n % JOBS.len()], ms * 9),
        DaemonKind::Scheduler => "No scheduled task is due.".to_owned(),
        DaemonKind::Unknown => return None,
    };
    Some(Line {
        t: Timestamp::now() - minutes.minutes(),
        msg,
        level: None,
    })
}

/// What the database of an example site says about itself or its queue.
pub fn report(report: &Report) -> serde_json::Value {
    match report {
        Report::Database => json!({
            "version": 18, "bytes": 86_400_000, "connections": 6, "tables": 24,
            "largest": [
                {"name": "order_items", "bytes": 31_200_000}, {"name": "orders", "bytes": 18_700_000},
                {"name": "products", "bytes": 9_400_000}, {"name": "users", "bytes": 5_100_000},
                {"name": "sessions", "bytes": 2_300_000},
            ],
        }),
        Report::Queue => json!({
            "state": "ready", "missing_tables": [], "origins": [], "failed": [],
            "queues": [{"queue": "default", "pending": 3, "reserved": 1, "failed": 0, "oldest_seconds": 4}],
        }),
    }
}

fn certificate(hours: i64) -> String {
    let name = DOMAINS[hours.unsigned_abs() as usize % DOMAINS.len()];
    format!("The certificate of {name}.example.com is good.")
}

/// The newest lines of a log of an example server.
pub fn server_journal() -> Journal {
    let lines = (0..12_i64)
        .rev()
        .map(|hours| Line {
            t: Timestamp::now() - hours.hours(),
            msg: certificate(hours),
            level: None,
        })
        .collect();
    Journal::example(lines, CURSOR)
}

/// The same log for who watches it: what was written, and nothing after it while somebody looks.
pub fn follow_server(after: Option<&str>) -> RunningCommand {
    let out = |text: String| OutputLine {
        stream: OutputStream::Stdout,
        text,
        cut: false,
    };
    let mut lines = Vec::new();
    if after.is_none() {
        lines.extend((0..12_i64).rev().map(|hours| {
            let at = Timestamp::now() - hours.hours();
            let entry = json!({
                "__CURSOR": format!("s=example;i={}", 12 - hours),
                "__REALTIME_TIMESTAMP": at.as_microsecond().to_string(),
                "MESSAGE": certificate(hours),
            });
            out(entry.to_string())
        }));
    }
    lines.push(out(follow::FOLLOWING.to_owned()));
    let (sender, receiver) = mpsc::channel(lines.len());
    let (ended, exit) = oneshot::channel();
    laravel::task::spawn(async move {
        for line in lines {
            if sender.send(line).await.is_err() {
                return;
            }
        }
        sender.closed().await;
        drop(ended);
    });
    RunningCommand::new(receiver, exit)
}

/// A domain that leads to the server and answers there.
pub fn domain(name: String, server: &dns::Addresses) -> DomainCheck {
    let found = dns::DnsStatus::new(&name, Vec::new(), server);
    DomainCheck {
        state: Seen::Live,
        behind: None,
        hidden: false,
        addresses: vec![found.value],
        record_type: found.record_type,
        value: found.value,
        records: found.records,
        wrong: Vec::new(),
        advice: None,
        certificate: None,
        name,
    }
}
