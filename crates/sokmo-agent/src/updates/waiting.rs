//! Reads what waits from apt's own plan.
//!
//! apt has no stable output for this, so everything has to add up: each planned package is read,
//! and their number is the one apt names. Anything else is an error, never "nothing waits".

use anyhow::{Context, Result, bail, ensure};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::updates::{WaitingKind, WaitingUpdate};

use crate::host::Host;
use crate::php::APT_GET;

/// In the version of every package from the PHP source, which has no label in apt's plan.
pub const PHP_MARK: &str = "debsuryorg";
const POSTGRESQL_LABEL: &str = "PostgreSQL for Debian/Ubuntu repository";
const MYSQL_LABEL: &str = "MySQL";
const MARIADB_LABEL: &str = "MariaDB";
/// In the version of every package from the MariaDB source. Ubuntu's own do not have it.
pub const MARIADB_MARK: &str = "+maria~";

/// Asks apt what it would upgrade. It changes nothing, and needs no lock.
pub fn count(host: &impl Host) -> Result<Vec<WaitingUpdate>> {
    // A held package waits too.
    let output = host.exec(
        APT_GET,
        &[
            "-q",
            "-s",
            "-o",
            "Debug::NoLocking=true",
            "--with-new-pkgs",
            "--ignore-hold",
            "upgrade",
        ],
    )?;
    let plan = plan(&output)?;
    let ours = match crate::database::there(host)? {
        Some(DatabaseKind::Mysql) => Some(WaitingKind::Mysql),
        Some(DatabaseKind::Mariadb) => Some(WaitingKind::Mariadb),
        Some(DatabaseKind::Postgresql) | None => None,
    };
    let mut packages = plan.packages;
    for package in &mut packages {
        package.kind = owned(package.kind, ours);
    }
    // apt plans the newest version, and says nothing of a security fix that is older than that one.
    let hidden: Vec<usize> = (0..packages.len())
        .filter(|&at| packages[at].kind == WaitingKind::Other)
        .collect();
    if hidden.is_empty() && plan.kept_back.is_empty() {
        return Ok(group(packages));
    }
    let mut args = vec!["policy", "--"];
    args.extend(hidden.iter().map(|&at| packages[at].name.as_str()));
    args.extend(plan.kept_back.iter().map(String::as_str));
    let output = host.exec("/usr/bin/apt-cache", &args)?;
    for at in hidden {
        if security_waits(&output, &packages[at].name) {
            packages[at] = package(&packages[at].name, &packages[at].release, WaitingKind::UbuntuSecurity);
        }
    }
    for name in &plan.kept_back {
        packages.push(candidate(&output, name, ours)?);
    }
    Ok(group(packages))
}

/// Only the database that Sokmo installed, `ours`, gets its updates by itself. For another one the maker is
/// like any other source.
fn owned(kind: WaitingKind, ours: Option<WaitingKind>) -> WaitingKind {
    if matches!(kind, WaitingKind::Mysql | WaitingKind::Mariadb) && Some(kind) != ours {
        WaitingKind::Other
    } else {
        kind
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Package {
    name: String,
    release: String,
    kind: WaitingKind,
}

#[derive(Debug, PartialEq, Eq)]
struct Plan {
    packages: Vec<Package>,
    /// apt found a newer version but does not install it by itself.
    kept_back: Vec<String>,
}

fn plan(output: &str) -> Result<Plan> {
    let mut packages = Vec::new();
    let mut kept_back = Vec::new();
    // Ubuntu gives an update to a part of all servers first. For the others it does not wait yet.
    let mut phased = 0;
    let mut counts = None;
    let mut list = "";
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("Inst ") {
            packages.push(planned(rest).with_context(|| format!("Unexpected line: {line}"))?);
        } else if let Some(names) = line.strip_prefix("  ") {
            let names = names.split_whitespace().map(|name| name.trim_end_matches('*'));
            match list {
                "kept back" => kept_back.extend(names.map(String::from)),
                "phased" => phased += names.count(),
                _ => {}
            }
        } else if line.ends_with(" not upgraded.") {
            counts = Some(summary(line).with_context(|| format!("Unexpected line: {line}"))?);
        } else {
            list = match line {
                "The following packages have been kept back:" => "kept back",
                "The following upgrades have been deferred due to phasing:" => "phased",
                _ => "",
            };
        }
    }
    let (planned, left) = counts.context("apt did not finish its plan")?;
    ensure!(
        planned == packages.len(),
        "apt plans {planned} packages, but {} were read",
        packages.len()
    );
    ensure!(
        left == kept_back.len() + phased,
        "apt leaves {left} packages, but {} were read",
        kept_back.len() + phased
    );
    Ok(Plan { packages, kept_back })
}

/// `3 upgraded, 4 newly installed, 0 to remove and 28 not upgraded.` Returns how many packages it
/// would unpack, and how many it leaves.
fn summary(line: &str) -> Option<(usize, usize)> {
    let (parts, left) = line.strip_suffix(" not upgraded.")?.split_once(" to remove and ")?;
    let mut planned = 0;
    for part in parts.split(", ") {
        let (number, what) = part.split_once(' ').unwrap_or((part, "to remove"));
        let number: usize = number.parse().ok()?;
        match what {
            "upgraded" | "newly installed" | "reinstalled" | "downgraded" => planned += number,
            "to remove" => {}
            _ => return None,
        }
    }
    Some((planned, left.parse().ok()?))
}

/// `libssl3t64 [3.0.13-0ubuntu3.6] (3.0.13-0ubuntu3.7 Ubuntu:24.04/noble-security [amd64])`
fn planned(text: &str) -> Option<Package> {
    let (before, rest) = text.split_once(" (")?;
    let name = before.split(' ').next()?;
    let (inside, _) = rest.split_once(')')?;
    let (version, rest) = inside.split_once(' ')?;
    let (origins, arch) = rest.rsplit_once(" [")?;
    if name.is_empty() || version.is_empty() || !arch.ends_with(']') {
        return None;
    }
    let mut kind = WaitingKind::Other;
    for origin in origins.split(", ") {
        let (label, suite) = origin.split_once(':').unwrap_or(("", origin));
        if label.starts_with("Ubuntu") && suite.ends_with("-security") {
            kind = WaitingKind::UbuntuSecurity;
        } else if label == POSTGRESQL_LABEL {
            kind = WaitingKind::Postgresql;
        } else if label == MYSQL_LABEL {
            kind = WaitingKind::Mysql;
        } else if label == MARIADB_LABEL {
            kind = WaitingKind::Mariadb;
        } else if label.is_empty() && version.contains(PHP_MARK) {
            kind = WaitingKind::Php;
        }
    }
    Some(package(name, version, kind))
}

/// The lines of `apt-cache policy` about one package.
fn policy<'a>(output: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let title = format!("{name}:");
    output
        .lines()
        .skip_while(move |line| *line != title)
        .skip(1)
        .take_while(|line| line.starts_with(' '))
}

/// Whether the security archive has a version above the installed one. The newest version comes first.
fn security_waits(output: &str, name: &str) -> bool {
    let mut found = false;
    for line in policy(output, name) {
        if line.starts_with(" *** ") {
            return found;
        }
        if let [_, url, suite, ..] = line.split_whitespace().collect::<Vec<_>>().as_slice()
            && url.contains("://")
        {
            found |= source_kind(url, suite) == WaitingKind::UbuntuSecurity;
        }
    }
    // Not installed yet.
    false
}

/// Reads one package from `apt-cache policy`: its candidate, and the sources that have it.
fn candidate(output: &str, name: &str, ours: Option<WaitingKind>) -> Result<Package> {
    let mut version = None;
    let mut inside = false;
    let mut kind = None;
    for line in policy(output, name) {
        if let Some(found) = line.strip_prefix("  Candidate: ") {
            version = Some(found.trim());
        } else if line.starts_with("     ") || line.starts_with(" *** ") {
            let words: Vec<&str> = line.trim_start_matches(" ***").split_whitespace().collect();
            match words.as_slice() {
                // A version and its priority, then one line for each source.
                [found, priority] if priority.parse::<i32>().is_ok() => inside = Some(*found) == version,
                [_, url, suite, ..] if inside && url.contains("://") => {
                    let found = owned(source_kind(url, suite), ours);
                    if kind.is_none_or(|kind| kind == WaitingKind::Other) {
                        kind = Some(found);
                    }
                }
                _ => {}
            }
        }
    }
    if kind == Some(WaitingKind::Other) && security_waits(output, name) {
        kind = Some(WaitingKind::UbuntuSecurity);
    }
    match (version, kind) {
        (Some(version), Some(kind)) if version != "(none)" => Ok(package(name, version, kind)),
        _ => bail!("apt does not say where {name} comes from"),
    }
}

fn source_kind(url: &str, suite: &str) -> WaitingKind {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default();
    let archive = suite.split('/').next().unwrap_or_default();
    match host {
        super::PHP_HOST => WaitingKind::Php,
        super::POSTGRESQL_HOST => WaitingKind::Postgresql,
        super::MYSQL_HOST => WaitingKind::Mysql,
        super::MARIADB_HOST => WaitingKind::Mariadb,
        _ if archive.ends_with("-security") => WaitingKind::UbuntuSecurity,
        _ => WaitingKind::Other,
    }
}

fn package(name: &str, version: &str, kind: WaitingKind) -> Package {
    let kernel = kind == WaitingKind::UbuntuSecurity && is_kernel(name);
    Package {
        name: name.split(':').next().unwrap_or(name).into(),
        release: release(version).into(),
        kind: if kernel { WaitingKind::Kernel } else { kind },
    }
}

/// `2:8.4.29-1+debsuryorg24.04.1+1` is release 8.4.29.
fn release(version: &str) -> &str {
    let version = version.split_once(':').map_or(version, |(_, rest)| rest);
    version.split(['-', '+', '~']).next().unwrap_or(version)
}

/// Not everything with this name is a part of the kernel that runs.
fn is_kernel(name: &str) -> bool {
    name.starts_with("linux-")
        && ![
            "linux-libc-dev",
            "linux-firmware",
            "linux-base",
            "linux-tools",
            "linux-doc",
            "linux-perf",
        ]
        .iter()
        .any(|other| name.starts_with(other))
}

/// `8.4` for `php8.4-fpm`, `18` for `postgresql-18` and `postgresql-client-18`, and `9.7` for every
/// package of MySQL 9.7: only its release says the version, as with MariaDB.
fn program(package: &Package) -> Option<&str> {
    let is_version = |text: &str| text.bytes().all(|b| b.is_ascii_digit() || b == b'.') && !text.is_empty();
    let found = match package.kind {
        WaitingKind::Php => package.name.strip_prefix("php")?.split('-').next()?,
        WaitingKind::Postgresql => package
            .name
            .strip_prefix("postgresql-")?
            .trim_start_matches("client-")
            .split('-')
            .next()?,
        // Its source also has the program that connects servers, with a version of its own.
        WaitingKind::Mariadb if package.name.starts_with("galera") => return None,
        WaitingKind::Mysql | WaitingKind::Mariadb => {
            let end = package.release.match_indices('.').nth(1)?.0;
            &package.release[..end]
        }
        _ => return None,
    };
    is_version(found).then_some(found)
}

fn group(packages: Vec<Package>) -> Vec<WaitingUpdate> {
    let mut groups: Vec<WaitingUpdate> = Vec::new();
    for package in &packages {
        let program = program(package);
        // An extension has a version of its own.
        let release = program
            .filter(|program| {
                package
                    .release
                    .strip_prefix(program)
                    .is_some_and(|rest| rest.starts_with('.'))
            })
            .map(|_| package.release.clone());
        match groups
            .iter_mut()
            .find(|group| group.kind == package.kind && group.program.as_deref() == program)
        {
            Some(group) => {
                group.packages += 1;
                group.release = group.release.take().or(release);
            }
            None => groups.push(WaitingUpdate {
                kind: package.kind,
                program: program.map(String::from),
                release,
                packages: 1,
            }),
        }
    }
    // Shared packages, such as php-common, belong to the versions that wait with them.
    for kind in [WaitingKind::Php, WaitingKind::Postgresql] {
        let shared = groups
            .iter()
            .position(|group| group.kind == kind && group.program.is_none());
        if let Some(at) = shared
            && groups.iter().any(|group| group.kind == kind && group.program.is_some())
        {
            let count = groups.remove(at).packages;
            if let Some(group) = groups.iter_mut().find(|group| group.kind == kind) {
                group.packages += count;
            }
        }
    }
    groups.sort_by(|a, b| (a.kind, &a.program).cmp(&(b.kind, &b.program)));
    groups
}

#[cfg(test)]
mod tests;
