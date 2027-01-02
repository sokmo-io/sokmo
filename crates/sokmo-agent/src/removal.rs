//! Stopping a site and finishing a removal after an interruption.

use anyhow::{Context, Result, ensure};
use sokmo_engine::copies::{AgreedCopy, RECORD_GONE};
use sokmo_engine::{SiteFiles, SiteTarget, WebServer};

use crate::host::{self, Host, Lock};
use crate::registry::{self, Record};
use crate::site_command::Locks;
use crate::system::restart;
use crate::{SYSTEMCTL, change, excess, php, protection, release, remove_site, share_memory, systemctl};

#[derive(Clone, Copy)]
pub(crate) enum When {
    Always,
    Asleep,
}

pub(crate) fn shared_account(host: &impl Host, records: &[Record], record: &Record) -> Result<bool> {
    let id = record.site.id;
    let mut shared = false;
    for other in records.iter().filter(|r| r.site.id != id && r.user == record.user) {
        ensure!(
            !host.exists(&registry::removing(other.site.id))?,
            "Finish removing site {} first",
            other.site.id
        );
        shared = true;
    }
    Ok(shared)
}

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
    when: When,
    copies: Option<&[AgreedCopy]>,
    (site, files): (&SiteTarget, &SiteFiles),
    (change, (_own, locks)): (Option<Lock>, Locks),
) -> Result<Vec<String>> {
    let id = site.id;
    drop((change, locks));
    stop(host, site, files)?;
    // No deadlock: everybody takes the lock of a site before those for all sites. Whoever has those only tries the lock
    // of a site, and so never waits for this command.
    let _locks = host::site_locks(host)?;
    let records = registry::for_command(host, &["site", "remove"], id)?;
    remove_site(host, &records, id, when, copies, None)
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

/// The other sites still need the account.
pub(crate) fn leave_account(
    host: &impl Host,
    records: &[Record],
    site: &SiteTarget,
    web_server: WebServer,
) -> Result<()> {
    host.exec(
        "/usr/sbin/runuser",
        &[
            "-u",
            &site.user,
            "--",
            "/usr/bin/rm",
            "-rf",
            "--one-file-system",
            "--",
            &site.base_dir,
        ],
    )?;
    let others = |r: &&Record| r.site.id != site.id && r.user == site.user && r.site.php.is_some();
    if site.php.is_some() && records.iter().filter(others).count() == 0 {
        host.exec(
            "/usr/sbin/runuser",
            &[
                "-u",
                &site.user,
                "--",
                php::SETFACL,
                "-x",
                &format!("u:{}", web_server.user()),
                "--",
                &format!("/home/{}", site.user),
            ],
        )?;
    }
    Ok(())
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

pub(crate) const UNKNOWN: &str = "Cannot tell whether the site is asleep. If `site prepare` was cut off, \
                                     run it again and then remove the site. Otherwise check the server.";

/// The marker of an ordinary removal says nothing about sleep, and `site prepare` cannot run beside it.
pub(crate) const BEGUN: &str = "An ordinary `site remove` of this site has begun. Run it again to finish.";

/// The marker when only the record is left to go. An ordinary removal needs it only to say that the database went.
struct Last<'a> {
    asleep: bool,
    dropped: bool,
    owner: &'a str,
}

impl<'a> Last<'a> {
    fn read(marker: &'a str) -> Option<Self> {
        let (kind, owner) = marker.split_once(':')?;
        let (asleep, dropped) = match kind {
            "asleep" => (true, false),
            "asleep-dropped" => (true, true),
            "dropped" => (false, true),
            _ => return None,
        };
        sokmo_engine::database::valid_owner(owner).then_some(Self { asleep, dropped, owner })
    }

    fn text(&self) -> Option<String> {
        let kind = match (self.asleep, self.dropped) {
            (true, false) => "asleep",
            (true, true) => "asleep-dropped",
            (false, true) => "dropped",
            (false, false) => return None,
        };
        Some(format!("{kind}:{}", self.owner))
    }
}

/// Whether only the record, and a database that somebody asked for since, are left to go.
pub(crate) fn resume(host: &impl Host, record: &Record, pending: Option<&str>, when: When) -> Result<bool> {
    let last = pending.and_then(Last::read);
    if matches!(when, When::Asleep) || last.as_ref().is_some_and(|last| last.asleep) {
        restart::require_asleep(record)?;
    }
    if matches!(when, When::Asleep) && pending.is_none() {
        restart::require_off(host, record)?;
    }
    let Some(last) = last else { return Ok(false) };
    ensure!(last.owner == record.site.owner, crate::NUMBER_TAKEN);
    Ok(true)
}

/// Without the record nothing knows the name of a database that stayed.
fn require_dropped(pending: &str) -> Result<()> {
    ensure!(Last::read(pending).is_some_and(|last| last.dropped), RECORD_GONE);
    Ok(())
}

/// An ordinary removal of a site that has no record any more.
pub(crate) fn without_record(
    host: &impl Host,
    records: &[Record],
    id: u64,
    pending: Option<&str>,
    drop: bool,
) -> Result<()> {
    if let Some(pending) = pending.filter(|_| drop) {
        require_dropped(pending)?;
    }
    protection::forget(host, id)?;
    if pending.is_some() {
        protection::refresh(host, records)?;
        host.install(&registry::removing(id), None)?;
    }
    Ok(())
}

pub(crate) fn after_record(
    host: &impl Host,
    records: &[Record],
    id: u64,
    owner: Option<&str>,
    drop: bool,
) -> Result<()> {
    restart::require_all_switched(host, id)?;
    let marker = registry::removing(id);
    let Some(pending) = host.config(&marker)? else {
        ensure!(!host.exists(&registry::creating(id))?, UNKNOWN);
        ensure!(!drop, RECORD_GONE);
        return Ok(());
    };
    let last = Last::read(&pending).filter(|last| last.asleep).context(BEGUN)?;
    ensure!(owner.is_none_or(|owner| owner == last.owner), crate::NUMBER_TAKEN);
    if drop {
        require_dropped(&pending)?;
    }
    protection::refresh(host, records)?;
    host.install(&marker, None)
}

/// `dropped`: the database went in this run.
pub(crate) fn finish(host: &impl Host, records: &[Record], record: &Record, when: When, dropped: bool) -> Result<()> {
    let id = record.site.id;
    host.install(&registry::creating(id), None)?;
    if record.site.php.is_some() {
        change::will_share(host)?;
    }
    protection::forget(host, id)?;
    host.forget_builds(id)?;
    // Only the last refresh can outlive the record. Until then the marker says what a later run cannot find out.
    let marker = registry::removing(id);
    let before = host.config(&marker)?;
    let before = before.as_deref().and_then(Last::read);
    let last = Last {
        asleep: matches!(when, When::Asleep) || before.as_ref().is_some_and(|last| last.asleep),
        dropped: dropped || before.is_some_and(|last| last.dropped),
        owner: &record.site.owner,
    };
    if let Some(text) = last.text() {
        host.save(&marker, text.as_bytes())?;
    }
    host.install(&registry::path(id), None)?;
    let left: Vec<_> = records.iter().filter(|r| r.site.id != id).cloned().collect();
    protection::refresh(host, &left)?;
    host.install(&marker, None)?;
    if record.site.php.is_some() {
        share_memory(host, None);
    }
    Ok(())
}
