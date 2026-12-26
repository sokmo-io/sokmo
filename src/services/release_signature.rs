//! What a release of the panel says about itself under its signature: the marks for security fixes in
//! `SHA256SUMS`. It is checked as the installer checks it, with `gpgv` and the same key, so a changed text on
//! GitHub proves nothing. `scripts/security-releases.sh` writes the marks.

use std::ffi::OsStr;

use base64ct::{Base64, Encoding};
use laravel::container::singleton;
use laravel::process::Process;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

use crate::support::outside::one_line;
use crate::support::version::Version;

const MARK: &str = "# Security ";
const MOST_LETTERS: usize = 200;

/// The key that signs the panel's releases. The installer has the same one inside.
const RELEASE_KEY: &str = include_str!("../../ops/sokmo-release-key.asc");

/// [`RELEASE_KEY`] as `gpgv` takes it.
pub struct ReleaseKey(Vec<u8>);

#[singleton]
async fn release_key() -> laravel::Result<ReleaseKey> {
    ReleaseKey::from_armor(RELEASE_KEY)
}

impl ReleaseKey {
    /// A key as `gpg --armor --export` writes it. `gpgv` takes only the bytes inside.
    pub fn from_armor(armor: &str) -> laravel::Result<Self> {
        let body: String = armor
            .lines()
            .skip_while(|line| !line.trim().is_empty())
            .map(str::trim)
            .take_while(|line| !line.starts_with(['=', '-']))
            .collect();
        match Base64::decode_vec(&body) {
            Ok(key) if !key.is_empty() => Ok(Self(key)),
            _ => Err(laravel::Error::msg("the release key cannot be read")),
        }
    }

    /// The security fixes in the checksums of `version`. An error means that nothing in them can be believed.
    pub async fn fixes(&self, version: Version, sums: &[u8], signature: &[u8]) -> laravel::Result<Vec<SecurityFix>> {
        let folder = tempfile::tempdir()?;
        let file = |name: &str| folder.path().join(name);
        tokio::fs::write(file("release.gpg"), &self.0).await?;
        tokio::fs::write(file("SHA256SUMS"), sums).await?;
        tokio::fs::write(file("SHA256SUMS.sig"), signature).await?;
        let command: [&OsStr; 7] = [
            "gpgv".as_ref(),
            "--homedir".as_ref(),
            folder.path().as_ref(),
            "--keyring".as_ref(),
            &file("release.gpg").into_os_string(),
            &file("SHA256SUMS.sig").into_os_string(),
            &file("SHA256SUMS").into_os_string(),
        ];
        let checked = Process::new(command)
            .without_inheriting_env()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .timeout(15.seconds())
            .run()
            .await?;
        if !checked.successful() {
            return Err(laravel::Error::msg("the signature of the release does not fit"));
        }
        let sums = std::str::from_utf8(sums)?;
        // An older file with a good signature can be put under a newer release.
        if !sums.lines().any(|line| line == format!("# Sokmo {version}")) {
            return Err(laravel::Error::msg("the signed checksums are for a different release"));
        }
        Ok(sums.lines().filter_map(SecurityFix::from_line).collect())
    }
}

/// A security problem of the panel, and the release that closes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityFix {
    pub version: Version,
    /// The first version that has the problem.
    pub since: Version,
    /// One plain sentence.
    pub about: String,
}

impl SecurityFix {
    /// Reads `# Security v0.1.1 since v0.1.0: One sentence.`
    fn from_line(line: &str) -> Option<Self> {
        let mark = line.strip_prefix(MARK)?;
        let read = || {
            let (versions, about) = mark.split_once(": ")?;
            let (version, since) = versions.split_once(" since ")?;
            let fix = Self {
                version: version.parse().ok()?,
                since: since.parse().ok()?,
                about: one_line(about, MOST_LETTERS),
            };
            (fix.since < fix.version && !fix.about.is_empty()).then_some(fix)
        };
        let fix = read();
        if fix.is_none() {
            tracing::warn!(mark, "a security mark of the newest release cannot be read");
        }
        fix
    }

    /// Whether it is about the same problem, also when a later release corrects since when it exists.
    pub fn is_same(&self, other: &Self) -> bool {
        self.version == other.version && self.about == other.about
    }

    /// Whether `running` has the problem.
    pub fn concerns(&self, running: Version) -> bool {
        self.since <= running.final_release() && running < self.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fix_concerns_only_the_versions_that_have_the_problem() {
        let fix = SecurityFix::from_line("# Security v0.3.1 since v0.2.0: Anyone could read a log.").unwrap();
        assert_eq!(fix.about, "Anyone could read a log.");
        let concerns = |version: &str| fix.concerns(version.parse().unwrap());
        for version in ["v0.2.0", "v0.2.0-rc.1", "v0.3.0", "v0.3.1-rc.1"] {
            assert!(concerns(version), "{version}");
        }
        for version in ["v0.1.9", "v0.3.1", "v0.4.0"] {
            assert!(!concerns(version), "{version}");
        }
    }

    #[test]
    fn half_a_mark_is_none() {
        for line in [
            "# Sokmo v0.3.1",
            "# Security v0.3.1: No first version.",
            "# Security v0.3.1 since v0.2.0:",
            "# Security v0.3.1 since v0.2.0: ",
            "# Security v0.3.1 since v0.3.1: It never existed.",
            "# Security v0.3.1 since then: No version.",
            "Security v0.3.1 since v0.2.0: No comment.",
        ] {
            assert_eq!(SecurityFix::from_line(line), None, "{line}");
        }
    }

    #[test]
    fn the_key_in_the_panel_can_be_read() {
        let key = ReleaseKey::from_armor(RELEASE_KEY).unwrap();
        // The first byte of an OpenPGP packet has its highest bit set.
        assert!(key.0[0] & 0x80 != 0);
        assert_ne!(key.0, ReleaseKey::from_armor(sokmo_engine::agent::APT_KEY).unwrap().0);
        assert!(ReleaseKey::from_armor("no key").is_err());
    }
}
