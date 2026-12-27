//! After a job that was killed: every Redis serves again as its record says.
//!
//! The job can have left a smaller limit than the app needs, a pause, or a Redis that was stopped and not yet given up.
//! After a restart of the server, only the last one is left.

use anyhow::{Context, Result};
use sokmo_engine::redis;

use super::{Kept, ask, limits, set, set_limit, start, tell};
use crate::change;
use crate::host::{self, Host};

/// The status of a job does not say its site, and few sites have a Redis. So this looks at each.
pub fn settle(host: &impl Host) -> Result<()> {
    if change::server_stops(host) {
        return Ok(());
    }
    for (id, _) in limits(host)? {
        // One that fails must not keep the others from it.
        if let Err(error) = one(host, id) {
            eprintln!("Redis of site {id} may have another limit than its settings say: {error:#}");
        }
    }
    Ok(())
}

fn one(host: &impl Host, id: u64) -> Result<()> {
    // Another command of the site is at work.
    let Some(_own) = host::try_own_lock(host, id)? else {
        return Ok(());
    };
    let Some(kept) = Kept::read(host, id)?.filter(|kept| !kept.removing) else {
        return Ok(());
    };
    let records = host.records()?;
    let record = records
        .iter()
        .find(|record| record.site.id == id)
        .context("Unregistered site")?;
    let site = record.site.target()?;
    let slug = site.slug();
    // It never started. The next request goes on.
    if !host.exists(&redis::unit_path(slug))? {
        return Ok(());
    }
    start(host, slug)?;
    if ask(host, slug, record.uid)?.limit != u64::from(kept.limit_mb) << 20 {
        set::write(host, &site, kept.limit_mb)?;
        set_limit(host, slug, record.uid, kept.limit_mb)?;
    }
    tell(host, slug, record.uid, &["CLIENT", "UNPAUSE"])
}
