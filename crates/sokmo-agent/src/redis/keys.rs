//! How many keys a Redis holds beside the cache, the queues and what Horizon keeps: what the app put there itself,
//! such as sessions. Only their number leaves the server, never a name.

use std::collections::HashSet;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::redis::{OtherKeys, RedisQuestion};

use super::client::Reply;
use crate::fastcgi::left;
use crate::host::Host;

/// How many keys Redis names before it serves the app again. That takes a few milliseconds.
const NAMES: &str = "10000";

/// Locks of Laravel. They are in the database of the queue when the cache is in another one, end by themselves, and
/// nobody misses them.
const LOCKS: [&str; 3] = ["framework/schedule-", "laravel_unique_job:", "laravel-queue-overlap:"];

/// So many keys of one database are told apart, in about 20 MB.
const MOST: usize = 1_000_000;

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
        let mut found = Names::new(MOST);
        let seen = each_key(&ask, &database.to_string(), |key| {
            if is_known(key, question) {
                Ok(())
            } else {
                found.add(key)
            }
        });
        // The app can give a key another name during the look.
        others.count += u64::try_from(found.sums.len()).unwrap_or(u64::MAX).min(keys);
        if seen.is_err() {
            others.whole = false;
            break;
        }
    }
    Some(others)
}

/// A look can name a key twice. The sum of a name is enough to know it again.
struct Names {
    /// Each time another one, so that no app can choose names with the same sum.
    start: RandomState,
    sums: HashSet<u64>,
    most: usize,
}

impl Names {
    fn new(most: usize) -> Self {
        Self {
            start: RandomState::new(),
            sums: HashSet::new(),
            most,
        }
    }

    fn add(&mut self, name: &[u8]) -> Result<()> {
        let sum = self.start.hash_one(name);
        ensure!(self.sums.len() < self.most || self.sums.contains(&sum), "Too many keys");
        self.sums.insert(sum);
        Ok(())
    }
}

/// The number of each database and how many keys it has, from `db0:keys=5,expires=0,avg_ttl=0`.
pub fn databases(info: &str) -> Vec<(u16, u64)> {
    let lines = info.lines().filter_map(|line| {
        let (number, rest) = line.strip_prefix("db")?.split_once(":keys=")?;
        Some((number.parse().ok()?, rest.split(',').next()?.parse().ok()?))
    });
    lines.collect()
}

fn each_key(
    ask: &impl Fn(&[&[&str]]) -> Result<Vec<Reply>>,
    database: &str,
    mut found: impl FnMut(&[u8]) -> Result<()>,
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
                found(key)?;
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
    // Every name begins with an empty word.
    let horizon = match question.horizon_prefix.as_deref().filter(|prefix| !prefix.is_empty()) {
        Some(prefix) => key.starts_with(prefix),
        // As in the `config/horizon.php` that comes with it.
        None => key.contains("horizon:"),
    };
    horizon || key.contains("queues:") || LOCKS.iter().any(|lock| key.contains(lock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_counts_once_and_the_memory_has_an_end() {
        let mut names = Names::new(2);
        for name in ["cart", "visits", "cart", "visits"] {
            names.add(name.as_bytes()).unwrap();
        }
        assert!(names.add(b"third").is_err());
        assert_eq!(names.sums.len(), 2);
    }
}
