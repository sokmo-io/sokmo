//! Valkey from Ubuntu, which speaks the language of Redis. Its own service never starts: each site has one.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, ensure};
use sokmo_engine::job::JobProblem;

use crate::SYSTEMCTL;
use crate::host::Host;
use crate::php::{APT_GET, Php, codename};

const PACKAGES: [&str; 2] = ["valkey-server", "valkey-tools"];

/// The service of the package.
const OWN_UNIT: &str = "valkey-server.service";

/// There since before Sokmo installed the packages. It says when [`raise`] looked last, in seconds since 1970.
pub const OURS: &str = "/var/lib/sokmo/redis-packages";

/// Each of these brings a server that somebody else uses, when Sokmo did not install it.
const SERVERS: [&str; 6] = [
    "valkey-server",
    "valkey-sentinel",
    "redis-server",
    "redis-sentinel",
    "redis",
    "valkey",
];

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Which of these are there, also one that was cut off halfway, and whether each is complete.
fn installed(host: &impl Host, names: &[&str]) -> Result<Vec<(String, bool)>> {
    let mut args = vec!["-W", "-f", "${Package} ${db:Status-Status}\n"];
    args.extend(names);
    // 1: one of them was never installed.
    let found = host.run("/usr/bin/dpkg-query", &args, &[], &[0, 1])?;
    let packages = found.lines().filter_map(|line| line.split_once(' '));
    Ok(packages
        .filter(|(_, state)| !matches!(*state, "not-installed" | "config-files"))
        .map(|(name, state)| (name.to_owned(), state == "installed"))
        .collect())
}

fn has_all(host: &impl Host) -> Result<bool> {
    let found = installed(host, &PACKAGES)?;
    Ok(found.len() == PACKAGES.len() && found.iter().all(|(_, complete)| *complete))
}

fn masked(host: &impl Host) -> Result<bool> {
    let state = host.run(SYSTEMCTL, &["is-enabled", OWN_UNIT], &[], &[0, 1, 4])?;
    Ok(state.trim() == "masked")
}

pub fn complete(host: &impl Host) -> Result<bool> {
    Ok(host.exists(OURS)? && has_all(host)? && masked(host)?)
}

/// Whether the server has one that Sokmo did not install, or somebody uses the service of the package.
pub fn foreign(host: &impl Host) -> Result<bool> {
    if !host.exists(OURS)? && !installed(host, &SERVERS)?.is_empty() {
        return Ok(true);
    }
    let state = host.run(SYSTEMCTL, &["is-active", OWN_UNIT], &[], &[0, 3, 4])?;
    Ok(!matches!(state.trim(), "inactive" | "failed" | "unknown"))
}

/// Changes nothing when all of it is there. After a failure it is safe to call again.
pub fn install(host: &impl Host, php: &Php<'_, impl Host>) -> Result<()> {
    if complete(host)? {
        return Ok(());
    }
    // Another source can be broken and this one read.
    php.apt_get(&["update"])?;
    let known = host.exec("/usr/bin/apt-cache", &["policy", PACKAGES[0]])?;
    let candidate = known.lines().find_map(|line| line.trim().strip_prefix("Candidate: "));
    ensure!(
        candidate.is_some_and(|version| version != "(none)"),
        JobProblem::PackageSource
    );
    php.repair()?;
    if !host.exists(OURS)? {
        host.save(OURS, b"0")?;
    }
    // The package would start it, on a port and without a password.
    host.exec(SYSTEMCTL, &["mask", OWN_UNIT])?;
    ensure!(masked(host)?, "The package's own service is not masked");
    php.put_in(&PACKAGES)?;
    ensure!(complete(host)?, JobProblem::PackagesFailed);
    Ok(())
}

/// On Ubuntu 24.04 the repairs of Valkey come to `noble-updates`, which automatic updates leave out. So Sokmo looks
/// there once a day, for these two packages and only where it installed them. In a unit of its own, because
/// whoever asks can end before apt does.
pub fn raise_if_due(host: &impl Host) -> Result<()> {
    let Some(last) = host.config(OURS)? else { return Ok(()) };
    let last = Duration::from_secs(last.trim().parse().unwrap_or(0));
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    // Also after a clock was set back.
    if now.abs_diff(last) < DAY || codename(host)? != "noble" {
        return Ok(());
    }
    host.exec(
        "/usr/bin/systemd-run",
        &[
            "--quiet",
            "--collect",
            "--unit=sokmo-refresh-redis",
            "--description=Sokmo: updates of Redis",
            // A stop reaches only the agent, which lets dpkg finish.
            "--property=KillMode=mixed",
            "--property=TimeoutStopSec=600",
            "--property=Nice=10",
            "/usr/sbin/sokmo-agent",
            "redis",
            "raise",
        ],
    )?;
    Ok(())
}

/// The work of [`raise_if_due`]. The sites follow as after every run of dpkg: see [`crate::updates`].
pub fn raise(host: &impl Host, php: &Php<'_, impl Host>) -> Result<()> {
    if !host.exists(OURS)? || codename(host)? != "noble" {
        return Ok(());
    }
    // First, so that a mistake comes once a day and not every few minutes.
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    host.save(OURS, now.as_secs().to_string().as_bytes())?;
    let mut args = vec![
        "install",
        "-y",
        "--only-upgrade",
        "--no-remove",
        "--no-install-recommends",
    ];
    args.extend(PACKAGES);
    let trial: Vec<_> = ["-s", "-o", "Debug::NoLocking=true"]
        .into_iter()
        .chain(args.iter().copied())
        .collect();
    match only_ours(&host.exec(APT_GET, &trial)?) {
        None => Ok(()),
        Some(true) => php.put_in(&["--only-upgrade", PACKAGES[0], PACKAGES[1]]),
        Some(false) => {
            eprintln!("The update of Valkey would change other packages too, so it waits");
            Ok(())
        }
    }
}

/// `Inst valkey-tools [7.2.12] (7.2.14 Ubuntu:24.04/noble-updates [amd64])`. `None` when there is nothing to do.
fn only_ours(plan: &str) -> Option<bool> {
    let mut changes = plan
        .lines()
        .filter(|line| ["Inst ", "Remv "].iter().any(|start| line.starts_with(start)))
        .peekable();
    changes.peek()?;
    Some(changes.all(|line| {
        let name = line.strip_prefix("Inst ").and_then(|rest| rest.split(' ').next());
        name.is_some_and(|name| PACKAGES.contains(&name))
            && ["Ubuntu:24.04/noble-updates", "Ubuntu:24.04/noble-security"]
                .iter()
                .any(|source| line.contains(source))
    }))
}

#[cfg(test)]
mod tests {
    use super::only_ours;

    #[test]
    fn a_raise_takes_only_valkey_and_only_from_ubuntu() {
        let tools = "Inst valkey-tools [7.2.12+dfsg1-0ubuntu0.1] (7.2.14+dfsg1-0ubuntu0.1 Ubuntu:24.04/noble-updates [amd64])\n";
        let server = tools.replace("valkey-tools", "valkey-server");
        assert_eq!(only_ours("Reading package lists...\n0 upgraded\n"), None);
        assert_eq!(
            only_ours(&format!("{tools}{server}Conf valkey-tools (7.2.14)\n")),
            Some(true)
        );
        for other in [
            "Inst libc6 [2.39] (2.39-1 Ubuntu:24.04/noble-updates [amd64])\n",
            "Remv shop-tools [1.0]\n",
            "Inst valkey-server [7.2] (9.0 Somebody:noble [amd64])\n",
        ] {
            assert_eq!(only_ours(&format!("{tools}{other}")), Some(false), "{other}");
        }
    }
}
