//! The part of `site remove` that waits for systemd: a worker first finishes its job, for up to 150 seconds.

use anyhow::Result;
use sokmo_engine::copies::AgreedCopy;
use sokmo_engine::{SiteFiles, SiteTarget};

use crate::host::{self, Host, Lock};
use crate::registry::{self, Record};
use crate::site_command::Locks;
use crate::{SYSTEMCTL, change, excess, release, remove_site, systemctl};

/// Whether the locks for all sites can go while the site stops. Otherwise the others wait for the whole removal.
pub(crate) fn others_can_go_on(host: &impl Host, record: &Record, shared: bool, shown: bool) -> Result<bool> {
    // While the marker is there, a change of another site of this account is refused, and so is one of what strangers
    // see when that is this site.
    Ok(!shared
        && !shown
        // The app can still listen on its old port, which a new site could get.
        && !record.owes_restart(host)?
        // A change was cut off, so the web server can already send visitors to a port that no record has.
        && record.coming.is_empty()
        // Another PHP site changes the pool that a change which was cut off has written. Nobody would know it then.
        && !host.exists(&registry::changing(record.site.id))?)
}

/// Stops the site without the locks for all sites, and then goes on like a removal that was cut off here. So all that
/// was read before is read again. Meanwhile the record keeps the port, the user and the folder of the site, its marker
/// keeps every other command away from it, and the web server still has its files. It keeps the lock of the site.
pub(crate) fn stop_first(
    host: &impl Host,
    id: u64,
    copies: Option<&[AgreedCopy]>,
    (site, files): (&SiteTarget, &SiteFiles),
    (change, (_own, locks)): (Option<Lock>, Locks),
) -> Result<Vec<String>> {
    drop((change, locks));
    stop(host, site, files)?;
    // No deadlock: everybody takes the lock of a site before those for all sites. Whoever has those only tries the lock
    // of a site, and so never waits for this command.
    let _locks = host::site_locks(host)?;
    let records = registry::for_command(host, &["site", "remove"], id)?;
    remove_site(host, &records, id, copies, None)
}

/// A change of the worker count can have left earlier instances behind.
pub(crate) fn all_workers(site: &SiteTarget) -> Vec<String> {
    (1..=sokmo_engine::MAX_WORKERS)
        .map(|n| format!("{}-worker@{n}.service", site.slug()))
        .collect()
}

/// Disable every way in at boot before waiting for even the first stop.
pub(crate) fn disable(host: &impl Host, site: &SiteTarget, files: &SiteFiles) -> Result<()> {
    let mut units = Vec::new();
    if host.exists(&files.timer.path)? {
        units.push(site.scheduler_timer());
    }
    units.extend(web_units(host, site, files)?);
    if host.exists(&files.worker.path)? {
        units.extend(all_workers(site));
    }
    if !units.is_empty() {
        systemctl(host, &["disable"], &units)?;
    }
    Ok(())
}

pub(crate) fn stop(host: &impl Host, site: &SiteTarget, files: &SiteFiles) -> Result<()> {
    let action = &["disable", "--now"];
    stop_before_workers(host, site, files, action)?;
    if host.exists(&files.worker.path)? {
        excess::stop(host, site)?;
        systemctl(host, action, &site.worker_units())?;
    }
    Ok(())
}

pub(crate) fn stop_disabled(host: &impl Host, site: &SiteTarget, files: &SiteFiles) -> Result<()> {
    stop_before_workers(host, site, files, &["stop"])?;
    if host.exists(&files.worker.path)? {
        systemctl(host, &["stop"], &all_workers(site))?;
    }
    Ok(())
}

fn stop_before_workers(host: &impl Host, site: &SiteTarget, files: &SiteFiles, action: &[&str]) -> Result<()> {
    if host.exists(&files.timer.path)? {
        systemctl(host, action, &[site.scheduler_timer()])?;
    }
    if host.exists(&files.scheduler.path)? {
        let unit = site.scheduler_unit();
        host.exec(SYSTEMCTL, &["stop", &unit])?;
        if files.php.is_some() {
            // Its background tasks outlive a stop. Exit 1: there are none.
            host.run(
                SYSTEMCTL,
                &["kill", "--kill-whom=all", "--signal=KILL", &unit],
                &[],
                &[0, 1],
            )?;
        }
    }
    if files.php.is_some() {
        // Exit 5: none is running.
        host.run(SYSTEMCTL, &["stop", &release::unit(site)], &[], &[0, 5])?;
        change::end_trials(host, site)?;
    }
    for unit in web_units(host, site, files)? {
        systemctl(host, action, &[unit])?;
    }
    Ok(())
}

fn web_units(host: &impl Host, site: &SiteTarget, files: &SiteFiles) -> Result<Vec<String>> {
    let mut units = Vec::new();
    // Before the web unit, or a visitor starts that again.
    if let Some(php) = &files.php
        && let Some(socket) = site.socket_unit()
        && host.exists(&php.socket.path)?
    {
        units.push(socket);
    }
    // Its service stops with the web unit.
    if let Some(hold) = &files.hold
        && host.exists(&hold.socket.path)?
    {
        units.push(site.hold_socket());
    }
    if host.exists(&files.web.path)? {
        units.push(site.web_unit());
    }
    Ok(units)
}

/// What the agent keeps beside the record of a site.
pub(crate) fn forget_notes(host: &impl Host, record: &Record, site: &SiteTarget) -> Result<()> {
    let id = site.id;
    if let Some(list) = host.config(registry::IMPORTS)? {
        let grant = format!("{id}:{}", record.site.owner);
        let remaining: String = list
            .split_inclusive('\n')
            .filter(|line| line.trim_end() != grant)
            .collect();
        if remaining != list {
            host.save(registry::IMPORTS, remaining.as_bytes())?;
        }
    }
    change::forget(host, site)?;
    host.install(&registry::keys_version_path(id), None)?;
    host.install(&registry::began_path(id), None)?;
    for beside in [
        registry::arrival_path(id),
        registry::horizon_path(id),
        registry::restart_path(id),
    ] {
        if host.config(&beside)?.is_some() {
            host.install(&beside, None)?;
        }
    }
    Ok(())
}
