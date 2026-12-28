//! Which files of an app decide about its packages, and whether they alone do. Only then can a later build with
//! the same files use the same packages. Whatever is not known well enough here is installed as always.
//!
//! This reads files of strangers as root: never through a link, never a large one, and only into types that say
//! what is looked for.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use sha2::{Digest, Sha256};
use sokmo_engine::build::{Frontend, PackageManager, Packages};

use super::super::{Php, hex, plain_file};

/// A lock file of a very large app has a few MB.
const LARGEST: u64 = 16 * 1024 * 1024;

/// Raised when what is kept changes its form, so nothing from before is used.
const FORM: u32 = 1;

/// What has to be the same for packages to be used again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// The sum of the files that decide.
    pub files: String,
    /// The programs that install, in words.
    pub tools: String,
}

/// An app whose JavaScript packages can be kept.
#[derive(Debug)]
pub struct NpmApp {
    pub wanted: Wanted,
    /// All that npm needs to install them.
    pub files: Vec<(&'static str, Vec<u8>)>,
    /// The packages whose own scripts have to run in each build.
    pub scripts: Vec<String>,
}

/// The versions that install the packages of PHP.
pub struct Composer<'a> {
    pub php: &'a Php,
    pub version: &'a str,
    pub sign_in: Option<&'a str>,
}

/// Before any code of the app ran. `Err` says why nothing is kept or used.
pub fn php(app: &Path, composer: &Composer<'_>) -> Result<Wanted, Packages> {
    if fs::symlink_metadata(app.join("vendor")).is_ok() {
        return Err(Packages::OwnFiles);
    }
    let files = read_all(app, &["composer.json", "composer.lock", "auth.json"])?;
    let about: ComposerJson = parse(file(&files, "composer.json").ok_or(Packages::Unclear)?)?;
    let lock: ComposerLock = parse(file(&files, "composer.lock").ok_or(Packages::NoLockFile)?)?;
    // They can count on an autoloader that the first step then leaves out.
    if about.scripts.keys().any(|event| EARLY_EVENTS.contains(&event.as_str())) {
        return Err(Packages::Scripts);
    }
    if about.config.vendor_dir.is_some() {
        return Err(Packages::Unclear);
    }
    for package in &lock.packages {
        let from = package.dist.as_ref().ok_or(Packages::Unclear)?;
        if from.kind == "path" || !is_web_address(&from.url) {
            return Err(Packages::OwnFiles);
        }
    }
    let Php { version, extensions } = composer.php;
    Ok(Wanted {
        files: sum(&files),
        tools: format!(
            "{FORM}, {}, PHP {version} {}, Composer {}, sign-in {}",
            std::env::consts::ARCH,
            extensions.as_deref().unwrap_or("-"),
            composer.version,
            composer
                .sign_in
                .map_or("-".into(), |sign_in| hex(Sha256::digest(sign_in))),
        ),
    })
}

/// When no code of the app runs. `node` is the exact version of Node.js.
pub fn npm(app: &Path, frontend: &Frontend, node: &str) -> Result<NpmApp, Packages> {
    if frontend.install.is_some() {
        return Err(Packages::OwnCommand);
    }
    if frontend.manager != PackageManager::Npm || !is_compared(frontend.manager_version.as_deref(), node) {
        return Err(Packages::PackageManager);
    }
    let files = read_all(
        app,
        &["package.json", "package-lock.json", "npm-shrinkwrap.json", ".npmrc"],
    )?;
    let about: PackageJson = parse(file(&files, "package.json").ok_or(Packages::Unclear)?)?;
    if about.workspaces.is_some() {
        return Err(Packages::OwnFiles);
    }
    // Which one npm reads when both are there depends on its version.
    let lock = match (file(&files, "package-lock.json"), file(&files, "npm-shrinkwrap.json")) {
        (Some(lock), None) | (None, Some(lock)) => parse::<PackageLock>(lock)?,
        (None, None) => return Err(Packages::NoLockFile),
        (Some(_), Some(_)) => return Err(Packages::Unclear),
    };
    let mut scripts = lock.scripts()?;
    if file(&files, ".npmrc").is_some_and(ignores_scripts) {
        scripts.clear();
    } else if about.scripts.keys().any(|event| OWN_EVENTS.contains(&event.as_str()))
        || fs::symlink_metadata(app.join("binding.gyp")).is_ok()
    {
        return Err(Packages::Scripts);
    }
    Ok(NpmApp {
        wanted: Wanted {
            files: sum(&files),
            tools: format!(
                "{FORM}, {}, Node.js {node}, npm {}, npm ci",
                std::env::consts::ARCH,
                frontend.manager_version.as_deref().unwrap_or("of Node.js"),
            ),
        },
        files,
        scripts,
    })
}

/// Whether this npm was seen to give the same files in two parts as in one: 8 to 12. Node.js 18 to 26 bring them.
fn is_compared(npm: Option<&str>, node: &str) -> bool {
    let major = |version: &str| version.split('.').next().and_then(|major| major.parse().ok());
    match npm {
        Some(npm) => major(npm).is_some_and(|major: u32| (8..=12).contains(&major)),
        None => major(node).is_some_and(|major: u32| (18..=26).contains(&major)),
    }
}

/// Events of Composer that come before it writes the autoloader.
const EARLY_EVENTS: [&str; 6] = [
    "init",
    "command",
    "pre-command-run",
    "pre-install-cmd",
    "pre-operations-exec",
    "pre-autoload-dump",
];

/// Scripts of the app itself that `npm ci` runs.
const OWN_EVENTS: [&str; 7] = [
    "preinstall",
    "install",
    "postinstall",
    "prepublish",
    "preprepare",
    "prepare",
    "postprepare",
];

#[derive(Deserialize)]
struct ComposerJson {
    #[serde(default)]
    scripts: BTreeMap<String, IgnoredAny>,
    #[serde(default)]
    config: ComposerConfig,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ComposerConfig {
    vendor_dir: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct ComposerLock {
    packages: Vec<ComposerPackage>,
}

#[derive(Deserialize)]
struct ComposerPackage {
    dist: Option<ComposerDist>,
}

#[derive(Deserialize)]
struct ComposerDist {
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

#[derive(Deserialize)]
struct PackageJson {
    #[serde(default)]
    scripts: BTreeMap<String, IgnoredAny>,
    workspaces: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackageLock {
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
    /// npm changed the package with a file of the app.
    patched: Option<IgnoredAny>,
    npm_extension_applied: Option<IgnoredAny>,
}

impl PackageLock {
    /// The packages here whose scripts run, when the lock file alone says what every package is.
    fn scripts(&self) -> Result<Vec<String>, Packages> {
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
}

impl Locked {
    fn is_for_here(&self) -> bool {
        let cpu = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => other,
        };
        allows(&self.os, "linux") && allows(&self.cpu, cpu)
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

fn is_web_address(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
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

/// Whether `.npmrc` turns off every script. A line that is written in another way does not count: then the
/// scripts run through npm, which reads the file itself.
fn ignores_scripts(settings: &[u8]) -> bool {
    let settings = String::from_utf8_lossy(settings);
    let mut values = settings.lines().filter_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == "ignore-scripts").then(|| value.trim() == "true")
    });
    values.next_back().unwrap_or_default()
}

fn parse<T: DeserializeOwned>(text: &[u8]) -> Result<T, Packages> {
    serde_json::from_slice(text).map_err(|_| Packages::Unclear)
}

fn file<'a>(files: &'a [(&'static str, Vec<u8>)], name: &str) -> Option<&'a [u8]> {
    let (_, text) = files.iter().find(|(file, _)| *file == name)?;
    Some(text)
}

/// Those of these files that the app has.
fn read_all(app: &Path, names: &[&'static str]) -> Result<Vec<(&'static str, Vec<u8>)>, Packages> {
    let mut files = Vec::new();
    for name in names {
        let path = app.join(name);
        if fs::symlink_metadata(&path).is_err() {
            continue;
        }
        let mut text = Vec::new();
        let read = plain_file(&path).and_then(|file| Ok(file.take(LARGEST + 1).read_to_end(&mut text)?));
        if !read.is_ok_and(|read| read as u64 <= LARGEST) {
            return Err(Packages::Unclear);
        }
        files.push((*name, text));
    }
    Ok(files)
}

/// The length stands before each text, so two files never read like one other.
fn sum(files: &[(&'static str, Vec<u8>)]) -> String {
    let mut sum = Sha256::new();
    for (name, text) in files {
        sum.update(format!("{name} {}\n", text.len()));
        sum.update(text);
    }
    hex(sum.finalize())
}

#[cfg(test)]
mod tests;
