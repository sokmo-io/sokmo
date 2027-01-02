//! The workers that a site no longer has.

use anyhow::Result;
use sokmo_engine::{MAX_WORKERS, SiteTarget};

use crate::host::Host;
use crate::registry::Record;
use crate::{SYSTEMCTL, systemctl};

/// Those above the number of the site. They ran, or systemd would start them with the server.
#[derive(Default)]
struct Excess {
    active: Vec<String>,
    enabled: Vec<String>,
}

fn of(host: &impl Host, site: &SiteTarget) -> Result<Excess> {
    let mut excess = Excess::default();
    for n in site.workers.units() + 1..=MAX_WORKERS {
        let name = format!("{}-worker@{n}.service", site.slug());
        let state = host.run(SYSTEMCTL, &["is-active", &name], &[], &[0, 3, 4])?;
        let enabled = host.run(SYSTEMCTL, &["is-enabled", &name], &[], &[0, 1, 4])?;
        if state.trim() != "inactive" {
            excess.active.push(name.clone());
        }
        if enabled.trim().starts_with("enabled") {
            excess.enabled.push(name);
        }
    }
    Ok(excess)
}

pub fn stop(host: &impl Host, site: &SiteTarget) -> Result<()> {
    let excess = of(host, site)?;
    let mut names = [excess.active, excess.enabled].concat();
    names.sort();
    names.dedup();
    if !names.is_empty() {
        systemctl(host, &["disable", "--now"], &names)?;
    }
    Ok(())
}

/// Horizon has already stopped them under the protection of `end_before`.
pub fn stop_after(host: &impl Host, site: &SiteTarget) -> Result<()> {
    if !site.workers.horizon {
        stop(host, site)?;
    }
    Ok(())
}

/// Runs `change`, which gives the workers a new command. With Horizon the others end before it: they share one file
/// with the first, and when the agent is killed in the middle, that one could start as Horizon beside them. If
/// `change` fails, they work again.
pub fn end_before<T>(
    host: &impl Host,
    site: &SiteTarget,
    record: &Record,
    change: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if !record.may_run() || !site.workers.horizon {
        return change();
    }
    let excess = of(host, site)?;
    let result = if excess.active.is_empty() {
        change()
    } else {
        systemctl(host, &["stop"], &excess.active).and_then(|()| change())
    };
    if result.is_err() {
        for (verb, names) in [("enable", &excess.enabled), ("start", &excess.active)] {
            if !names.is_empty()
                && let Err(error) = systemctl(host, &[verb], names)
            {
                eprintln!("The workers of {} do not run again: {error:#}", site.slug());
            }
        }
    }
    result
}
