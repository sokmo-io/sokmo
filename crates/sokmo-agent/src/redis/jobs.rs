//! Counts the jobs of a site in its Redis. Laravel keeps each queue in a list and two sorted sets, for the jobs
//! that are for later and those that are being worked on. The names before `queues:` belong to the app.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::is_queue_name;
use sokmo_engine::redis::{MOST_QUEUES, QueueJobs};

use super::client::Reply;
use crate::fastcgi::left;
use crate::host::Host;

/// How many keys Redis looks at before it serves the app again. That takes about a millisecond.
const LOOKS_AT: &str = "10000";

/// How many entries of one list Redis tells at once.
const ENTRIES: usize = 10_000;

/// What a count is for.
#[derive(Clone, Copy)]
pub enum For {
    /// People read it. Nobody looks into the database that has only the cache, which is often the largest.
    Status { cache: Option<u16> },
    /// Without a job all of it goes. So what is not sure counts as a job.
    Removal,
}

/// The jobs of all these queues.
pub fn all(queues: &[QueueJobs]) -> u64 {
    queues.iter().map(QueueJobs::jobs).fold(0, u64::saturating_add)
}

/// Those with the most jobs first. The names come from the app, so one that no worker could look at is not told.
pub fn by_queue(host: &impl Host, socket: &str, owner: u32, what: For, limit: Duration) -> Result<Vec<QueueJobs>> {
    let give_up = Instant::now() + limit;
    let ask = |commands: &[&[&str]]| host.redis(socket, owner, commands, left(give_up)?);
    let info = ask(&[&["INFO", "keyspace"]])?;
    let info = info.first().context("No answer")?.text()?;
    let (cache, sure) = match what {
        For::Status { cache } => (cache, false),
        For::Removal => (None, true),
    };
    let databases = super::keys::databases(info).into_iter().map(|(number, _)| number);
    let databases = databases.filter(|number| cache != Some(*number));
    let mut queues: BTreeMap<Option<String>, QueueJobs> = BTreeMap::new();
    for database in databases.map(|number| number.to_string()) {
        let choose: &[&str] = &["SELECT", &database];
        let names = names(&ask, choose)?;
        let mut keys = Vec::new();
        for some in names.iter().map(String::as_str).collect::<Vec<_>>().chunks(1000) {
            for (key, kind) in some.iter().zip(of_each(&ask, choose, "TYPE", some)?) {
                let kind = kind.text()?.to_owned();
                if has_jobs(key, &kind) && !(kind == "list" && only_wakes(&ask, choose, key, sure)?) {
                    keys.push((*key, kind));
                }
            }
        }
        for (size, kind) in [("LLEN", "list"), ("ZCARD", "zset")] {
            let keys: Vec<_> = keys.iter().filter(|(_, is)| is == kind).map(|(key, _)| *key).collect();
            for some in keys.chunks(1000) {
                for (key, answer) in some.iter().zip(of_each(&ask, choose, size, some)?) {
                    let Reply::Number(jobs) = answer else {
                        bail!("Redis gave no number")
                    };
                    add(&mut queues, key, kind, u64::try_from(jobs)?);
                }
            }
        }
    }
    Ok(largest(queues))
}

/// The names of an app's queues together, in bytes. Most apps have less than a hundred of them.
const MOST: usize = 16 * 1024 * 1024;

/// Every name with `queues:` in a database, or at least each that can have jobs.
fn names(ask: &impl Fn(&[&[&str]]) -> Result<Vec<Reply>>, choose: &[&str]) -> Result<BTreeSet<String>> {
    // One look at a million names is quicker than one for each type, and most often it does.
    let mut keys = BTreeSet::new();
    if look(ask, choose, ["*queues:*", "COUNT", LOOKS_AT], None, &mut keys).is_ok() {
        return Ok(keys);
    }
    // The app has many long names that are no queue. Then Redis leaves them out itself, in smaller steps.
    keys.clear();
    for (names, kind) in [
        ("*queues:*", "list"),
        ("*queues:*delayed", "zset"),
        ("*queues:*reserved", "zset"),
    ] {
        look(ask, choose, [names, "COUNT", "1000"], Some(kind), &mut keys)?;
    }
    Ok(keys)
}

/// A look can name a key twice.
fn look(
    ask: &impl Fn(&[&[&str]]) -> Result<Vec<Reply>>,
    choose: &[&str],
    [names, count, looks_at]: [&str; 3],
    kind: Option<&str>,
    keys: &mut BTreeSet<String>,
) -> Result<()> {
    let mut cursor = "0".to_owned();
    let mut size = 0;
    loop {
        let mut words = vec!["SCAN", &cursor, "MATCH", names, count, looks_at];
        words.extend(kind.map(|kind| ["TYPE", kind]).into_iter().flatten());
        let answer = ask(&[choose, &words])?;
        let Some(Reply::List(parts)) = answer.get(1) else {
            bail!("Redis gave no list")
        };
        let [next, Reply::List(found)] = parts.as_slice() else {
            bail!("Redis gave no list")
        };
        let found = found.iter().filter_map(|key| key.text().ok());
        for key in found.filter(|key| kind.is_none_or(|kind| has_jobs(key, kind))) {
            size += key.len();
            keys.insert(key.to_owned());
        }
        ensure!(size <= MOST, "The names of the queues are too long");
        next.text()?.clone_into(&mut cursor);
        if cursor == "0" {
            return Ok(());
        }
    }
}

/// One command for each of these keys, and its answers.
fn of_each(
    ask: &impl Fn(&[&[&str]]) -> Result<Vec<Reply>>,
    choose: &[&str],
    command: &str,
    keys: &[&str],
) -> Result<Vec<Reply>> {
    let each: Vec<_> = keys.iter().map(|key| [command, key]).collect();
    let mut commands = vec![choose];
    commands.extend(each.iter().map(<[&str; 2]>::as_slice));
    let mut answers = ask(&commands)?;
    Ok(answers.split_off(1))
}

/// Whether this list has no jobs and only wakes the workers. With `sure`, after a look at all of it.
fn only_wakes(ask: &impl Fn(&[&[&str]]) -> Result<Vec<Reply>>, choose: &[&str], key: &str, sure: bool) -> Result<bool> {
    if !may_wake(key) {
        return Ok(false);
    }
    let ends = ask(&[choose, &["LINDEX", key, "0"], &["LINDEX", key, "-1"]])?;
    // A job is JSON.
    let wakes = |entry: &Reply| *entry == Reply::Text("1".into());
    if !ends.iter().skip(1).all(wakes) {
        return Ok(false);
    }
    // Jobs of a queue with such a name can stand between two that only wake.
    for first in (0..).step_by(ENTRIES).take_while(|_| sure) {
        let (from, to) = (first.to_string(), (first + ENTRIES - 1).to_string());
        // Entries that are too long for an answer are no marks.
        let Ok(answer) = ask(&[choose, &["LRANGE", key, &from, &to]]) else {
            return Ok(false);
        };
        let Some(Reply::List(entries)) = answer.get(1) else {
            bail!("Redis gave no list")
        };
        if !entries.iter().all(wakes) {
            return Ok(false);
        }
        if entries.len() < ENTRIES {
            break;
        }
    }
    Ok(true)
}

fn add(queues: &mut BTreeMap<Option<String>, QueueJobs>, key: &str, kind: &str, jobs: u64) {
    // The end first: a queue can be named `myqueues`, and `myqueues:delayed` has the word before a queue in it.
    let (key, later) = match kind {
        "list" => (key, None),
        _ => match key.strip_suffix(":delayed") {
            Some(key) => (key, Some(true)),
            None => (key.strip_suffix(":reserved").unwrap_or(key), Some(false)),
        },
    };
    let name = key.rsplit_once("queues:").map(|(_, name)| name);
    let name = name.filter(|name| is_queue_name(name)).map(str::to_owned);
    let queue = queues.entry(name).or_default();
    let count = match later {
        None => &mut queue.waiting,
        Some(true) => &mut queue.later,
        Some(false) => &mut queue.working,
    };
    *count = count.saturating_add(jobs);
}

fn largest(mut queues: BTreeMap<Option<String>, QueueJobs>) -> Vec<QueueJobs> {
    let mut rest = queues.remove(&None).unwrap_or_default();
    let named = queues.into_iter().map(|(name, queue)| QueueJobs { name, ..queue });
    let mut named: Vec<_> = named.filter(|queue| queue.jobs() > 0).collect();
    named.sort_by_key(|queue| std::cmp::Reverse(queue.jobs()));
    for queue in named.drain(named.len().min(MOST_QUEUES)..) {
        rest.waiting = rest.waiting.saturating_add(queue.waiting);
        rest.later = rest.later.saturating_add(queue.later);
        rest.working = rest.working.saturating_add(queue.working);
    }
    named.extend((rest.jobs() > 0).then_some(rest));
    named
}

/// `queues:<name>`, `queues:<name>:delayed` and `queues:<name>:reserved`.
fn has_jobs(key: &str, kind: &str) -> bool {
    kind == "list" || (kind == "zset" && (key.ends_with(":delayed") || key.ends_with(":reserved")))
}

/// The list `queues:<name>:notify` only wakes the workers, and has a `1` for each job. But a queue can be named
/// `notify` or `mail:notify`, so the name alone does not say it.
fn may_wake(key: &str) -> bool {
    let queue = key.strip_suffix(":notify").and_then(|key| key.rsplit_once("queues:"));
    queue.is_some_and(|(_, name)| !name.is_empty())
}
