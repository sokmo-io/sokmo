//! PHP extensions for one site.
//!
//! A package turns its extension on for every site. So the agent turns it off again at once, and a
//! site that wants it gets a folder with links to its ini files, which the site's units name in
//! `PHP_INI_SCAN_DIR` (see [`sokmo_engine::php::extensions::folder`]). [`crate::change`] tries that
//! first.
//!
//! What the agent installed stands in [`STATE`]. Only that is ever turned off or removed: an extension
//! that somebody installed or turned on by hand stays as it is, for every site.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::JobProblem;
use sokmo_engine::php::extensions::{EXTENSIONS, Extension, FOLDERS, PhpExtensions, folder, loaded, variable};
use sokmo_engine::php::{PhpVersion, SiteExtensions, VersionExtensions};

use super::{APT_GET, FinishFirst, Package, Php, SOURCE_PATH, removes_only};
use crate::SYSTEMCTL;
use crate::change;
use crate::host::{self, Host, Lock};
use crate::registry::Record;

/// While it exists, a site has extensions or the agent has installed some, and the timer runs.
const STATE: &str = "/var/lib/sokmo/php-extensions.json";
const PHPDISMOD: &str = "/usr/sbin/phpdismod";
const APT_CACHE: &str = "/usr/bin/apt-cache";
/// Installs a package over itself, also an ini file that is gone.
const RENEW: [&str; 3] = ["--reinstall", "-o", "Dpkg::Options::=--force-confmiss"];

const SERVICE_PATH: &str = "/etc/systemd/system/sokmo-php-extensions.service";
/// Without the two log lines, systemd would write three lines each minute.
const SERVICE: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=End Xdebug and PCOV in time, and remove PHP extensions that no site uses

[Service]
Type=oneshot
ExecStart=/usr/sbin/sokmo-agent php extensions
StandardInput=null
SyslogLevel=warning
LogLevelMax=notice
Nice=10
TimeoutStartSec=20min
# A dpkg that is killed leaves apt broken.
KillMode=mixed
TimeoutStopSec=10min
";
const TIMER_NAME: &str = "sokmo-php-extensions.timer";
const TIMER_PATH: &str = "/etc/systemd/system/sokmo-php-extensions.timer";
const TIMER: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Look after the PHP extensions of the sites every minute
ConditionPathExists=/var/lib/sokmo/php-extensions.json

[Timer]
OnBootSec=1min
OnUnitActiveSec=1min
AccuracySec=10s

[Install]
WantedBy=timers.target
";

pub fn configure(host: &impl Host) -> Result<()> {
    let files = [(SERVICE_PATH, Some(SERVICE)), (TIMER_PATH, Some(TIMER))];
    crate::system::timer(host, TIMER_NAME, files, Some(STATE))
}

/// Held by every job that works with PHP, from the packages to the end of the change. Otherwise a new
/// package could go before its site has it.
pub fn lock(host: &impl Host) -> Result<Lock> {
    host::lock(lock_path(host))
}

fn lock_path(host: &impl Host) -> std::path::PathBuf {
    host.lock_dir().join("sokmo-php-extensions.lock")
}

/// The packages that the agent installed, and whether each is turned off for all sites already.
#[derive(Default, Serialize, Deserialize)]
struct State {
    packages: BTreeMap<String, bool>,
}

impl State {
    fn read(host: &impl Host) -> Result<Self> {
        // After a damaged file the packages stay, as if a person had installed them.
        Ok(host
            .config(STATE)?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    }

    fn save(&self, host: &impl Host) -> Result<()> {
        host.save(STATE, &serde_json::to_vec(self)?)
    }

    fn of(&self, version: PhpVersion) -> Vec<String> {
        let prefix = prefix(version);
        let names = self.packages.keys().filter(|name| name.starts_with(&prefix));
        names.cloned().collect()
    }
}

fn prefix(version: PhpVersion) -> String {
    format!("php{version}-")
}

/// The extensions of the choice that the server neither has nor can install.
pub fn unavailable(host: &impl Host, version: PhpVersion, wanted: PhpExtensions) -> Result<Vec<&'static str>> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let known = known(host)?;
    Ok(wanted
        .iter()
        .filter(|extension| !known.contains(&extension.package(version)))
        .map(|extension| extension.id)
        .collect())
}

/// Every PHP package that the server has or can install.
fn known(host: &impl Host) -> Result<BTreeSet<String>> {
    let names = host.exec(APT_CACHE, &["pkgnames", "php8."])?;
    Ok(names.lines().map(|name| name.trim().to_owned()).collect())
}

/// The ini files that a version reads for every site.
fn everywhere(host: &impl Host, version: PhpVersion) -> Result<BTreeSet<String>> {
    let mut modules = BTreeSet::new();
    for program in ["fpm", "cli"] {
        for name in host.names(&format!("/etc/php/{version}/{program}/conf.d"))? {
            let module = name.strip_suffix(".ini").and_then(|name| name.split_once('-'));
            modules.extend(module.map(|(_, module)| module.to_owned()));
        }
    }
    Ok(modules)
}

/// Makes the folder of the site's extensions, or repairs it. Those that are `held` back get no link.
pub fn link(host: &impl Host, site: &SiteTarget, held: PhpExtensions) -> Result<()> {
    match site.php_ini_folder() {
        Some(folder) => link_in(host, site, &folder, site.php_extensions.without(held)),
        None => Ok(()),
    }
}

/// Where a change tries what will be in the folder that the live site reads.
pub fn trial_folder(site: &SiteTarget) -> String {
    format!("{FOLDERS}/{}/trial", site.slug())
}

/// One that is on for every site gets no link, because PHP complains when it reads the same one twice.
pub fn link_in(host: &impl Host, site: &SiteTarget, folder: &str, extensions: PhpExtensions) -> Result<()> {
    let Some(version) = site.php else { return Ok(()) };
    let everywhere = everywhere(host, version)?;
    let mut links = BTreeMap::new();
    for module in extensions.iter().flat_map(|extension| extension.modules) {
        if everywhere.contains(*module) {
            continue;
        }
        let ini = format!("/etc/php/{version}/mods-available/{module}.ini");
        // Without it the site still works in everything else. A trial and `php status` name it.
        let Some(text) = host.config(&ini)? else { continue };
        links.insert(format!("{}-{module}.ini", priority(&text)), ini);
    }
    host.link(folder, &links)
}

/// Those of the site that PHP does not load now, besides those that are `held` back already.
pub fn broken(host: &impl Host, site: &SiteTarget, held: PhpExtensions) -> Result<PhpExtensions> {
    let (Some(folder), Some(version)) = (site.php_ini_folder(), site.php) else {
        return Ok(PhpExtensions::none());
    };
    let php = Php::new(host, Duration::ZERO);
    let of = |names: Vec<String>| PhpExtensions::of(names.iter().map(String::as_str));
    let on = site.php_extensions.without(held);
    let broken = of(php.failing(version, on, &folder))?;
    if broken != on || on.iter().count() < 2 {
        return Ok(broken);
    }
    // One that ends PHP at its start makes all of them look broken. So each is asked for alone.
    let trial = trial_folder(site);
    let mut alone = PhpExtensions::none();
    for extension in on.iter() {
        let one = PhpExtensions::of([extension.id])?;
        link_in(host, site, &trial, one.with_needs())?;
        alone = alone.and(of(php.failing(version, one, &trial))?);
    }
    host.link(&trial, &BTreeMap::new())?;
    Ok(if alone.is_empty() { on } else { alone })
}

/// Where an ini file stands among the others, read like Debian's own `phpenmod` does.
fn priority(ini: &str) -> u32 {
    ini.lines()
        .find_map(|line| {
            let (name, number) = line.strip_prefix(';')?.split_once('=')?;
            (name.trim() == "priority").then(|| number.trim().parse().ok())?
        })
        .unwrap_or(20)
}

/// Takes away the folders of a site that goes.
pub fn forget(host: &impl Host, site: &SiteTarget) -> Result<()> {
    tidy(host, site.slug(), &BTreeSet::new())
}

fn tidy(host: &impl Host, slug: &str, used: &BTreeSet<String>) -> Result<()> {
    for name in host.names(&format!("{FOLDERS}/{slug}"))? {
        let folder = format!("{FOLDERS}/{slug}/{name}");
        if !used.contains(&folder) {
            host.link(&folder, &BTreeMap::new())?;
        }
    }
    Ok(())
}

/// Those that PHP does not load for `wanted`, given what `php -m` said.
pub fn not_loaded(wanted: PhpExtensions, modules: &str) -> Vec<String> {
    let loaded = loaded(modules);
    wanted
        .iter()
        .filter(|extension| !extension.modules.iter().all(|module| loaded.contains(*module)))
        .map(|extension| extension.id.to_owned())
        .collect()
}

impl<H: Host> Php<'_, H> {
    /// Installs what is missing of `wanted`, turned off for every site. The names of those that the
    /// server cannot install go to `missing`. The caller has the [`lock`].
    pub fn add_extensions(&self, version: PhpVersion, wanted: PhpExtensions, missing: &mut Vec<String>) -> Result<()> {
        self.add_extension_packages(version, wanted, false, missing)
            .map_err(super::with_reason)
    }

    /// Like [`Php::add_extensions`], and installs the newest packages also over those that are there:
    /// a file of theirs can be damaged or gone.
    pub fn renew_extensions(
        &self,
        version: PhpVersion,
        wanted: PhpExtensions,
        missing: &mut Vec<String>,
    ) -> Result<()> {
        self.add_extension_packages(version, wanted, true, missing)
            .map_err(super::with_reason)
    }

    fn add_extension_packages(
        &self,
        version: PhpVersion,
        wanted: PhpExtensions,
        renew: bool,
        missing: &mut Vec<String>,
    ) -> Result<()> {
        let mut state = State::read(self.host)?;
        self.turn_off(&mut state)?;
        if wanted.is_empty() {
            return Ok(());
        }
        // From here on the timer has something to look after.
        state.save(self.host)?;
        self.host.exec(SYSTEMCTL, &["start", TIMER_NAME])?;
        let has = |installed: &[Package], extension: &Extension| {
            let name = extension.package(version);
            installed.iter().any(|package| package.finished && package.name == name)
        };
        let before = self.installed(version)?;
        let absent: Vec<_> = wanted
            .iter()
            .filter(|extension| renew || !has(&before, extension))
            .collect();
        if absent.is_empty() {
            return Ok(());
        }
        self.repair()?;
        let packages: Vec<_> = absent.iter().map(|extension| extension.package(version)).collect();
        if renew {
            // Without an answer, the newest that the server knows has to do.
            self.apt_get(&["update"])?;
        }
        let mut plan = self.plan(&packages, renew);
        if plan.is_err() && !renew {
            // The lists can be old.
            self.apt_get(&["update"])?;
            plan = self.plan(&packages, renew);
        }
        let Ok(plan) = plan else {
            let alone = |extension: &&Extension| self.plan(&[extension.package(version)], renew).is_err();
            let mut names: Vec<_> = absent.iter().copied().filter(alone).collect();
            if names.is_empty() {
                names = absent;
            }
            missing.extend(names.iter().map(|extension| extension.id.to_owned()));
            return Err(JobProblem::ExtensionsUnavailable.into());
        };

        // Written first, so that whatever happens to this process, the timer knows what to do with them.
        let prefix = prefix(version);
        for name in plan.lines().filter_map(|line| line.strip_prefix("Inst ")) {
            let name = name.split(' ').next().unwrap_or_default();
            if name.starts_with(&prefix) && !before.iter().any(|package| package.name == name) {
                state.packages.insert(name.into(), false);
            }
        }
        if renew {
            // Its package can turn it on for every site again. One that somebody turned on stays on.
            let on = everywhere(self.host, version)?;
            for extension in &absent {
                if let Some(off) = state.packages.get_mut(&extension.package(version)) {
                    *off &= extension.modules.iter().any(|module| on.contains(*module));
                }
            }
        }
        state.save(self.host)?;

        let mut args = vec!["install", "-y", "--no-remove", "--no-install-recommends"];
        if renew {
            args.extend(RENEW);
        }
        args.extend(packages.iter().map(String::as_str));
        let download: Vec<_> = args.iter().copied().chain(["--download-only"]).collect();
        if !self.apt_get(&download)? {
            self.apt_get(&["update"])?;
            ensure!(self.apt_get(&download)?, JobProblem::PackagesFailed);
        }
        {
            let _finish = FinishFirst::new();
            ensure!(self.apt_get(&args)?, JobProblem::PackagesFailed);
            self.turn_off(&mut state)?;
        }
        let after = self.installed(version)?;
        ensure!(
            absent.iter().all(|extension| has(&after, extension)),
            JobProblem::PackagesFailed
        );
        Ok(())
    }

    /// What apt would do. It changes nothing and needs no lock.
    fn plan(&self, packages: &[String], renew: bool) -> Result<String> {
        let mut args = vec![
            "-s",
            "-o",
            "Debug::NoLocking=true",
            "install",
            "-y",
            "--no-remove",
            "--no-install-recommends",
        ];
        if renew {
            args.extend(RENEW);
        }
        args.extend(packages.iter().map(String::as_str));
        self.host.exec(APT_GET, &args)
    }

    /// Turns off what the agent installed and did not turn off yet, and forgets what is gone. An
    /// extension that somebody turns on for every site afterwards stays on.
    fn turn_off(&self, state: &mut State) -> Result<()> {
        for version in PhpVersion::ALL {
            let ours = state.of(version);
            if ours.is_empty() {
                continue;
            }
            let installed = self.installed(version)?;
            for name in ours {
                if !installed.iter().any(|package| package.name == name) {
                    state.packages.remove(&name);
                    state.save(self.host)?;
                    continue;
                }
                if state.packages.get(&name) == Some(&true) {
                    continue;
                }
                let own = [name.trim_start_matches(&prefix(version))];
                let modules = Extension::of_package(&name, version).map_or(&own[..], |extension| extension.modules);
                let number = version.to_string();
                let mut args = vec!["-v", number.as_str(), "-s", "ALL"];
                args.extend(modules);
                self.host.exec(PHPDISMOD, &args)?;
                // It also ends well when it did nothing.
                let on = everywhere(self.host, version)?;
                ensure!(
                    !modules.iter().any(|module| on.contains(*module)),
                    "{name} is still on for every site"
                );
                state.packages.insert(name, true);
                state.save(self.host)?;
            }
        }
        Ok(())
    }

    /// Removes the packages that the agent installed and that nobody uses any more.
    fn remove_unused(&self, state: &mut State, used: &BTreeSet<String>) -> Result<()> {
        for version in PhpVersion::ALL {
            let on = everywhere(self.host, version)?;
            let unused: Vec<_> = state
                .of(version)
                .into_iter()
                .filter(|name| !used.contains(name))
                .filter(|name| {
                    // Somebody turned it on for every site.
                    !Extension::of_package(name, version)
                        .is_some_and(|extension| extension.modules.iter().any(|module| on.contains(*module)))
                })
                .collect();
            if unused.is_empty() {
                continue;
            }
            let installed = self.installed(version)?;
            let unused: Vec<_> = installed
                .into_iter()
                .filter(|package| unused.contains(&package.name))
                .collect();
            let mut going = Vec::new();
            for package in &unused {
                let trial = [
                    "-s",
                    "-o",
                    "Debug::NoLocking=true",
                    "remove",
                    "-y",
                    "-o",
                    "APT::Get::AutomaticRemove=false",
                    &package.name,
                ];
                if removes_only(&self.host.exec(APT_GET, &trial)?, &unused) {
                    going.push(package.name.as_str());
                } else {
                    // Another package needs it now, so it is not the agent's to remove.
                    state.packages.remove(&package.name);
                    state.save(self.host)?;
                }
            }
            if going.is_empty() {
                continue;
            }
            let mut args = vec!["remove", "-y", "-o", "APT::Get::AutomaticRemove=false"];
            args.extend(&going);
            let _finish = FinishFirst::new();
            ensure!(self.apt_get(&args)?, JobProblem::PackagesFailed);
            for name in going {
                state.packages.remove(name);
            }
            state.save(self.host)?;
        }
        Ok(())
    }

    pub(super) fn version_extensions(
        &self,
        installed: &BTreeMap<PhpVersion, Vec<String>>,
    ) -> Result<Vec<VersionExtensions>> {
        if self.host.config(SOURCE_PATH)?.is_none() {
            return Ok(Vec::new());
        }
        // Without apt's answer, what is installed can still be told.
        let known = known(self.host).unwrap_or_default();
        let mut versions = Vec::new();
        for version in PhpVersion::ALL {
            let here = installed.get(&version).map(Vec::as_slice).unwrap_or_default();
            let on = everywhere(self.host, version)?;
            let those = |keep: &dyn Fn(&Extension) -> bool| -> Vec<String> {
                let offered = EXTENSIONS.iter().filter(|extension| extension.offered());
                offered
                    .filter(|extension| keep(extension))
                    .map(|extension| extension.id.into())
                    .collect()
            };
            let has = |extension: &Extension| here.contains(&extension.package(version));
            versions.push(VersionExtensions {
                version,
                installed: those(&has),
                available: those(&|extension| has(extension) || known.contains(&extension.package(version))),
                everywhere: those(&|extension| {
                    has(extension) && extension.modules.iter().all(|module| on.contains(*module))
                }),
            });
        }
        Ok(versions)
    }

    pub fn site_extensions(&self, records: &[Record]) -> Result<Vec<SiteExtensions>> {
        let mut asked: Vec<((PhpVersion, PhpExtensions, PhpExtensions), Vec<String>)> = Vec::new();
        let mut sites = Vec::new();
        for record in records {
            let site = record.site.target()?;
            let (on, Some(version), Some(folder)) = (site.php_extensions, site.php, site.php_ini_folder()) else {
                continue;
            };
            // Those that are held back have no link there, so PHP does not name them either.
            let question = (version, on, record.site.php_extensions_held);
            let failing = match asked.iter().find(|(other, _)| *other == question) {
                Some((_, failing)) => failing.clone(),
                None => {
                    let failing = self.failing(version, on, &folder);
                    asked.push((question, failing.clone()));
                    failing
                }
            };
            sites.push(SiteExtensions {
                site: site.id,
                on,
                until: record.site.php_extensions_until,
                failing,
            });
        }
        Ok(sites)
    }

    fn failing(&self, version: PhpVersion, on: PhpExtensions, folder: &str) -> Vec<String> {
        let mut failing = BTreeSet::new();
        for program in ["/usr/sbin/php-fpm", "/usr/bin/php"] {
            let program = format!("{program}{version}");
            let modules = self
                .host
                .exec("/usr/bin/env", &[&variable(folder), &program, "-m"])
                .unwrap_or_default();
            failing.extend(not_loaded(on, &modules));
        }
        failing.into_iter().collect()
    }
}

/// Before dpkg removes the agent, because nobody ends Xdebug and PCOV after that. All else stays as it is.
pub fn end_all_temporary(host: &impl Host) -> Result<()> {
    let _lock = host::try_lock(lock_path(host))?.context("Another job is working with PHP on this server.")?;
    let mut failed = Vec::new();
    for record in crate::registry::readable(host, &mut failed)? {
        if record.site.php_extensions.temporary()
            && let Err(error) = change::end_for_removal(host, record.site.id)
        {
            failed.push(format!("{}: {error}.", record.site.domain));
        }
    }
    ensure!(failed.is_empty(), "{}", failed.join(" "));
    Ok(())
}

/// Every minute, while there is something to look after. It needs no panel, so Xdebug also ends when
/// nobody is there, and after a restart of the server.
pub fn look_after(host: &impl Host, now: Duration) -> Result<()> {
    let Some(_lock) = host::try_lock(lock_path(host))? else {
        return Ok(());
    };
    let mut failed = Vec::new();
    let mut note = |what: &str, result: Result<()>| {
        if let Err(error) = result {
            failed.push(format!("{what}: {error:#}"));
        }
    };
    for record in host.records()? {
        if record.site.php_extensions_until.is_some_and(|until| over(until, now)) {
            let id = record.site.id;
            note(&format!("site {id}"), change::end_temporary(host, id));
        }
    }

    let mut packages = BTreeSet::new();
    let mut folders = BTreeSet::new();
    for record in host.records()?.iter().filter(|record| record.site.php.is_some()) {
        for (site, held) in change::possible(host, record)? {
            let Some(version) = site.php else { continue };
            packages.extend(site.php_extensions.iter().map(|extension| extension.package(version)));
            // A change that was cut off can want the same folder. The site's record comes first.
            if let Some(folder) = folder(site.slug(), version, site.php_extensions)
                && folders.insert(folder)
            {
                note(&format!("site {}", site.id), link(host, &site, held));
            }
        }
    }
    for slug in host.names(FOLDERS)? {
        note(&slug, tidy(host, &slug, &folders));
    }

    let php = Php::new(host, Duration::ZERO);
    let mut state = State::read(host)?;
    let result = php
        .turn_off(&mut state)
        .and_then(|()| php.remove_unused(&mut state, &packages));
    match result {
        // The next minute comes soon.
        Err(error) if error.downcast_ref() == Some(&JobProblem::PackagesBusy) => {}
        result => note("packages", result),
    }
    if packages.is_empty() && state.packages.is_empty() {
        host.install(STATE, None)?;
        host.exec(SYSTEMCTL, &["stop", TIMER_NAME])?;
    }
    ensure!(failed.is_empty(), "{}", failed.join("; "));
    Ok(())
}

/// A clock that was set back must not keep Xdebug on for years.
fn over(until: u64, now: Duration) -> bool {
    let longest = u64::from(*sokmo_engine::php::extensions::MINUTES.end()) * 60;
    until <= now.as_secs() || until - now.as_secs() > longest
}

#[cfg(test)]
mod tests;
