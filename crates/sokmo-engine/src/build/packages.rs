//! Whether a build used the installed packages of an earlier one.

use serde::{Deserialize, Serialize};

/// The most one site keeps of each kind of installed packages (PHP, JavaScript), packed, in MiB.
pub const KEPT_INSTALLED: u32 = 250;

/// Where the packages of a build came from: [`Self::Kept`], or why they were installed anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Packages {
    /// They are those of the last good build, as they were before any code of the app or of a package ran.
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
    /// One sentence for the log and the page.
    pub fn message(self) -> &'static str {
        match self {
            Self::Kept => "Used the installed packages of the last good build.",
            Self::NothingKept => "Installed anew, because no packages of an earlier build are here.",
            Self::Changed => "Installed anew, because the packages of the app changed.",
            Self::Versions => "Installed anew, because a version on the server or the sign-in changed.",
            Self::NoLockFile => "Installed anew, because the app has no lock file.",
            Self::OwnCommand => "Installed anew, because the site has its own install command.",
            Self::PackageManager => "Installed anew, from the downloads that the package manager keeps.",
            Self::OwnFiles => "Installed anew, because code of the app has a part in its packages.",
            Self::Scripts => "Installed anew, because the app runs its own commands during the install.",
            Self::Unclear => "Installed anew, because a setting or the lock file is of a kind that is not reused.",
            Self::Asked => "Installed anew, because this build was asked to use nothing kept.",
            Self::DiskSpace => "Installed anew, because the disk has too little room to keep packages.",
            Self::Unusable => "Installed anew, because the kept packages did not work.",
            Self::Other => "Installed anew.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
