//! Reads what waits from apt's own plan.
//!
//! apt has no stable output for this, so everything has to add up: each planned package is read,
//! and their number is the one apt names. Anything else is an error, never "nothing waits".

use std::collections::{HashMap, HashSet};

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
const NGINX_LABEL: &str = "nginx";
const SOKMO_LABEL: &str = "Sokmo";
/// Keep the answer within the panel's 256 KiB limit.
const NAMED_HOLDS: usize = 50;
/// In the version of every package from the MariaDB source. Ubuntu's own do not have it.
pub const MARIADB_MARK: &str = "+maria~";

pub(super) fn holds(host: &impl Host) -> HashSet<String> {
    host.short(
        "/usr/bin/timeout",
        &["--signal=KILL", "3", "/usr/bin/apt-mark", "showhold"],
        64 * 1024,
    )
    .unwrap_or_default()
    .lines()
    .map(str::trim)
    .filter(|name| !name.is_empty())
    .map(String::from)
    .collect()
}

/// apt 3 plans with a new solver, which leaves held packages alone even with `--ignore-hold`. Both plans
/// that are compared come from the solver that listens to it. apt 2 has only that one.
const HOLD_SOLVER: [&str; 2] = ["-o", "APT::Solver=internal"];

/// Asks apt what it would upgrade. It changes nothing, and needs no lock.
fn simulate(host: &impl Host, options: &[&str]) -> Result<Plan> {
    let mut args = vec!["-q", "-s", "-o", "Debug::NoLocking=true", "--with-new-pkgs"];
    args.extend(options);
    args.push("upgrade");
    plan(&host.exec(APT_GET, &args)?)
}

pub(super) fn count(host: &impl Host, holds: &HashSet<String>) -> Result<Vec<WaitingUpdate>> {
    let [set, solver] = HOLD_SOLVER;
    let plan = if holds.is_empty() {
        simulate(host, &[])?
    } else {
        simulate(host, &[set, solver, "--ignore-hold"])?
    };
    let mut blocked = HashSet::new();
    if !holds.is_empty() && !plan.packages.is_empty() {
        let available: HashMap<_, _> = simulate(host, &HOLD_SOLVER)?
            .packages
            .into_iter()
            .map(|p| (p.apt_name, p.version))
            .collect();
        // Compare only installations. A package already kept back has another reason to wait.
        for package in &plan.packages {
            if available.get(&package.apt_name) != Some(&package.version) {
                blocked.insert(package.apt_name.clone());
            }
        }
    }
    let packages = candidates(host, plan)?;
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let fixes = packages.iter().any(|package| package.kind.is_fix());
    let nightly = fixes && crate::security::automatic_updates(host)?;
    let rules = if fixes {
        host.exec("/usr/bin/apt-config", &["dump", "Unattended-Upgrade"])?
    } else {
        String::new()
    };
    Ok(group(packages, &rules, nightly, holds, &blocked))
}

fn candidates(host: &impl Host, plan: Plan) -> Result<Vec<Package>> {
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
        return Ok(packages);
    }
    let mut args = vec!["policy", "--"];
    args.extend(hidden.iter().map(|&at| packages[at].name.as_str()));
    args.extend(plan.kept_back.iter().map(String::as_str));
    let output = host.exec("/usr/bin/apt-cache", &args)?;
    for at in hidden {
        if security_waits(&output, &packages[at].name) {
            packages[at] = package(
                &packages[at].apt_name,
                &packages[at].version,
                WaitingKind::UbuntuSecurity,
            );
        }
    }
    for name in &plan.kept_back {
        packages.push(candidate(&output, name, ours)?);
    }
    Ok(packages)
}

fn group(
    mut packages: Vec<Package>,
    rules: &str,
    nightly: bool,
    holds: &HashSet<String>,
    blocked: &HashSet<String>,
) -> Vec<WaitingUpdate> {
    // Setup excludes package prefixes. Grouping first would lose their names and mix them with ordinary fixes.
    let families: Vec<_> = rules.lines().filter_map(database_rule).collect();
    let excluded = |package: &Package| {
        matches!(package.kind, WaitingKind::UbuntuSecurity | WaitingKind::Postgresql)
            && families.iter().any(|family| package.name.starts_with(family))
    };
    let held_names: HashSet<_> = holds.iter().map(|name| package_name(name)).collect();
    if holds.len() > NAMED_HOLDS {
        // The panel needs to know about the agent's hold when a source key ends.
        packages.sort_by_key(|package| package.name != "sokmo-agent");
    }
    let mut updates = Vec::new();
    let mut rest = Vec::new();
    for package in packages {
        if updates.len() < NAMED_HOLDS && holds.contains(package.apt_name.as_str()) {
            updates.push(WaitingUpdate {
                held: Some(package.apt_name.clone()),
                by_hand: true,
                ..single(&package, excluded(&package))
            });
        } else {
            rest.push(package);
        }
    }
    // All architectures of the same package must stay at the same version.
    let (stopped, rest): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .partition(|package| held_names.contains(package.name.as_str()) || blocked.contains(&package.apt_name));
    let (kept, stopped) = stopped.into_iter().partition(excluded);
    for mut update in by_program(stopped, false).into_iter().chain(by_program(kept, true)) {
        update.by_hand = true;
        update.blocked_by_hold = true;
        updates.push(update);
    }
    let (kept, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(excluded);
    let (left_out, rest) = rest
        .into_iter()
        .partition(|package| package.kind == WaitingKind::Postgresql && is_left_out(rules, &package.name));
    for mut update in by_program(rest, false) {
        update.by_hand = update.kind.is_fix() && (!nightly || !installs(rules, update.kind));
        updates.push(update);
    }
    for mut update in by_program(left_out, false) {
        update.by_hand = true;
        updates.push(update);
    }
    updates.extend(by_program(kept, true));
    updates.sort_by(|a, b| (a.kind, &a.program).cmp(&(b.kind, &b.program)));
    updates
}

/// Each entry is a pattern for the start of a name. One with more than plain letters matches nothing here.
fn is_left_out(rules: &str, name: &str) -> bool {
    rules.lines().filter_map(left_out).any(|start| name.starts_with(start))
}

fn left_out(line: &str) -> Option<&str> {
    let start = line
        .strip_prefix("Unattended-Upgrade::Package-Blacklist:: \"")?
        .strip_suffix("\";")?;
    Some(start.strip_prefix('^').unwrap_or(start)).filter(|start| !start.is_empty())
}

/// The four prefixes written by keep_from_nightly_updates in 02-packages.sh.
fn database_rule(line: &str) -> Option<&str> {
    left_out(line).filter(|family| matches!(*family, "mysql" | "mariadb" | "percona" | "postgresql"))
}

/// Whether unattended-upgrades takes packages of this kind. Its lists name an origin, `origin=nginx,…` or
/// `Ubuntu:noble-security`, or the address of a source.
fn installs(rules: &str, kind: WaitingKind) -> bool {
    // The start of the names of its packages, as in the rule that keeps an old database.
    let (package, origin, site) = match kind {
        WaitingKind::Php => ("php", "deb.sury.org", super::PHP_HOST),
        WaitingKind::Postgresql => ("postgresql", "apt.postgresql.org", super::POSTGRESQL_HOST),
        WaitingKind::Mysql => ("mysql", MYSQL_LABEL, super::MYSQL_HOST),
        WaitingKind::Mariadb => ("mariadb", MARIADB_LABEL, super::MARIADB_HOST),
        WaitingKind::Nginx => ("nginx", NGINX_LABEL, super::NGINX_HOST),
        WaitingKind::Caddy => ("caddy", "", super::CADDY_HOST),
        WaitingKind::UbuntuSecurity | WaitingKind::Kernel => ("linux", "Ubuntu", "security.ubuntu.com"),
        WaitingKind::Sokmo | WaitingKind::Other | WaitingKind::Unknown => return false,
    };
    // Ubuntu's own list has a word in place of its name.
    let rules = rules.replace("${distro_id}", "Ubuntu");
    let is_ubuntu = matches!(kind, WaitingKind::UbuntuSecurity | WaitingKind::Kernel);
    let mut takes = false;
    for line in rules.lines() {
        let Some((list, value)) = line
            .strip_prefix("Unattended-Upgrade::")
            .and_then(|rest| rest.strip_suffix("\";")?.split_once(":: \""))
        else {
            continue;
        };
        let fits = match list {
            "Package-Blacklist" if kind != WaitingKind::Postgresql && value.trim_start_matches('^') == package => {
                return false;
            }
            "Allowed-Origins" => value.split(':').next() == Some(origin),
            "Origins-Pattern" => value.split(',').any(|part| match part.trim().split_once('=') {
                Some(("origin" | "o", found)) => found == origin,
                Some(("site", address)) => address == site,
                _ => false,
            }),
            _ => false,
        };
        // The other archives of Ubuntu have the same origin.
        takes |= fits && (!is_ubuntu || value.contains("-security"));
    }
    takes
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
    /// Includes the architecture for a foreign package, as in `apt-mark showhold`.
    apt_name: String,
    name: String,
    version: String,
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
        } else if label == NGINX_LABEL {
            kind = WaitingKind::Nginx;
        } else if label == SOKMO_LABEL {
            kind = WaitingKind::Sokmo;
        // Its source has the label `source=none`.
        } else if name == "caddy" && !label.starts_with("Ubuntu") {
            kind = WaitingKind::Caddy;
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
        super::NGINX_HOST => WaitingKind::Nginx,
        super::CADDY_HOST if url.contains(super::CADDY_FOLDER) => WaitingKind::Caddy,
        _ if archive.ends_with("-security") => WaitingKind::UbuntuSecurity,
        _ => WaitingKind::Other,
    }
}

fn package_name(name: &str) -> &str {
    name.split(':').next().unwrap_or(name)
}

fn package(name: &str, version: &str, kind: WaitingKind) -> Package {
    let kernel = kind == WaitingKind::UbuntuSecurity && is_kernel(name);
    Package {
        apt_name: name.into(),
        name: package_name(name).into(),
        version: version.into(),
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
            let version = release(&package.version);
            let end = version.match_indices('.').nth(1)?.0;
            &version[..end]
        }
        _ => return None,
    };
    is_version(found).then_some(found)
}

fn single(package: &Package, kept: bool) -> WaitingUpdate {
    let program = program(package);
    // Its module has a version of its own.
    let is_web_server = matches!(
        (package.kind, package.name.as_str()),
        (WaitingKind::Nginx, "nginx") | (WaitingKind::Caddy, "caddy")
    );
    // An extension has a version of its own.
    let version = release(&package.version);
    let release = program
        .filter(|program| version.strip_prefix(program).is_some_and(|rest| rest.starts_with('.')))
        .map(|_| version.to_owned())
        .or_else(|| is_web_server.then(|| version.to_owned()));
    WaitingUpdate {
        kind: package.kind,
        program: program.map(String::from),
        release,
        packages: 1,
        by_hand: kept,
        held: None,
        blocked_by_hold: false,
        kept_database: match package.kind {
            _ if kept => Some(vec![package.name.clone()]),
            WaitingKind::UbuntuSecurity | WaitingKind::Postgresql => Some(Vec::new()),
            _ => None,
        },
    }
}

fn by_program(packages: Vec<Package>, kept: bool) -> Vec<WaitingUpdate> {
    let mut groups: Vec<WaitingUpdate> = Vec::new();
    for package in &packages {
        let update = single(package, kept);
        match groups
            .iter_mut()
            .find(|group| group.kind == package.kind && group.program == update.program)
        {
            Some(group) => {
                if kept {
                    group.kept_database.get_or_insert_default().push(package.name.clone());
                }
                group.packages += 1;
                group.release = group.release.take().or(update.release);
            }
            None => groups.push(update),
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
            let shared = groups.remove(at);
            if let Some(group) = groups.iter_mut().find(|group| group.kind == kind) {
                group.packages += shared.packages;
                if let Some(names) = shared.kept_database {
                    group.kept_database.get_or_insert_default().extend(names);
                }
            }
        }
    }
    groups
}

#[cfg(test)]
mod tests;
