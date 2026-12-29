//! The restart already requested with `shutdown -r HH:MM` survives changes to apt's rules.

use anyhow::{Context, Result, ensure};
use sokmo_engine::updates::RebootPlan;

use super::{Host, REBOOT_TIME};

const SCHEDULED: &str = "/run/systemd/shutdown/scheduled";
const SECOND: u64 = 1_000_000;
const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Restart {
    usec: u64,
    /// Requested in a terminal, so by a person. Ubuntu's updates have none.
    typed: bool,
}

pub(crate) fn plan(host: &impl Host) -> Option<RebootPlan> {
    Some(match scheduled(host).ok()? {
        Some(restart) => RebootPlan::At(restart.usec / SECOND),
        None => RebootPlan::None,
    })
}

/// Cancel the restart that Ubuntu's updates requested. What a person planned stays.
pub(super) fn cancel_nightly(host: &impl Host) -> Result<()> {
    let Ok(Some(restart)) = scheduled(host) else {
        return Ok(());
    };
    // Cancellation has no time argument. Check again in case someone replaced the plan.
    if !restart.typed && is_nightly(host, restart.usec) && scheduled(host).ok() == Some(Some(restart)) {
        host.exec("/usr/sbin/shutdown", &["-c"])
            .context("Could not cancel the planned restart. Check the server’s restart schedule and try again.")?;
    }
    Ok(())
}

/// Whether a restart is the one of the next night. On Ubuntu 24.04 `shutdown` adds 24 hours to a time that
/// has passed, so when the clock changes that night the restart comes an hour earlier or later.
fn is_nightly(host: &impl Host, usec: u64) -> bool {
    let at = |date: &str| {
        let seconds = host.exec("/usr/bin/date", &["-d", date, "+%s"]).ok()?;
        seconds.trim().parse::<u64>().ok()
    };
    let Some(now) = at("now") else { return false };
    // A night without this time has no answer.
    let nights = ["yesterday", "today", "tomorrow"].map(|day| at(&format!("{day} {REBOOT_TIME}")));
    let nights = nights.into_iter().flatten();
    let next = nights.clone().filter(|night| *night > now).min();
    let last = nights.filter(|night| *night <= now).max();
    [next, last.map(|night| night + DAY)]
        .into_iter()
        .flatten()
        .any(|night| night.checked_mul(SECOND) == Some(usec))
}

fn scheduled(host: &impl Host) -> Result<Option<Restart>> {
    let Some(text) = host.config(SCHEDULED)? else {
        return Ok(None);
    };
    let mut mode = None;
    let mut usec = None;
    let mut typed = false;
    for line in text.lines() {
        let (name, value) = line.split_once('=').context("Incomplete shutdown schedule")?;
        match name {
            "MODE" => ensure!(mode.replace(value).is_none(), "Repeated shutdown mode"),
            "USEC" => {
                ensure!(value.bytes().all(|b| b.is_ascii_digit()), "Invalid shutdown time");
                ensure!(usec.replace(value.parse()?).is_none(), "Repeated shutdown time");
            }
            "TTY" => typed = true,
            _ => {}
        }
    }
    match mode {
        Some("reboot") => Ok(Some(Restart {
            usec: usec.context("Missing restart time")?,
            typed,
        })),
        Some("poweroff" | "halt") => Ok(None),
        _ => anyhow::bail!("Unknown shutdown mode"),
    }
}
