//! Which files of an app decide about its packages, and whether they alone do. Only then can a later build with
//! the same files use the same packages. Whatever is not known well enough here is installed as always.
//!
//! This reads files of strangers as root: never through a link, never a large one, and only into types that say
//! what is looked for.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use sha2::{Digest, Sha256};
use sokmo_engine::build::{Frontend, PackageManager, Packages};

use super::super::{Php, hex, plain_file};
use lock::PackageLock;

pub mod lock;
mod npmrc;

/// The largest file that is read. The agent has 256 MB for all it does in a build. Of all shapes that were tried, a
/// lock file with nothing but empty packages takes the most: 49 times its size, so 98 MB for one of 2 MB.
/// With all six files at this size, the whole process stayed under 200 MB.
const LARGEST: u64 = 2 * 1024 * 1024;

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
    /// Where the packages are that have to be there, or nothing is kept.
    pub expected: Vec<String>,
}

/// The versions that install the packages of PHP.
pub struct Composer<'a> {
    pub php: &'a Php,
    pub version: &'a str,
    pub sign_in: Option<&'a str>,
}

/// Before any code of the app ran. `Err` says why nothing is kept or used.
pub fn php(app: &Path, composer: &Composer<'_>) -> Result<Wanted, Packages> {
    if is_there(&app.join("vendor"))? {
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
    // npm 12 changes packages with it. Its name in `.npmrc` can be another one, and that is no known setting.
    for name in [".npm-extension.mjs", ".npm-extension.cjs"] {
        if is_there(&app.join(name))? {
            return Err(Packages::OwnFiles);
        }
    }
    let settings = file(&files, ".npmrc").unwrap_or_default();
    if !npmrc::is_known(settings) {
        return Err(Packages::Unclear);
    }
    // Which one npm reads when both are there depends on its version.
    let lock = match (file(&files, "package-lock.json"), file(&files, "npm-shrinkwrap.json")) {
        (Some(lock), None) | (None, Some(lock)) => parse::<PackageLock>(lock)?,
        (None, None) => return Err(Packages::NoLockFile),
        (Some(_), Some(_)) => return Err(Packages::Unclear),
    };
    let mut scripts = lock.scripts()?;
    if npmrc::ignores_scripts(settings) {
        scripts.clear();
    } else if about.scripts.keys().any(|event| OWN_EVENTS.contains(&event.as_str()))
        || is_there(&app.join("binding.gyp"))?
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
        expected: lock.expected()?,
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

fn is_web_address(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn parse<T: DeserializeOwned>(text: &[u8]) -> Result<T, Packages> {
    serde_json::from_slice(text).map_err(|_| Packages::Unclear)
}

fn file<'a>(files: &'a [(&'static str, Vec<u8>)], name: &str) -> Option<&'a [u8]> {
    let (_, text) = files.iter().find(|(file, _)| *file == name)?;
    Some(text)
}

/// A disk that does not answer is no reason to take it for absent.
fn is_there(path: &Path) -> Result<bool, Packages> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Packages::Unclear),
    }
}

/// Those of these files that the app has.
fn read_all(app: &Path, names: &[&'static str]) -> Result<Vec<(&'static str, Vec<u8>)>, Packages> {
    let mut files = Vec::new();
    for name in names {
        let path = app.join(name);
        if !is_there(&path)? {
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
