//! The frontend of a PHP app (React, Vue, Svelte): which Node.js and which package manager build it.
//!
//! The panel chooses both, because it reads the repository and a person can change what it found. It sends a
//! major version of Node.js, and the agent takes the newest one of it, or it sends an exact version.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::is_command;
use crate::job::JobProblem;

/// The first sokmo-agent that builds a frontend. An older one refuses a build that has one.
pub const NODE_AGENT: (u64, u64, u64) = (0, 19, 0);

/// Memory for a build with a frontend when nobody chose another number, in MiB. The three official starter
/// kits build with it, and two of them do not with [`super::MEMORY`].
pub const FRONTEND_MEMORY: u32 = 1024;

/// The most one site keeps of the JavaScript packages it downloaded, in MiB.
pub const KEPT_FRONTEND: u32 = 1000;

/// The most values that a build of a frontend gets.
pub const MAX_VALUES: usize = 100;

/// The most bytes that all these values have together, with their names.
pub const MAX_VALUES_SIZE: usize = 32 * 1024;

/// What a name must begin with. Vite writes such a value into files that every visitor can read, and ignores
/// all others, so a secret of the app never gets there by mistake.
pub const VALUE_PREFIX: &str = "VITE_";

/// What installs the JavaScript packages and runs the build script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    /// It comes with Node.js.
    Npm,
    /// pnpm.
    Pnpm,
    /// Yarn, also the versions from 2 on, which are another program.
    Yarn,
    /// Bun. Node.js is there too, because Vite runs with it.
    Bun,
}

impl PackageManager {
    /// Its command.
    pub fn name(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }

    /// The files that hold the exact versions of the packages, the one first that counts when both are there.
    pub fn lock_files(self) -> &'static [&'static str] {
        match self {
            Self::Npm => &["npm-shrinkwrap.json", "package-lock.json"],
            Self::Pnpm => &["pnpm-lock.yaml"],
            Self::Yarn => &["yarn.lock"],
            Self::Bun => &["bun.lock", "bun.lockb"],
        }
    }

    /// The command that installs the packages when nobody chose another one. With a lock file (`locked`) it
    /// installs exactly what stands in it, or fails.
    pub fn install(self, version: Option<&str>, locked: bool) -> &'static str {
        match (self, locked) {
            (Self::Npm, true) => "npm ci",
            (Self::Npm, false) => "npm install",
            (Self::Pnpm, true) => "pnpm install --frozen-lockfile",
            (Self::Pnpm, false) => "pnpm install --no-frozen-lockfile",
            (Self::Yarn, true) if modern(version) => "yarn install --immutable",
            (Self::Yarn, false) if modern(version) => "yarn install --no-immutable",
            (Self::Yarn, true) => "yarn install --frozen-lockfile",
            (Self::Yarn, false) => "yarn install",
            (Self::Bun, true) => "bun install --frozen-lockfile",
            (Self::Bun, false) => "bun install",
        }
    }

    /// The command that builds the frontend when nobody chose another one.
    pub fn build(self) -> &'static str {
        match self {
            Self::Npm => "npm run build",
            Self::Pnpm => "pnpm run build",
            Self::Yarn => "yarn run build",
            Self::Bun => "bun run build",
        }
    }

    /// The package on the registry of npm that has this program. Without a version it is the newest one of a
    /// major version that was tried. `None`: Node.js brings it.
    pub fn package(self, version: Option<&str>) -> Option<String> {
        let name = match self {
            Self::Yarn if modern(version) => "@yarnpkg/cli-dist",
            other => other.name(),
        };
        let version = match (self, version) {
            (_, Some(version)) => version,
            (Self::Npm, None) => return None,
            (Self::Pnpm, None) => "12",
            (Self::Yarn | Self::Bun, None) => "1",
        };
        Some(format!("{name}@{version}"))
    }
}

/// What to tell a person when this lock file does not fit `package.json`.
pub(super) fn lock_message(file: Option<&str>) -> &'static str {
    match file {
        Some("package-lock.json") => {
            "package-lock.json does not fit package.json. Run npm install on your computer and push package-lock.json."
        }
        // npm 12 and newer do not read it any more. The other name works with every version.
        Some("npm-shrinkwrap.json") => {
            "npm-shrinkwrap.json does not fit package.json. Rename it to package-lock.json, run npm install on your \
             computer and push the change."
        }
        Some("pnpm-lock.yaml") => {
            "pnpm-lock.yaml does not fit package.json. Run pnpm install on your computer and push pnpm-lock.yaml."
        }
        Some("yarn.lock") => {
            "yarn.lock does not fit package.json. Run yarn install on your computer and push yarn.lock."
        }
        Some("bun.lock") => "bun.lock does not fit package.json. Run bun install on your computer and push bun.lock.",
        Some("bun.lockb") => {
            "bun.lockb does not fit package.json. Run bun install on your computer and push bun.lockb."
        }
        _ => JobProblem::FrontendLockMismatch.message_for_build(),
    }
}

/// From version 2 on, Yarn is another program with other options.
fn modern(yarn: Option<&str>) -> bool {
    yarn.is_some_and(|version| !version.starts_with("0.") && !version.starts_with("1."))
}

/// How to build the frontend of an app. It has no `Debug`: a command can hold a password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frontend {
    /// A major version of Node.js such as `26`, or an exact one such as `24.11.1`.
    pub node: String,
    /// The oldest release that will do, beside a major version: the code asks for `^24.11`, and the server can still
    /// have 24.3. Absent, every release of it will.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_from: Option<String>,
    /// What installs the packages.
    pub manager: PackageManager,
    /// The exact version of it from `packageManager` in `package.json`, without the part after a `+`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_version: Option<String>,
    /// The command that installs the packages. Absent, it is [`PackageManager::install`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    /// The command that builds. Absent, it is [`PackageManager::build`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Values for the build script alone. See [`VALUE_PREFIX`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
}

impl Frontend {
    pub(super) fn valid(&self) -> bool {
        is_node_choice(&self.node)
            && self
                .node_from
                .as_deref()
                .is_none_or(|from| is_release_of(&self.node, from))
            && self.manager_version.as_deref().is_none_or(is_manager_version)
            && self.install.as_deref().is_none_or(is_command)
            && self.build.as_deref().is_none_or(is_command)
            && are_values(&self.values)
    }
}

/// Whether `text` is an exact version of Node.js, such as `24.11.1`. It is part of an address and a path.
pub fn is_node_version(text: &str) -> bool {
    let parts: Vec<_> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| is_number(part))
}

/// Whether `text` can be [`Frontend::node`].
pub fn is_node_choice(text: &str) -> bool {
    is_number(text) || is_node_version(text)
}

/// Whether `version` is an exact version of this major version.
fn is_release_of(major: &str, version: &str) -> bool {
    is_node_version(version) && version.split('.').next() == Some(major)
}

fn is_number(text: &str) -> bool {
    (1..=3).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()) && (text == "0" || !text.starts_with('0'))
}

/// Whether `text` is an exact version of a package manager, such as `11.6.0` or `12.0.0-rc.1`. A range or a word
/// such as `latest` is none.
pub fn is_manager_version(text: &str) -> bool {
    let (numbers, rest) = text.split_once('-').map_or((text, None), |(a, b)| (a, Some(b)));
    let parts: Vec<_> = numbers.split('.').collect();
    let number = |part: &&str| (1..=5).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    let word = |rest: &str| {
        (1..=40).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    };
    parts.len() == 3 && parts.iter().all(number) && rest.is_none_or(word)
}

/// Whether these values may go to the build of a frontend.
pub fn are_values(values: &BTreeMap<String, String>) -> bool {
    values.len() <= MAX_VALUES
        && values
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum::<usize>()
            <= MAX_VALUES_SIZE
        && values
            .iter()
            .all(|(name, value)| is_value_name(name) && !value.contains('\0'))
}

/// Whether a value with this name may go into the frontend.
pub fn is_value_name(name: &str) -> bool {
    name.len() <= 100
        && name
            .strip_prefix(VALUE_PREFIX)
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

#[cfg(test)]
mod tests;
