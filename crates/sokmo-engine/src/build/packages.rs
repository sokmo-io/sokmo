//! Whether a build used the installed packages of an earlier one.

use serde::{Deserialize, Serialize};

/// The first agent that keeps installed packages, says where those of a build came from, and builds without them when it
/// is asked to.
pub const PACKAGES_AGENT: (u64, u64, u64) = (0, 19, 0);

/// The most one site keeps of each kind of installed packages (PHP, JavaScript), packed, in MiB.
pub const KEPT_INSTALLED: u32 = 250;

/// Where the packages of a build come from: [`Self::Kept`], or why it installs them anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Packages {
    /// They are those of an earlier good build, as they were before any code of the app or of a package ran.
    Kept,
    /// No good build before this one left any, or the server needed the room.
    NothingKept,
    /// The lock file, or another file that decides about the packages, is not the same any more.
    Changed,
    /// Another version of PHP, Node.js, Composer or npm, other extensions, or another sign-in.
    Versions,
    /// Without a lock file each install can bring other versions.
    NoLockFile,
    /// The site has an install command of its own.
    OwnCommand,
    /// pnpm, Yarn and Bun, which are fast with the downloads that they keep, or an npm that nobody compared.
    PackageManager,
    /// The app brings packages in its own code, such as a workspace, or changes them with it.
    OwnFiles,
    /// The app runs commands of its own while its packages are installed.
    Scripts,
    /// The files say something about the packages that the agent does not know well enough.
    Unclear,
    /// The request asked for a build that uses nothing kept.
    Asked,
    /// The disk has no room to spare.
    DiskSpace,
    /// Those that were kept were damaged or did not work.
    Unusable,
    /// A newer agent has a reason that this program does not know.
    #[serde(other)]
    Other,
}

impl Packages {
    /// One sentence for the log and the page. A person reads it who never heard of kept packages. It says what was
    /// decided: the install comes after it, and can fail.
    pub fn message(self) -> &'static str {
        match self {
            Self::Kept => "Used the packages kept from an earlier build, because none changed. That saves time.",
            Self::NothingKept => "This build had to install all packages, because none are kept from an earlier build.",
            Self::Changed => "This build had to install all packages, because the files that list them changed.",
            Self::Versions => {
                "This build had to install all packages, because PHP, Node.js, another tool or the sign-in for packages changed."
            }
            Self::NoLockFile => {
                "This build had to install all packages, because the app has no lock file with their exact versions."
            }
            Self::OwnCommand => "This build had to install all packages, because the site has its own install command.",
            Self::PackageManager => {
                "This build had to install all packages, from the downloads that the package manager keeps."
            }
            Self::OwnFiles => {
                "This build had to install all packages, because some of them are part of the code of the app."
            }
            Self::Scripts => {
                "This build had to install all packages, because the app runs its own commands while they are installed."
            }
            Self::Unclear => {
                "This build had to install all packages, because a setting or the lock file leaves open whether the kept ones still fit."
            }
            Self::Asked => {
                "This build had to install all packages, because somebody asked for a build without kept packages."
            }
            Self::DiskSpace => {
                "This build had to install all packages, because the disk has too little room to keep them."
            }
            Self::Unusable => "This build had to install all packages, because the kept packages did not work.",
            Self::Other => "This build had to install all packages.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent says it before the packages are there, and then the install can still fail.
    #[test]
    fn no_sentence_says_that_an_install_went_well_or_which_build_kept_the_packages() {
        for packages in [
            Packages::Kept,
            Packages::NothingKept,
            Packages::Changed,
            Packages::Versions,
            Packages::NoLockFile,
            Packages::OwnCommand,
            Packages::PackageManager,
            Packages::OwnFiles,
            Packages::Scripts,
            Packages::Unclear,
            Packages::Asked,
            Packages::DiskSpace,
            Packages::Unusable,
            Packages::Other,
        ] {
            let text = packages.message();
            assert!(
                !text.contains("Installed") && !text.contains("last good build"),
                "{text}"
            );
            // A script of the agent says it in quotes.
            assert!(!text.contains('\'') && text.ends_with('.'), "{text}");
        }
    }

    #[test]
    fn each_word_is_read_back_and_one_of_a_newer_agent_is_no_error() {
        for (packages, word) in [
            (Packages::Kept, "kept"),
            (Packages::NothingKept, "nothing_kept"),
            (Packages::NoLockFile, "no_lock_file"),
            (Packages::DiskSpace, "disk_space"),
            (Packages::Other, "other"),
        ] {
            assert_eq!(serde_json::to_value(packages).unwrap(), word);
            assert_eq!(serde_json::from_value::<Packages>(word.into()).unwrap(), packages);
        }
        assert_eq!(
            serde_json::from_str::<Packages>(r#""a_later_reason""#).unwrap(),
            Packages::Other
        );
    }
}
