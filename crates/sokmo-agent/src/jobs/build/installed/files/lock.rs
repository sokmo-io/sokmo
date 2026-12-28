//! What the lock file of npm says: which packages have scripts, and which of them belong on this server.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};

use serde::Deserialize;
use serde::de::IgnoredAny;
use sokmo_engine::build::Packages;

use super::is_web_address;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageLock {
    lockfile_version: u32,
    packages: BTreeMap<String, Locked>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Locked {
    link: bool,
    in_bundle: bool,
    resolved: Option<String>,
    integrity: Option<String>,
    has_install_script: bool,
    optional: bool,
    os: Vec<String>,
    cpu: Vec<String>,
    libc: Vec<String>,
    dependencies: BTreeMap<String, IgnoredAny>,
    optional_dependencies: BTreeMap<String, IgnoredAny>,
    peer_dependencies: BTreeMap<String, IgnoredAny>,
    /// Only the app itself has them here.
    dev_dependencies: BTreeMap<String, IgnoredAny>,
    /// npm changed the package with a file of the app.
    patched: Option<IgnoredAny>,
    npm_extension_applied: Option<IgnoredAny>,
}

impl PackageLock {
    /// The packages here whose scripts run, when the lock file alone says what every package is.
    pub fn scripts(&self) -> Result<Vec<String>, Packages> {
        // Version 1 does not say which packages have scripts.
        if !matches!(self.lockfile_version, 2 | 3) {
            return Err(Packages::Unclear);
        }
        let mut scripts = Vec::new();
        for (place, package) in self.packages.iter().filter(|(place, _)| !place.is_empty()) {
            let from = package.resolved.as_deref();
            if package.link
                || !place.starts_with("node_modules/")
                || from.is_some_and(|from| from.starts_with("file:"))
                || package.patched.is_some()
                || package.npm_extension_applied.is_some()
            {
                return Err(Packages::OwnFiles);
            }
            let is_fixed = package.integrity.as_deref().is_some_and(is_sum);
            if !package.in_bundle && !(is_fixed && from.is_none_or(is_web_address)) {
                return Err(Packages::Unclear);
            }
            if !Path::new(place)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            {
                return Err(Packages::Unclear);
            }
            if !package.has_install_script || !package.is_for_here() {
                continue;
            }
            let name = place.rsplit("node_modules/").next().unwrap_or_default();
            // npm removes an optional package whose script fails, and only while it installs.
            if package.optional || package.in_bundle || !is_package_name(name) {
                return Err(Packages::Unclear);
            }
            scripts.push(name.to_owned());
        }
        scripts.sort_unstable();
        scripts.dedup();
        Ok(scripts)
    }

    /// Where the packages are that npm installs on this server: all that lead from the app to each other, without
    /// those for another one. When npm cannot get an optional package, it says so and goes on.
    pub fn expected(&self) -> Result<Vec<String>, Packages> {
        if !self.packages.contains_key("") {
            return Err(Packages::Unclear);
        }
        let (mut found, mut open) = (BTreeSet::new(), vec![""]);
        while let Some(place) = open.pop() {
            let package = &self.packages[place];
            let names = [
                &package.dependencies,
                &package.optional_dependencies,
                &package.peer_dependencies,
                &package.dev_dependencies,
            ];
            for name in names.into_iter().flat_map(BTreeMap::keys) {
                if let Some(next) = self.find(place, name)
                    && self.packages[next].is_for_here()
                    && found.insert(next)
                {
                    open.push(next);
                }
            }
        }
        Ok(found.into_iter().map(str::to_owned).collect())
    }

    /// The package that this name leads to from there, as Node.js looks for it: beside it, then one folder up.
    fn find(&self, from: &str, name: &str) -> Option<&str> {
        let mut above = from;
        loop {
            let place = format!("{above}/node_modules/{name}");
            if let Some((place, _)) = self.packages.get_key_value(place.trim_start_matches('/')) {
                return Some(place);
            }
            if above.is_empty() {
                return None;
            }
            above = above
                .rsplit_once("node_modules/")
                .map_or("", |(above, _)| above.trim_end_matches('/'));
        }
    }
}

/// Whether all of them are in this folder.
pub fn are_there(folder: &Path, expected: &[String]) -> bool {
    expected
        .iter()
        .all(|place| fs::symlink_metadata(folder.join(place).join("package.json")).is_ok())
}

impl Locked {
    fn is_for_here(&self) -> bool {
        let cpu = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => other,
        };
        allows(&self.os, "linux") && allows(&self.cpu, cpu) && allows(&self.libc, "glibc")
    }
}

/// As npm reads such a list: `!darwin` is everything but that.
fn allows(list: &[String], here: &str) -> bool {
    let not = |entry: &String| entry.strip_prefix('!').map(str::to_owned);
    if list.iter().filter_map(not).any(|entry| entry == here) {
        return false;
    }
    list.iter().all(|entry| entry.starts_with('!')) || list.iter().any(|entry| entry == here || entry == "any")
}

/// npm passes over one of a kind that it does not know.
fn is_sum(integrity: &str) -> bool {
    ["sha512-", "sha384-", "sha256-", "sha1-"]
        .iter()
        .any(|kind| integrity.starts_with(kind))
}

/// A name that npm takes for nothing but a name. It becomes an argument.
fn is_package_name(name: &str) -> bool {
    let part = |part: &str| {
        part.starts_with(|char: char| char.is_ascii_alphanumeric())
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    match name.strip_prefix('@') {
        Some(name) => name
            .split_once('/')
            .is_some_and(|(scope, name)| part(scope) && part(name)),
        None => part(name),
    }
}
