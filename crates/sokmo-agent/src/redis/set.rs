//! `set_redis`: gives a site a Redis, or the one it has another limit. The same request again changes nothing more,
//! and one that was cut off goes on.

use anyhow::{Result, ensure};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::JobProblem;
use sokmo_engine::redis::{self, RedisReady};
use sokmo_engine::restore::Space;

use super::{Kept, Told, ask, hold, limits, packages, remove, set_limit, share_memory, start};
use crate::SYSTEMCTL;
use crate::change;
use crate::host::Host;
use crate::php::{self, Php};
use crate::registry::{self, Record};
use crate::system::{Tuning, install_files};

const MIB: u64 = 1024 * 1024;

/// The packages and what they need, with room for the download.
const PROGRAM: u64 = 64;

/// How often to look whether Redis threw enough away for a smaller limit: for 10 seconds. It removes over 100,000 keys
/// in one.
const LOOKS: u32 = 100;

pub struct Wanted<'a> {
    pub site: u64,
    pub owner: &'a str,
    pub limit_mb: u32,
}

pub fn set(
    host: &impl Host,
    php: &Php<'_, impl Host>,
    wanted: &Wanted,
    space: &mut Option<Space>,
) -> Result<RedisReady> {
    let (_, site) = registry::for_job(host, wanted.site, wanted.owner)?;
    refuse(host, wanted, &site, space)?;
    packages::install(host, php).map_err(php::with_reason)?;
    php::go_on()?;
    finish_removal(host, wanted)?;

    let mut before = None;
    let (own, record, site, first) = hold(host, wanted.site, wanted.owner, |_, site| {
        // Another job can have taken the room meanwhile.
        refuse(host, wanted, site, space)?;
        before = Kept::read(host, wanted.site)?;
        ensure!(!before.is_some_and(|kept| kept.removing), JobProblem::SiteBusy);
        // A smaller limit comes only after Redis let go of what is above it.
        let first = before.map_or(wanted.limit_mb, |kept| kept.limit_mb.max(wanted.limit_mb));
        if before.is_none_or(|kept| kept.limit_mb != wanted.limit_mb) {
            change::will_share(host)?;
        }
        // First, so that a cut leaves nothing that nobody knows.
        remember(host, wanted.site, first)?;
        write(host, site, first)?;
        Ok(first)
    })?;
    let slug = site.slug();
    let ready = (|| {
        start(host, slug)?;
        let mut told = ask(host, slug, record.uid)?;
        if told.limit != u64::from(first) * MIB {
            set_limit(host, slug, record.uid, first)?;
        }
        if wanted.limit_mb < first {
            shrink(host, &record, &site, first, wanted.limit_mb)?;
        }
        told = ask(host, slug, record.uid)?;
        ensure!(
            told.limit == u64::from(wanted.limit_mb) * MIB,
            "Redis has another limit"
        );
        Ok(told)
    })();
    drop(own);
    if before.map(|kept| kept.limit_mb) != Some(wanted.limit_mb) {
        share_memory(host);
    }
    let Told { version, .. } = ready.map_err(|error| change::or(error, JobProblem::NotStarted))?;
    Ok(RedisReady {
        version,
        limit_mb: wanted.limit_mb,
        socket: redis::socket(slug),
    })
}

/// What a removal left behind goes first, so the new one begins empty. One that has jobs since stays, and gets the limit.
fn finish_removal(host: &impl Host, wanted: &Wanted) -> Result<()> {
    if !Kept::read(host, wanted.site)?.is_some_and(|kept| kept.removing) {
        return Ok(());
    }
    match remove(host, wanted.site, wanted.owner, true, &mut None) {
        Err(error) if error.downcast_ref() == Some(&JobProblem::RedisInUse) => Ok(()),
        done => done,
    }
}

/// Everything that can say no, before anything changes.
fn refuse(host: &impl Host, wanted: &Wanted, site: &SiteTarget, space: &mut Option<Space>) -> Result<()> {
    ensure!(!packages::foreign(host)?, JobProblem::ForeignRedis);
    let kept = Kept::read(host, wanted.site)?;
    if kept.is_none() {
        let slug = site.slug();
        for path in [redis::unit_path(slug), redis::config_path(slug), redis::data(slug)] {
            ensure!(!host.exists(&path)?, JobProblem::ForeignRedis);
        }
    }
    if kept.is_some_and(|kept| !kept.removing && kept.limit_mb >= wanted.limit_mb) {
        return Ok(());
    }
    let others = limits(host)?;
    let others = others.iter().filter(|(id, _)| *id != wanted.site);
    let all = others.map(|(_, limit)| u64::from(*limit)).sum::<u64>() + u64::from(wanted.limit_mb);
    ensure!(
        all <= redis::most_for_all(Tuning::memory(host)?),
        JobProblem::ServerTooSmall
    );
    let program = if packages::complete(host)? { 0 } else { PROGRAM };
    let needed = (redis::disk(wanted.limit_mb) + program) * MIB;
    let free = host.room("/var/lib")?.free;
    if free < needed {
        *space = Some(Space { needed, free });
        return Err(JobProblem::DiskSpace.into());
    }
    Ok(())
}

/// The other sites count on what this leaves free.
fn remember(host: &impl Host, id: u64, limit_mb: u32) -> Result<()> {
    let next = Kept {
        limit_mb,
        removing: false,
    };
    if Kept::read(host, id)? != Some(next) {
        next.save(host, id)?;
    }
    Ok(())
}

/// systemd gives a running unit its new limit of memory when it reads the files again.
pub(super) fn write(host: &impl Host, site: &SiteTarget, limit_mb: u32) -> Result<()> {
    host.folder(redis::CONFIGS)?;
    let [config, unit] = redis::files(site, limit_mb)?;
    let files = [&config, &unit].map(|file| (file.path.as_str(), Some(file.contents.as_str())));
    install_files(host, files, |changed| {
        // A cut between the files and this shows as files that systemd has not read.
        if changed || needs_reload(host, site.slug())? {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
        }
        Ok(())
    })
}

fn needs_reload(host: &impl Host, slug: &str) -> Result<bool> {
    let args = ["show", "--property=NeedDaemonReload", "--value", &redis::unit(slug)];
    Ok(host.exec(SYSTEMCTL, &args)?.trim() == "yes")
}

/// The smaller limit counts first in Redis, then in the files, and at last in the record: until then no other site may
/// have the room. After any error the old one comes back. After a kill, [`super::settle`] does that.
fn shrink(host: &impl Host, record: &Record, site: &SiteTarget, from: u32, to: u32) -> Result<()> {
    let slug = site.slug();
    let smaller = (|| {
        set_limit(host, slug, record.uid, to)?;
        wait_until_it_fits(host, slug, record.uid, to)?;
        write(host, site, to)?;
        remember(host, record.site.id, to)
    })();
    if smaller.is_err() {
        // The kernel's limit first.
        let back = write(host, site, from).and_then(|()| set_limit(host, slug, record.uid, from));
        if let Err(error) = back {
            eprintln!("Redis of {slug} did not get its old limit back: {error:#}");
        }
    }
    smaller
}

/// Only what has an end may go. When jobs and keys without an end alone are more than the limit, no app could write
/// any more, and the kernel could end Redis.
fn wait_until_it_fits(host: &impl Host, slug: &str, owner: u32, limit_mb: u32) -> Result<()> {
    for _ in 0..LOOKS {
        if ask(host, slug, owner)?.used <= u64::from(limit_mb) * MIB {
            return Ok(());
        }
        std::thread::sleep(host.session_poll_interval());
    }
    Err(JobProblem::RedisTooFull.into())
}
