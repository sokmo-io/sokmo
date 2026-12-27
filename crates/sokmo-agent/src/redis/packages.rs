//! Valkey from Ubuntu, which speaks the language of Redis. Its own service never starts: each site has one.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use sokmo_engine::job::JobProblem;

use crate::SYSTEMCTL;
use crate::host::Host;
use crate::php::{APT_GET, Php, codename};

const PACKAGES: [&str; 2] = ["valkey-server", "valkey-tools"];

const INSTALL: [&str; 4] = ["install", "-y", "--no-remove", "--no-install-recommends"];

/// systemd has it for as long as [`raise`] works. The Redis of a site is `<site>-redis.service`, and no unit of a site
/// ends as this one.
pub const RAISE: &str = "sokmo-redis-refresh.service";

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
    // Another source can have a newer one, or a newer part of it.
    let plan = trial(host, &INSTALL)?;
    let changes = changes(&plan).filter(|changes| changes.iter().all(|change| change.from_ubuntu));
    let changes = changes.context(JobProblem::PackageSource)?;
    if !host.exists(OURS)? {
        host.save(OURS, b"0")?;
    }
    // The package would start it, on a port and without a password.
    host.exec(SYSTEMCTL, &["mask", OWN_UNIT])?;
    ensure!(masked(host)?, "The package's own service is not masked");
    php.put_in(&versions(&changes).each_ref().map(String::as_str))?;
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
            &format!("--unit={RAISE}"),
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
    let plan = trial(host, &[&INSTALL[..], &["--only-upgrade"]].concat())?;
    let ours = |change: &Change| change.from_ubuntu && PACKAGES.contains(&change.package);
    match changes(&plan) {
        Some(changes) if changes.is_empty() => Ok(()),
        Some(changes) if changes.iter().all(ours) => {
            let [server, tools] = versions(&changes);
            php.put_in(&["--only-upgrade", &server, &tools])
        }
        _ => {
            eprintln!("The update of Valkey would change other packages too, so it waits");
            Ok(())
        }
    }
}

/// What apt would do with both packages.
fn trial(host: &impl Host, args: &[&str]) -> Result<String> {
    let args = [&["-s", "-o", "Debug::NoLocking=true"], args, &PACKAGES].concat();
    host.exec(APT_GET, &args)
}

/// A package that apt installs or finishes.
struct Change<'a> {
    package: &'a str,
    version: &'a str,
    /// Every source that has this version is one of Ubuntu.
    from_ubuntu: bool,
}

/// `Inst valkey-tools [7.2.12] (7.2.14 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])`, and the same
/// with `Conf`, which runs the scripts of the package. `None` when apt would remove something, or says anything else.
fn changes(plan: &str) -> Option<Vec<Change<'_>>> {
    let lines = plan
        .lines()
        .filter(|line| ["Inst ", "Conf ", "Remv "].iter().any(|start| line.starts_with(start)));
    lines
        .map(|line| {
            let rest = line.strip_prefix("Inst ").or_else(|| line.strip_prefix("Conf "))?;
            let (package, rest) = rest.split_once(' ')?;
            let (about, _) = rest.split_once('(')?.1.split_once(')')?;
            let about = about.split_once(" [").map_or(about, |(about, _)| about);
            let (version, sources) = about.split_once(' ').unwrap_or((about, ""));
            // The other two are the longer support of Ubuntu Pro.
            let from_ubuntu = sources.split(", ").all(|source| {
                let name = source.split(':').next();
                matches!(name, Some("Ubuntu" | "UbuntuESMApps" | "UbuntuESM"))
            });
            Some(Change {
                package,
                version,
                from_ubuntu,
            })
        })
        .collect()
}

/// Both packages as apt was asked about them, because its lists can change until the installation.
fn versions(changes: &[Change]) -> [String; 2] {
    PACKAGES.map(|package| {
        let change = changes.iter().find(|change| change.package == package);
        change.map_or(package.to_owned(), |change| format!("{package}={}", change.version))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_says_what_apt_changes_and_from_where() {
        let read = |plan| {
            let changes = changes(plan)?.into_iter();
            Some(
                changes
                    .map(|c| (c.package, c.version, c.from_ubuntu))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(read("Reading package lists...\n0 upgraded\n"), Some(vec![]));
        for (line, is) in [
            (
                "Inst valkey-tools [7.2.12] (7.2.14 Ubuntu:24.04/noble-updates [amd64]) [valkey-server:amd64 ]",
                ("valkey-tools", "7.2.14", true),
            ),
            (
                "Conf valkey-tools (7.2.14 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])",
                ("valkey-tools", "7.2.14", true),
            ),
            (
                "Inst valkey-server (7.2.15 UbuntuESMApps:24.04/noble-apps-security [amd64])",
                ("valkey-server", "7.2.15", true),
            ),
            (
                "Inst valkey-server (9.0 Somebody:noble [amd64])",
                ("valkey-server", "9.0", false),
            ),
            (
                "Inst valkey-server (9.0 Ubuntu:24.04/noble, Somebody:noble [amd64])",
                ("valkey-server", "9.0", false),
            ),
            // No source has it any more.
            ("Conf shop-tools (1.0 [amd64])", ("shop-tools", "1.0", false)),
            ("Conf shop-tools (1.0)", ("shop-tools", "1.0", false)),
        ] {
            assert_eq!(read(line), Some(vec![is]), "{line}");
        }
        assert_eq!(read("Remv shop-tools [1.0]\n"), None);
        assert_eq!(read("Inst valkey-server\n"), None);
    }

    #[test]
    fn apt_gets_the_versions_that_it_was_asked_about() {
        let plan = "Inst valkey-server (9.0.6-0ubuntu0.1 Ubuntu:26.04/resolute [amd64])\n";
        assert_eq!(
            versions(&changes(plan).unwrap()),
            ["valkey-server=9.0.6-0ubuntu0.1", "valkey-tools"]
        );
    }
}
