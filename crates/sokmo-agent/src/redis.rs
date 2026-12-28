//! A Redis for one site: its own Valkey, as the site's user, on a socket.
//!
//! The jobs `set_redis` and `remove_redis` change it, and the removal of a site takes it away. What a site has
//! stands in a file beside its record. A server without that has nothing of this, and its sites keep their files.

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::JobProblem;
use sokmo_engine::redis::{self, RedisQuestion, RedisStatus};

use crate::SYSTEMCTL;
use crate::host::{self, Host, Lock};
use crate::php::Php;
use crate::registry::{self, Record};
use crate::{change, horizon, php};

pub mod client;
mod jobs;
mod keys;
mod mend;
mod packages;
mod remove;
mod set;
mod settle;

pub use mend::mend;
pub use packages::{RAISE, raise_if_due};
pub use remove::{remove, take_away};
pub use set::{Wanted, set};
pub use settle::settle;

/// For a question that Redis answers at once.
const SOON: Duration = Duration::from_secs(5);

/// For the count of the jobs in a status. A panel waits for it. A million keys take about a second.
const JOBS: Duration = Duration::from_secs(2);

/// For the count of the other keys, which can end with "at least".
const OTHERS: Duration = Duration::from_secs(1);

pub fn execute(host: &impl Host, args: &[&str], data: &[u8], owner: Option<&str>) -> Result<()> {
    match args {
        ["status", id] => {
            let id = id.parse()?;
            let question = question(data)?;
            host.check_directory("/var/lib/sokmo")?;
            host.check_directory(registry::DIR)?;
            registry::check_parents()?;
            let records = host.records()?;
            crate::same_owner(host, &records, id, owner)?;
            crate::say(&status(host, &records, id, question.as_ref())?)
        }
        ["raise"] if data.is_empty() => packages::raise(host, &Php::new(host, Duration::from_secs(10 * 60))),
        _ => bail!("Unknown operation"),
    }
}

/// An older panel asks without one.
fn question(data: &[u8]) -> Result<Option<RedisQuestion>> {
    if data.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(data).context("Invalid question")?))
}

/// What the site has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    limit_mb: u32,
    /// Its removal has begun, and nothing in it counts any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removing: bool,
}

impl Kept {
    fn read(host: &impl Host, id: u64) -> Result<Option<Self>> {
        let text = host.config(&registry::redis_path(id))?;
        text.map(|text| serde_json::from_str(&text).context("Cannot read what Redis the site has"))
            .transpose()
    }

    fn save(self, host: &impl Host, id: u64) -> Result<()> {
        host.save(&registry::redis_path(id), &serde_json::to_vec(&self)?)
    }
}

/// The limits of every Redis on the server, by site.
fn limits(host: &impl Host) -> Result<Vec<(u64, u32)>> {
    // Most servers have none, and then nobody looks further.
    if !host.exists(packages::OURS)? {
        return Ok(Vec::new());
    }
    let mut limits = Vec::new();
    for name in host.names(registry::DIR)? {
        if let Some(id) = name.strip_suffix(".redis").and_then(|id| id.parse().ok())
            && let Some(kept) = Kept::read(host, id)?
        {
            limits.push((id, kept.limit_mb));
        }
    }
    Ok(limits)
}

/// What the PHP sites leave free, in MiB. See [`sokmo_engine::php::room::PhpRoom::beside_redis`].
pub fn kept_free(host: &impl Host) -> Result<u64> {
    Ok(limits(host)?.iter().map(|(_, limit)| redis::kept_free(*limit)).sum())
}

/// The site as it is now. The caller has its locks when it changes something.
fn find(host: &impl Host, id: u64, owner: &str) -> Result<(Record, SiteTarget)> {
    ensure!(!host.exists(&registry::removing(id))?, JobProblem::SiteChanged);
    let record = host
        .records()?
        .into_iter()
        .find(|record| record.site.id == id && record.site.owner == owner)
        .context(JobProblem::SiteChanged)?;
    let site = record.site.target()?;
    site.validate()?;
    host::account(host, &site.user, Some(record.uid), None, false)?;
    Ok((record, site))
}

/// Before a job begins, so that a request that can never work leaves no job.
pub fn check(host: &impl Host, id: u64, owner: &str) -> Result<()> {
    php::supported(host)?;
    let (_, site) = find(host, id, owner)?;
    ensure!(!change::busy(host, &site)?, JobProblem::SiteBusy);
    Ok(())
}

/// The site, held for a change of its Redis: with the lock of this site alone, so a slow start or stop of Redis
/// keeps no other site waiting. Only the last count and the stop of a removal do. `quick` works with the locks of all sites.
fn hold<T>(
    host: &impl Host,
    id: u64,
    owner: &str,
    quick: impl FnOnce(&Record, &SiteTarget) -> Result<T>,
) -> Result<(Lock, Record, SiteTarget, T)> {
    let own = host::own_lock(host, id)?;
    let _all = host::site_locks(host)?;
    let (record, site) = find(host, id, owner)?;
    ensure!(!change::busy(host, &site)?, JobProblem::SiteBusy);
    let done = quick(&record, &site)?;
    Ok((own, record, site, done))
}

/// How the processes of PHP share the memory follows from the limits. A site that is busy now follows in a few
/// minutes, and none of it changes what the job did.
fn share_memory(host: &impl Host) {
    let shared = host::site_locks(host).and_then(|_all| change::share_memory(host, None));
    if let Err(error) = shared {
        eprintln!("Cannot share the memory between the PHP sites: {error:#}");
    }
}

/// What a running Redis says of itself.
struct Told {
    version: String,
    used: u64,
    limit: u64,
}

fn ask(host: &impl Host, slug: &str, owner: u32) -> Result<Told> {
    let answers = host.redis(&redis::socket(slug), owner, &[&["PING"], &["INFO"]], SOON)?;
    let [pong, info] = answers.as_slice() else {
        bail!("No answer")
    };
    ensure!(pong.text()? == "PONG", "Not the answer to PING");
    let info = info.text()?;
    let value = |name: &str| info.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
    // It names the version of Redis that it stands in for too.
    let version = value("valkey_version").context("No version")?;
    ensure!(
        version.len() <= 20 && version.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.'),
        "Not a version"
    );
    Ok(Told {
        version: version.into(),
        used: value("used_memory").context("No memory")?.parse()?,
        limit: value("maxmemory").context("No limit")?.parse()?,
    })
}

/// Starts it when it is down, and after a restart of the server it comes by itself.
fn start(host: &impl Host, slug: &str) -> Result<()> {
    let unit = redis::unit(slug);
    let enabled = host.run(SYSTEMCTL, &["is-enabled", &unit], &[], &[0, 1, 4])?;
    if enabled.trim() != "enabled" || !runs(host, slug)? {
        host.exec(SYSTEMCTL, &["enable", "--now", &unit])?;
    }
    Ok(())
}

/// One command that Redis answers with `OK`.
fn tell(host: &impl Host, slug: &str, owner: u32, command: &[&str]) -> Result<()> {
    let answers = host.redis(&redis::socket(slug), owner, &[command], SOON)?;
    ensure!(
        matches!(answers.as_slice(), [answer] if answer.text()? == "OK"),
        "Redis did not say OK"
    );
    Ok(())
}

fn set_limit(host: &impl Host, slug: &str, owner: u32, limit_mb: u32) -> Result<()> {
    tell(
        host,
        slug,
        owner,
        &["CONFIG", "SET", "maxmemory", &format!("{limit_mb}mb")],
    )
}

fn runs(host: &impl Host, slug: &str) -> Result<bool> {
    let state = host.run(SYSTEMCTL, &["is-active", &redis::unit(slug)], &[], &[0, 3, 4])?;
    Ok(state.trim() == "active")
}

fn status(host: &impl Host, records: &[Record], id: u64, question: Option<&RedisQuestion>) -> Result<RedisStatus> {
    let record = records
        .iter()
        .find(|record| record.site.id == id)
        .context("Unregistered site")?;
    let site = record.site.target()?;
    let horizon = horizon::status(host, &site);
    let Some(kept) = Kept::read(host, id)? else {
        return Ok(RedisStatus {
            horizon,
            ..RedisStatus::default()
        });
    };
    let Ok(told) = ask(host, site.slug(), record.uid) else {
        return Ok(RedisStatus {
            stopped: !runs(host, site.slug()).unwrap_or(true),
            limit_bytes: Some(u64::from(kept.limit_mb) << 20),
            removing: kept.removing,
            horizon,
            ..RedisStatus::default()
        });
    };
    let socket = redis::socket(site.slug());
    let cache = question.and_then(|question| question.cache_database);
    let queues = jobs::by_queue(host, &socket, record.uid, jobs::For::Status { cache }, JOBS).ok();
    Ok(RedisStatus {
        running: true,
        stopped: false,
        removing: kept.removing,
        version: Some(told.version),
        used_bytes: Some(told.used),
        limit_bytes: Some(told.limit),
        jobs: queues.as_deref().map(jobs::all),
        queues,
        others: question.and_then(|question| keys::others(host, &socket, record.uid, question, OTHERS)),
        horizon,
    })
}

/// `<site>-redis.service`
fn site_of(unit: &str) -> Option<&str> {
    unit.strip_suffix("-redis.service").filter(|slug| !slug.is_empty())
}

/// After an update: the workers end first, then Redis starts again, and then the workers. A worker first finishes
/// its job, so nobody waits here. `false` when the unit is not the Redis of a site.
pub fn restart(host: &impl Host, unit: &str) -> Result<bool> {
    let Some(slug) = site_of(unit) else { return Ok(false) };
    if !host.exists(&redis::unit_path(slug))? {
        return Ok(false);
    }
    let pattern = format!("{slug}-worker@*.service");
    let workers = host.exec(SYSTEMCTL, &["list-units", "--plain", "--no-legend", "--", &pattern])?;
    // systemctl asks for one after the other, and a pattern last. Redis would end at once when it came first. As
    // the last one it waits for the workers that are ending, because systemd stops them before it.
    let mut args = vec!["--no-block", "try-restart"];
    args.extend(workers.lines().filter_map(|line| line.split_ascii_whitespace().next()));
    args.push(unit);
    host.exec(SYSTEMCTL, &args)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
