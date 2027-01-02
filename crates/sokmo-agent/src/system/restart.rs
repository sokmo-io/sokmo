//! The end of a change: the units of a site run what its files say. A note stands beside the record until then.

use anyhow::{Context, Result, ensure};
use sokmo_engine::agent::SiteSpec;
use sokmo_engine::{SiteFiles, SiteTarget};

use crate::host::{Host, Lock, try_own_lock};
use crate::registry::{self, Record};
use crate::site_command::Locks;
use crate::{SYSTEMCTL, change, excess, protection, release, removal, systemctl};

/// Goes on with a change that was cut off, or whose app did not restart.
pub(crate) fn finish(host: &impl Host, site: &SiteTarget) -> Result<()> {
    end(host, site, || {
        // A paused site stays stopped. Its next start will use the new files.
        systemctl(host, &["try-restart"], &site.app_units())?;
        let web = host.run(SYSTEMCTL, &["is-active", &site.web_unit()], &[], &[0, 3, 4])?;
        if web.trim() == "active" {
            // Those that the change added never ran.
            systemctl(host, &["start"], &site.worker_units())?;
        }
        Ok(())
    })
}

/// The workers that are too many stop also when the app does not start: they have the settings of before. The note
/// goes last, so that a cut before it leaves nothing behind.
pub(crate) fn end(host: &impl Host, site: &SiteTarget, start: impl FnOnce() -> Result<()>) -> Result<()> {
    let started = start();
    let stopped = excess::stop_after(host, site);
    started.and(stopped)?;
    forget(host, site.id)
}

fn forget(host: &impl Host, id: u64) -> Result<()> {
    let note = registry::restart_path(id);
    if host.exists(&note)? {
        host.install(&note, None)?;
    }
    Ok(())
}

/// The end of `site apply`. Its files and its record are saved, and only units of this site are left, so nothing that was
/// read before is needed again. A worker first finishes its job, for up to 150 seconds, and other sites must not wait for
/// that. So only the lock of this site stays.
///
/// The app may still listen on a port that the record no longer has. It leaves that one first, or a new site
/// could get the port and show the visitors this app.
pub(crate) fn after_change(
    host: &impl Host,
    before: &Record,
    site: &SiteTarget,
    owed: bool,
    (_own, locks): Locks,
) -> Result<()> {
    if !before.may_run() {
        return forget(host, site.id);
    }
    let moved = owed || !before.coming.is_empty() || before.site.port != site.port;
    let restart = |units: &[String]| systemctl(host, &["try-restart"], units);
    let web = if moved { restart(&[site.web_unit()]) } else { Ok(()) };
    // When it did not leave the port, the others wait for the whole command.
    let _locks = web.is_err().then_some(locks);
    end(host, site, || {
        let left = if moved { site.worker_units() } else { site.app_units() };
        web.and(restart(&left))?;
        start_if_deployed(host, site)
    })
}

/// For `configure`, after the files of the site.
pub(super) fn settle(host: &impl Host, record: &Record) -> Result<()> {
    if host.exists(&registry::removing(record.site.id))? {
        return Ok(());
    }
    let _own = try_own_lock(host, record.site.id)?.context("A command of this site is running")?;
    // The note stays until the stop has finished: the app can still listen on its old port.
    if !record.may_run() {
        return Ok(());
    }
    let site = record.site.target()?;
    if record.owes_restart(host)? {
        finish(host, &site)
    } else {
        excess::stop_after(host, &site)
    }
}

/// What the panel asks for every hour. It runs `configure` again while there is something.
pub(super) fn owed(host: &impl Host) -> Vec<String> {
    let waits = |name: &String| {
        let id = name.strip_suffix(".restart")?.parse().ok()?;
        let record = registry::one(host, id).ok()??;
        let waits =
            record.may_run() && record.owes_restart(host).ok()? && !host.exists(&registry::removing(id)).ok()?;
        // During a change the note is there for a moment.
        let idle = waits && try_own_lock(host, id).ok()?.is_some();
        idle.then(|| format!("site {id}: the app did not restart after the last change"))
    };
    let names = host.names(registry::DIR).unwrap_or_default();
    names.iter().filter_map(waits).collect()
}

fn start_if_deployed(host: &impl Host, site: &SiteTarget) -> Result<()> {
    // Only the site user may resolve paths below its home.
    let current = format!("{}/current", site.base_dir);
    let linked = host.run(
        "/usr/sbin/runuser",
        &["-u", &site.user, "--", "/usr/bin/readlink", "--", &current],
        &[],
        &[0, 1],
    )?;
    if !linked.is_empty() {
        systemctl(host, &["start"], &site.app_units())?;
    }
    Ok(())
}

pub(crate) fn set_units(host: &impl Host, record: &Record, site: &SiteTarget, files: &SiteFiles) -> Result<()> {
    if !record.may_run() {
        return removal::disable(host, site, files);
    }
    if site.workers.horizon {
        excess::stop(host, site)?;
    }
    let units = site.socket_unit().into_iter().chain(site.app_units());
    let mut disabled = Vec::new();
    for name in units {
        if !super::enabled(host, &name)? {
            disabled.push(name);
        }
    }
    if !disabled.is_empty() {
        systemctl(host, &["enable"], &disabled)?;
    }
    if files.hold.is_some() {
        super::turn_on(host, &site.hold_socket())?;
    }
    super::turn_on(host, &site.scheduler_timer())
}

const NOT_STOPPED: &str = "This site has not stopped completely. Put it to sleep again first.";

/// The app of an interrupted stop still listens on its port, which a setup could give to another site.
pub(crate) fn require_stopped(host: &impl Host, records: &[Record], id: u64) -> Result<()> {
    let Some(record) = records.iter().find(|r| r.site.id == id && !r.may_run()) else {
        return Ok(());
    };
    let site = record.site.target()?;
    let mut units = removal::all_workers(&site);
    units.extend([site.web_unit(), site.scheduler_timer(), site.scheduler_unit()]);
    units.push(site.socket_unit().unwrap_or_else(|| site.hold_socket()));
    for name in units {
        let state = host.run(SYSTEMCTL, &["is-active", &name], &[], &[0, 3, 4])?;
        ensure!(matches!(state.trim(), "inactive" | "failed" | "unknown"), NOT_STOPPED);
    }
    Ok(())
}

/// For a removal that has not begun. A wake saves the record last, so after a cut the site can run, or start with
/// the server, while its record still says asleep.
pub(crate) fn require_off(host: &impl Host, record: &Record) -> Result<()> {
    require_stopped(host, std::slice::from_ref(record), record.site.id)?;
    let site = record.site.target()?;
    let mut units = removal::all_workers(&site);
    units.extend([site.web_unit(), site.scheduler_timer()]);
    units.push(site.socket_unit().unwrap_or_else(|| site.hold_socket()));
    for name in units {
        ensure!(!super::enabled(host, &name)?, NOT_STOPPED);
    }
    Ok(())
}

pub(crate) fn require_asleep(record: &Record) -> Result<()> {
    ensure!(
        !record.may_run(),
        "This site is already here and awake, so nothing was changed. Check that this is the right server."
    );
    Ok(())
}

/// For `site prepare`, before anything changes. During a move the site has the same number and owner on both servers.
/// So on the wrong one, only this keeps the command away from the live site.
pub(crate) fn may_prepare(host: &impl Host, records: &[Record], spec: &SiteSpec) -> Result<()> {
    if let Some(record) = records.iter().find(|record| record.site.id == spec.id) {
        require_asleep(record)?;
    }
    require_switched(host, spec)
}

const SWITCHING: &str = "This server is still switching to the agent. Finish that first.";

/// Until then a site can run here without a record, and the panel starts units as root, past the check for a
/// sleeping site.
fn require_switched(host: &impl Host, site: &SiteSpec) -> Result<()> {
    let grant = format!("{}:{}", site.id, site.owner);
    let imports = host.config(registry::IMPORTS)?.unwrap_or_default();
    ensure!(!imports.lines().any(|line| line == grant), SWITCHING);
    Ok(())
}

/// The same without a record, where nothing says whose site it is.
pub(crate) fn require_all_switched(host: &impl Host, id: u64) -> Result<()> {
    let grant = format!("{id}:");
    let imports = host.config(registry::IMPORTS)?.unwrap_or_default();
    ensure!(!imports.lines().any(|line| line.starts_with(&grant)), SWITCHING);
    Ok(())
}

pub(crate) fn sleep(
    host: &impl Host,
    record: &Record,
    site: &SiteTarget,
    files: &SiteFiles,
    locks: (Lock, Lock),
) -> Result<()> {
    let _hold = change::hold(host, record)?;
    require_switched(host, &record.site)?;
    // A migration that ends in the middle can leave half a table. After one of the tasks for a sleeping site, no
    // other command of a deploy can follow.
    let busy = if record.may_run() {
        change::busy(host, site)?
    } else {
        release::runs(host, site)?
    };
    ensure!(
        !busy,
        "A deploy or command of this site is running or has just ended. Try again in two minutes."
    );
    // A cut during the stop must keep configure and deploys from starting anything again.
    if record.may_run() {
        let mut next = record.clone();
        next.asleep = true;
        next.save(host)?;
    }
    removal::disable(host, site, files)?;
    let _locks = (!removal::others_can_go_on(host, record, false, false)?).then_some(locks);
    removal::stop_disabled(host, site, files)?;
    forget(host, site.id)
}

pub(crate) fn wake(
    host: &impl Host,
    record: &Record,
    site: &SiteTarget,
    files: &SiteFiles,
    locks: (Lock, Lock),
) -> Result<()> {
    ensure!(
        record.coming.is_empty(),
        "Setup was interrupted, so set this site up again first."
    );
    if record.may_run() {
        return Ok(());
    }
    // What still runs would go on with its old environment and port.
    require_stopped(host, std::slice::from_ref(record), site.id)?;
    change::settle(host, record)?;
    protection::files::check(host, record);
    let mut next = record.clone();
    next.asleep = false;
    let result = set_units(host, &next, site, files)
        .and_then(|()| start_if_deployed(host, site))
        .and_then(|()| next.save(host));
    // The write can fail after the rename. Only stop again if a retry will still see a sleeping site.
    if result.is_err() && registry::one(host, site.id)?.is_some_and(|saved| !saved.may_run()) {
        drop(locks);
        removal::stop(host, site, files)?;
    }
    result
}
