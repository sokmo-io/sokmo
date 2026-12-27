//! Counts the jobs of a site in its Redis. Laravel keeps each queue in a list and two sorted sets, for the jobs
//! that are for later and those that are being worked on. The names before `queues:` belong to the app.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use super::client::Reply;
use crate::fastcgi::left;
use crate::host::Host;

/// How many keys Redis looks at before it serves the app again. That takes about a millisecond.
const LOOKS_AT: &str = "10000";

pub fn count(host: &impl Host, socket: &str, owner: u32, limit: Duration) -> Result<u64> {
    let give_up = Instant::now() + limit;
    let ask = |commands: &[&[&str]]| host.redis(socket, owner, commands, left(give_up)?);
    let info = ask(&[&["INFO", "keyspace"]])?;
    let info = info.first().context("No answer")?.text()?;
    // `db0:keys=5,expires=0,avg_ttl=0`
    let databases = info.lines().filter_map(|line| {
        let number = line.strip_prefix("db")?.split(':').next()?;
        number.parse::<u16>().ok()
    });
    let mut total: u64 = 0;
    for database in databases.map(|number| number.to_string()) {
        let choose: &[&str] = &["SELECT", &database];
        for (kind, size) in [("list", "LLEN"), ("zset", "ZCARD")] {
            // A look can name a key twice.
            let mut keys = BTreeSet::new();
            let mut cursor = "0".to_owned();
            loop {
                let look = ["SCAN", &cursor, "MATCH", "*queues:*", "COUNT", LOOKS_AT, "TYPE", kind];
                let answer = ask(&[choose, &look])?;
                let Some(Reply::List(parts)) = answer.get(1) else {
                    bail!("Redis gave no list")
                };
                let [next, Reply::List(found)] = parts.as_slice() else {
                    bail!("Redis gave no list")
                };
                let found = found.iter().filter_map(|key| key.text().ok());
                keys.extend(found.filter(|key| has_jobs(key, kind)).map(str::to_owned));
                next.text()?.clone_into(&mut cursor);
                if cursor == "0" {
                    break;
                }
            }
            let mut keys: Vec<_> = keys.iter().map(String::as_str).collect();
            let doubtful: Vec<_> = keys.extract_if(.., |key| may_wake(key)).collect();
            for key in doubtful {
                let ends = ask(&[choose, &["LINDEX", key, "0"], &["LINDEX", key, "-1"]])?;
                // A job is JSON.
                if ends.iter().skip(1).any(|end| *end != Reply::Text("1".into())) {
                    keys.push(key);
                }
            }
            for some in keys.chunks(1000) {
                let sizes: Vec<_> = some.iter().map(|key| [size, key]).collect();
                let mut commands = vec![choose];
                commands.extend(sizes.iter().map(<[&str; 2]>::as_slice));
                for answer in ask(&commands)?.iter().skip(1) {
                    let Reply::Number(jobs) = answer else {
                        bail!("Redis gave no number")
                    };
                    total = total.saturating_add(u64::try_from(*jobs)?);
                }
            }
        }
    }
    Ok(total)
}

/// `queues:<name>`, `queues:<name>:delayed` and `queues:<name>:reserved`.
fn has_jobs(key: &str, kind: &str) -> bool {
    kind == "list" || key.ends_with(":delayed") || key.ends_with(":reserved")
}

/// The list `queues:<name>:notify` only wakes the workers, and has a `1` for each job. But a queue can be named
/// `notify` or `mail:notify`, so the name alone does not say it.
fn may_wake(key: &str) -> bool {
    let name = key
        .rsplit_once("queues:")
        .and_then(|(_, rest)| rest.strip_suffix(":notify"));
    name.is_some_and(|name| !name.is_empty())
}
