//! How many keys a Redis holds beside the cache, the queues and what Horizon keeps: what the app put there itself,
//! such as sessions. Only their number leaves the server, never a name.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sokmo_engine::redis::{OtherKeys, RedisQuestion};

use super::client::Reply;
use crate::fastcgi::left;
use crate::host::Host;

/// How many keys Redis names before it serves the app again. That takes a few milliseconds.
const NAMES: &str = "10000";

/// Locks of Laravel. They are in the database of the queue when the cache is in another one, end by themselves, and
/// nobody misses them.
const LOCKS: [&str; 3] = ["framework/schedule-", "laravel_unique_job:", "laravel-queue-overlap:"];

/// `None` when Redis did not answer. With `whole: false` there are at least so many.
pub fn others(
    host: &impl Host,
    socket: &str,
    owner: u32,
    question: &RedisQuestion,
    limit: Duration,
) -> Option<OtherKeys> {
    let give_up = Instant::now() + limit;
    let ask = |commands: &[&[&str]]| host.redis(socket, owner, commands, left(give_up)?);
    let info = ask(&[&["INFO", "keyspace"]]).ok()?;
    let mut others = OtherKeys { count: 0, whole: true };
    for (database, keys) in databases(info.first()?.text().ok()?) {
        if question.cache_database == Some(database) {
            continue;
        }
        let mut found = 0;
        let seen = each_key(&ask, &database.to_string(), |key| {
            found += u64::from(!is_known(key, question));
        });
        // A look can name a key twice.
        others.count += found.min(keys);
        if seen.is_err() {
            others.whole = false;
            break;
        }
    }
    Some(others)
}

/// `db0:keys=5,expires=0,avg_ttl=0`
fn databases(info: &str) -> Vec<(u16, u64)> {
    let lines = info.lines().filter_map(|line| {
        let (number, rest) = line.strip_prefix("db")?.split_once(":keys=")?;
        Some((number.parse().ok()?, rest.split(',').next()?.parse().ok()?))
    });
    lines.collect()
}

fn each_key(
    ask: &impl Fn(&[&[&str]]) -> Result<Vec<Reply>>,
    database: &str,
    mut found: impl FnMut(&[u8]),
) -> Result<()> {
    let mut cursor = "0".to_owned();
    loop {
        let answer = ask(&[&["SELECT", database], &["SCAN", &cursor, "COUNT", NAMES]])?;
        let Some(Reply::List(parts)) = answer.get(1) else {
            bail!("Redis gave no list")
        };
        let [next, Reply::List(keys)] = parts.as_slice() else {
            bail!("Redis gave no list")
        };
        for key in keys {
            if let Reply::Text(key) = key {
                found(key);
            }
        }
        next.text().context("No cursor")?.clone_into(&mut cursor);
        if cursor == "0" {
            return Ok(());
        }
    }
}

/// Of the queues, of Horizon or a lock of Laravel.
fn is_known(key: &[u8], question: &RedisQuestion) -> bool {
    // A key can have any bytes.
    let Ok(key) = std::str::from_utf8(key) else {
        return false;
    };
    let horizon = match &question.horizon_prefix {
        Some(prefix) => key.starts_with(prefix.as_str()),
        // As in the `config/horizon.php` that comes with it.
        None => key.contains("horizon:"),
    };
    horizon || key.contains("queues:") || LOCKS.iter().any(|lock| key.contains(lock))
}
