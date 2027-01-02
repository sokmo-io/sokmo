//! Copying the live release of a site to another server, by way of storage.
//!
//! Two jobs ([`crate::job`]): [`JobWork::SendRelease`](crate::job::JobWork::SendRelease) on the server that has it,
//! then [`JobWork::TakeRelease`](crate::job::JobWork::TakeRelease) on the other one. There it waits where a build
//! leaves its release, and the deploy unpacks it from there. In storage it is sealed as a backup is.

use serde::{Deserialize, Serialize};

use crate::agent::SITE_SLEEP_AGENT;
use crate::target::parse_release_folder;

/// The first sokmo-agent that knows both jobs. An older one answers "Invalid job request".
pub const RELEASE_COPY_AGENT: (u64, u64, u64) = SITE_SLEEP_AGENT;

const MIB: u64 = 1024 * 1024;

/// The most that a release may have, packed and unpacked.
pub const MOST_PACKED: u64 = 1024 * MIB;
/// See [`MOST_PACKED`].
pub const MOST_UNPACKED: u64 = 4096 * MIB;
/// Files, folders and links together.
pub const MOST_FILES: u32 = 500_000;

/// What the server that sent a release says about it. The panel gives it to the other one as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCopy {
    /// The folder below `releases` that was live when the job began.
    pub folder: String,
    /// The SHA-256 of the packed release, before it was sealed.
    pub sha256: String,
    /// The size of the packed release, before it was sealed.
    pub bytes: u64,
    /// How many files, folders and links it has.
    pub files: u32,
    /// The size of its files together.
    pub unpacked: u64,
}

impl ReleaseCopy {
    /// Whether a server can take it.
    pub fn valid(&self) -> bool {
        parse_release_folder(&self.folder).is_ok()
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && (1..=MOST_PACKED).contains(&self.bytes)
            && (1..=MOST_FILES).contains(&self.files)
            && self.unpacked <= MOST_UNPACKED
    }
}

#[cfg(test)]
mod tests;
