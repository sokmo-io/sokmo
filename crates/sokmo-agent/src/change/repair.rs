//! Puts a site back whose change was cut off.

use anyhow::bail;

use super::*;

/// Repairs every site whose change was cut off, and says which sites it could not look at.
pub fn repair_all(host: &impl Host) -> Result<()> {
    let unreadable = repair_readable(host)?;
    ensure!(unreadable.is_empty(), "Not repaired: {}", unreadable.join("; "));
    Ok(())
}

/// The same for whoever only asks whether a change was put back. It gives the records that cannot be read and that
/// no change was at work on.
pub fn repair_readable(host: &impl Host) -> Result<Vec<String>> {
    let (mut failed, mut unreadable, mut records) = (Vec::new(), Vec::new(), Vec::new());
    let locks = site_locks(host)?;
    for (name, entry) in host.entries()? {
        match entry {
            Ok(record) => records.push(record),
            Err(error) if host.exists(&registry::beside(&name, "changing"))? => failed.push(error.to_string()),
            Err(error) => unreadable.push(error.to_string()),
        }
    }
    drop(locks);
    for record in records.iter().filter(|record| record.site.php.is_some()) {
        let id = record.site.id;
        // A restart of a site can take minutes. Only one that needs a repair waits for it.
        if !host.exists(&registry::changing(id))? && !trial_left(host, &record.site.target()?)? {
            continue;
        }
        let _own = host::own_lock(host, id)?;
        let _locks = site_locks(host)?;
        let Some(_hold) = try_hold(host, id)? else { continue };
        // The command before this one can have changed it.
        let repaired = registry::one(host, id).and_then(|record| record.as_ref().map_or(Ok(()), |r| repair(host, r)));
        if let Err(error) = repaired {
            failed.push(format!("site {id}: {error:#}"));
        }
    }
    if !failed.is_empty() {
        failed.append(&mut unreadable);
        bail!("Not repaired: {}", failed.join("; "));
    }
    Ok(unreadable)
}

pub(super) fn repair(host: &impl Host, record: &Record) -> Result<()> {
    // The removal takes everything away by itself.
    if host.exists(&registry::removing(record.site.id))? {
        return Ok(());
    }
    let site = record.site.target()?;
    end_trials(host, &site)?;
    undo(host, record, &site)
}

/// Puts the old files back and restarts the units. Does nothing without a marker.
pub(super) fn undo(host: &impl Host, record: &Record, site: &SiteTarget) -> Result<()> {
    let Some(marker) = marker(host, site.id)? else {
        return Ok(());
    };
    let mut restarted = Ok(());
    // Otherwise only the end was cut off, after the record was saved.
    if !marker.done(record) {
        let files = registry::render(host, site)?;
        if marker.settings.is_some() {
            let old = record.installed.get(&files.site.path).unwrap_or(&files.site.contents);
            host.install(&files.site.path, Some(old))?;
            // Always, because a repair can be cut off right before. When somebody broke another part of
            // the web server's configuration, it goes on with what it has.
            let _ = crate::reload_web_server(host, files.web_server);
        }
        let check = sokmo_engine::uploads::file_path(site.slug());
        for file in registry::units(&files) {
            // The way back does not wait for it, and it can be a file of somebody else.
            if file.path == check {
                files::put_back(host, record);
                continue;
            }
            // Another version of the agent may have written them.
            let old = record.installed.get(&file.path).unwrap_or(&file.contents);
            // The pool comes later, and names the check only when it is there.
            let old = &files::pool(host, Some(record), site.slug(), old, None)?;
            if host.config(&file.path)?.as_ref() != Some(old) {
                host.install(&file.path, Some(old))?;
            }
        }
        if marker.held.is_some() {
            extensions::link(host, site, record.site.php_extensions_held)?;
        }
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        let verb = restart(release::live(host, site).is_ok_and(|folder| folder.is_none()));
        if record.may_run() && !marker.only_jobs(record) {
            restarted = systemctl(host, &[verb], &[site.web_unit()]);
        }
        if record.may_run() && marker.moves_workers(record) {
            // They finish their jobs first, and nobody has to wait for that.
            restarted = restarted.and(systemctl(host, &["--no-block", verb], &site.worker_units()));
        }
    }
    // Also after a failed restart, which systemd tries again. The files are back, and a marker that
    // stays would block every later command of the site.
    host.install(&registry::changing(site.id), None)?;
    restarted
}
