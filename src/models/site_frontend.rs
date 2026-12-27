use serde::{Deserialize, Serialize};
use sokmo_engine::build::PackageManager;

use crate::services::recognise::Library;

/// What the code of one commit says about its frontend. Without it, nobody could read that yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoundFrontend {
    /// `package.json` has a script `build`. Without one, a build needs no Node.js.
    pub builds: bool,
    pub library: Option<Library>,
    pub node: Option<AskedNode>,
    pub manager: Option<NamedManager>,
    /// The lock files at the top, of every package manager.
    pub locks: Vec<String>,
}

/// The Node.js that a file asks for, in its own words, such as `>=22`. The words are empty when they are too long or
/// have signs that no version has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedNode {
    pub text: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedManager {
    pub name: PackageManager,
    /// Exact, from `packageManager` in `package.json`.
    #[serde(default)]
    pub version: Option<String>,
    /// The file that belongs to it or names it.
    pub file: String,
}

impl FoundFrontend {
    /// The file with the exact versions of the packages, when the app has the one of this package manager.
    pub fn lock_of(&self, manager: PackageManager) -> Option<&'static str> {
        let names = manager.lock_files().iter();
        names.copied().find(|name| self.locks.iter().any(|lock| lock == name))
    }
}

/// What somebody chose for the frontend. Nothing means that Sokmo follows the code.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrontendChoice {
    /// A major version, such as `24`.
    pub node: Option<String>,
    pub manager: Option<PackageManager>,
    /// In the place of the command that installs the packages.
    pub install: Option<String>,
    /// In the place of the build script.
    pub build: Option<String>,
}

impl FrontendChoice {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
