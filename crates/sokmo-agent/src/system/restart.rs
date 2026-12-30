//! The end of a change: the units of a site run what its files say. A note stands beside the record until then.

use anyhow::{Context, Result};
use sokmo_engine::SiteTarget;

use crate::host::{Host, try_own_lock};
use crate::registry::{self, Record};
use crate::site_command::Locks;
use crate::{SYSTEMCTL, excess, systemctl};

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
    let note = registry::restart_path(site.id);
    if host.exists(&note)? {
        host.install(&note, None)?;
    }
    Ok(())
}

/// The end of `site apply`. Its files and its record are saved, and only units of this site are left, so nothing that was
/// read before is needed again. A worker first finishes its job, for up to 150 seconds, and other sites must not wait for
/// that. So only the lock of this site stays.
///
/// `moved`: the app may still listen on a port that the record no longer has. It leaves that one first, or a new site
/// could get the port and show the visitors this app.
pub(crate) fn after_change(host: &impl Host, site: &SiteTarget, moved: bool, (_own, locks): Locks) -> Result<()> {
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
        let waits = record.owes_restart(host).ok()? && !host.exists(&registry::removing(id)).ok()?;
        // During a change the note is there for a moment.
        let idle = waits && try_own_lock(host, id).ok()?.is_some();
        idle.then(|| format!("site {id}: the app did not restart after the last change"))
    };
    let names = host.names(registry::DIR).unwrap_or_default();
    names.iter().filter_map(waits).collect()
}

pub(crate) fn start_if_deployed(host: &impl Host, site: &SiteTarget) -> Result<()> {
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
