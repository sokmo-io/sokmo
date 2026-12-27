//! `remove_redis`, and the Redis of a site that goes. The packages stay, with their own service masked.

use std::time::Duration;

use anyhow::{Result, ensure};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::JobProblem;
use sokmo_engine::redis;

use super::{Kept, ask, hold, jobs, runs, share_memory};
use crate::SYSTEMCTL;
use crate::change;
use crate::host::{self, Host};
use crate::registry;

/// Without a number nothing may go, so this one may take its time.
const COUNT: Duration = Duration::from_secs(60);

/// Does nothing for a site without a Redis. `left` gets the number of jobs that keep it.
pub fn remove(host: &impl Host, id: u64, owner: &str, left: &mut Option<u64>) -> Result<()> {
    let (own, record, site, kept) = hold(host, id, owner, |_, _| Kept::read(host, id))?;
    let Some(kept) = kept else { return Ok(()) };
    if !kept.removing {
        let slug = site.slug();
        let count = (|| {
            if !runs(host, slug)? {
                host.exec(SYSTEMCTL, &["start", &redis::unit(slug)])?;
            }
            ask(host, slug, record.uid)?;
            jobs::count(host, &redis::socket(slug), record.uid, COUNT)
        })();
        let count = count.map_err(|error| change::or(error, JobProblem::NotStarted))?;
        if count > 0 {
            *left = Some(count);
        }
        ensure!(count == 0, JobProblem::RedisInUse);
        // From here on it goes, also when this is cut off and nobody can count again.
        Kept { removing: true, ..kept }.save(host, id)?;
    }
    {
        let _all = host::site_locks(host)?;
        take_away(host, id, &site)?;
    }
    drop(own);
    share_memory(host);
    Ok(())
}

/// The unit, the settings and the data. The caller has the locks. A site without a Redis costs one look.
pub fn take_away(host: &impl Host, id: u64, site: &SiteTarget) -> Result<()> {
    if !host.exists(&registry::redis_path(id))? {
        return Ok(());
    }
    let slug = site.slug();
    let (unit, path) = (redis::unit(slug), redis::unit_path(slug));
    if host.exists(&path)? {
        host.exec(SYSTEMCTL, &["disable", "--now", &unit])?;
    }
    host.exec("/usr/bin/rm", &["-rf", "--one-file-system", "--", &redis::data(slug)])?;
    host.install(&redis::config_path(slug), None)?;
    host.install(&path, None)?;
    host.exec(SYSTEMCTL, &["daemon-reload"])?;
    // 1: systemd has forgotten it already.
    host.run(SYSTEMCTL, &["reset-failed", &unit], &[], &[0, 1])?;
    change::will_share(host)?;
    // Last, because it says that there is something to take away.
    host.install(&registry::redis_path(id), None)
}
