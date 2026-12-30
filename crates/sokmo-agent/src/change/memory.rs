//! Shares the memory between PHP sites.

use std::collections::BTreeMap;

use super::*;
use crate::system::has_requests;

/// There while PHP sites still have to follow in [`share_memory`].
pub(super) const LEFT: &str = "/var/lib/sokmo/php-memory-left";
const MAX_DEFERRALS: u8 = 2;

/// Before a PHP site comes or goes or a database program is ready, so that a cut right after it leaves
/// the work to [`share_left`]. Another change must not start the count again.
pub fn will_share(host: &impl Host) -> Result<()> {
    if !host.exists(LEFT)? {
        host.save(LEFT, b"")?;
    }
    Ok(())
}

/// How a PHP site keeps its processes depends on how many of them the server has. The caller's `own`
/// new site is right already, and the caller has its lock.
pub fn share_memory(host: &impl Host, own: Option<u64>) -> Result<()> {
    // Three changes in a row must not cut a request off, so only the count every five minutes is a try.
    share(host, own, false)
}

fn share(host: &impl Host, own: Option<u64>, is_try: bool) -> Result<()> {
    let mut failed = Vec::new();
    let mut sites = registry::readable(host, &mut failed)?;
    sites.retain(|record| record.site.php.is_some() && own != Some(record.site.id));
    let mut tries = tries(host, &sites);
    let mut left = false;
    for record in &sites {
        let id = record.site.id;
        if host.exists(&registry::removing(id))? {
            tries.remove(&id);
            continue;
        }
        // A lock or an unfinished change costs no try.
        let (Some(_own), Some(_hold)) = (host::try_own_lock(host, id)?, try_hold(host, id)?) else {
            left = true;
            continue;
        };
        if host.exists(&registry::changing(id))? {
            left = true;
            continue;
        }
        let previous = tries.get(&id).copied().unwrap_or_default();
        let may_wait = !is_try || previous < MAX_DEFERRALS;
        match load_pool(host, record, || may_wait && has_requests(host, record, sites.len())) {
            Ok(true) => {
                tries.remove(&id);
            }
            Ok(false) => {
                tries.insert(id, previous + u8::from(is_try));
                left = true;
            }
            Err(error) => failed.push(format!("site {id}: {error:#}")),
        }
    }
    if left || !failed.is_empty() {
        host.save(LEFT, &serde_json::to_vec(&tries)?)?;
    } else if host.exists(LEFT)? {
        host.install(LEFT, None)?;
    }
    ensure!(failed.is_empty(), "Not changed: {}", failed.join("; "));
    Ok(())
}

/// An older agent left an empty file. A damaged note also starts the count again.
fn tries(host: &impl Host, sites: &[Record]) -> BTreeMap<u64, u8> {
    let mut tries: BTreeMap<u64, u8> = host
        .config(LEFT)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    tries.retain(|id, count| *count <= MAX_DEFERRALS && sites.iter().any(|record| record.site.id == *id));
    tries
}

/// The sites that did not follow in [`share_memory`]. The count of every five minutes comes here.
pub fn share_left(host: &impl Host) -> Result<()> {
    if !host.exists(LEFT)? {
        return Ok(());
    }
    let _locks = site_locks(host)?;
    share(host, None, true)
}

/// Putting the check back in a working pool can wait. An interrupted write cannot.
pub fn share_with(host: &impl Host, record: &Record, sites: usize, may_wait: bool) -> Result<bool> {
    // The count runs share_left first. Do not ask again if it just deferred this pool.
    if may_wait
        && tries(host, std::slice::from_ref(record))
            .get(&record.site.id)
            .is_some_and(|count| *count > 0)
    {
        return Ok(false);
    }
    if load_pool(host, record, || may_wait && has_requests(host, record, sites))? {
        return Ok(true);
    }
    // The count holds only this site's lock. Protect the note against another pass.
    let _lock = host::configure_lock(host)?;
    will_share(host)?;
    Ok(false)
}

/// Returns false when the site keeps its old pool for another try.
fn load_pool(host: &impl Host, record: &Record, defer: impl FnOnce() -> bool) -> Result<bool> {
    let site = record.site.target()?;
    let pool = registry::render(host, &site)?.php.context("Not a PHP site")?.pool;
    let live = host.config(&pool.path)?.unwrap_or_default();
    if live == pool.contents && !record.coming.contains_key(&pool.path) {
        return Ok(true);
    }
    ensure!(
        record.wrote(&pool.path, &live),
        "Unmanaged or modified file {}",
        pool.path
    );
    if defer() {
        return Ok(false);
    }
    // As with a whole site: until the pool is loaded, the record knows both.
    let mut updated = record.clone();
    updated.installed.insert(pool.path.clone(), live);
    updated.coming.insert(pool.path.clone(), pool.contents.clone());
    updated.save(host)?;
    crate::system::install_files(host, [(pool.path.as_str(), Some(pool.contents.as_str()))], |_| {
        reload(host, &site)
    })?;
    updated.coming.remove(&pool.path);
    updated.installed.insert(pool.path, pool.contents);
    updated.save(host)?;
    Ok(true)
}
