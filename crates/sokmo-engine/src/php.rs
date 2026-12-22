//! The PHP versions a server can have, and the agent's report about them.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::known::Known;

/// A PHP version Sokmo installs. It becomes part of package, unit and file names, so nothing else
/// parses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PhpVersion {
    /// PHP 8.3
    #[serde(rename = "8.3")]
    V8_3,
    /// PHP 8.4
    #[serde(rename = "8.4")]
    V8_4,
    /// PHP 8.5
    #[serde(rename = "8.5")]
    V8_5,
    /// PHP 8.6
    #[serde(rename = "8.6")]
    V8_6,
}

impl PhpVersion {
    /// Every version, oldest first.
    pub const ALL: [Self; 4] = [Self::V8_3, Self::V8_4, Self::V8_5, Self::V8_6];

    /// Such as `8.5`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V8_3 => "8.3",
            Self::V8_4 => "8.4",
            Self::V8_5 => "8.5",
            Self::V8_6 => "8.6",
        }
    }

    /// The one version to choose for a new site: the newest that Laravel and all of
    /// [`PhpVersion::packages`] support, from 3 months after its release.
    pub const SUGGESTED: Self = Self::V8_5;

    /// Its dates, from <https://www.php.net/releases/states.php>.
    pub fn support(self) -> PhpSupport {
        let (released, active_until, security_until) = match self {
            Self::V8_3 => ((2023, 11, 23), (2025, 12, 31), (2027, 12, 31)),
            Self::V8_4 => ((2024, 11, 21), (2026, 12, 31), (2028, 12, 31)),
            Self::V8_5 => ((2025, 11, 20), (2027, 12, 31), (2029, 12, 31)),
            Self::V8_6 => ((2026, 11, 19), (2028, 12, 31), (2030, 12, 31)),
        };
        PhpSupport {
            released,
            active_until,
            security_until,
        }
    }

    /// What to tell a person about it on `today`, by the UTC calendar.
    pub fn state(self, today: Day) -> PhpState {
        let support = self.support();
        if today > support.security_until {
            PhpState::Ended
        } else if today > support.active_until {
            PhpState::SecurityOnly
        } else if self == Self::SUGGESTED {
            PhpState::Suggested
        } else if self > Self::SUGGESTED {
            PhpState::New
        } else {
            PhpState::Supported
        }
    }

    /// What a Laravel app needs: PHP-FPM, the command line and the usual extensions.
    pub fn packages(self) -> Vec<String> {
        let mut names = vec![
            "fpm", "cli", "bcmath", "curl", "gd", "intl", "mbstring", "mysql", "pgsql", "redis", "sqlite3", "xml",
            "zip",
        ];
        // From 8.5 on, OPcache is a part of PHP itself and has no package.
        if self < Self::V8_5 {
            names.push("opcache");
        }
        names.iter().map(|name| format!("php{self}-{name}")).collect()
    }
}

/// Year, month and day.
pub type Day = (u16, u8, u8);

/// How long php.net repairs a PHP version. Each "until" day is the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhpSupport {
    /// The day of its first stable release.
    pub released: Day,
    /// Until then it gets repairs of all kinds.
    pub active_until: Day,
    /// Until then it gets security fixes.
    pub security_until: Day,
}

/// Where a PHP version is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhpState {
    /// Newer than the suggested one. Some extensions may not support it yet.
    New,
    /// The one to choose for a new site.
    Suggested,
    /// Gets all repairs.
    Supported,
    /// Gets security fixes only.
    SecurityOnly,
    /// Gets nothing any more. Not for new sites.
    Ended,
}

impl fmt::Display for PhpVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The text is not one of [`PhpVersion::ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("choose PHP 8.3, 8.4, 8.5 or 8.6")]
pub struct UnknownPhpVersion;

impl FromStr for PhpVersion {
    type Err = UnknownPhpVersion;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|version| version.as_str() == text)
            .ok_or(UnknownPhpVersion)
    }
}

/// The agent's answer to `php status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpStatus {
    /// Every version with at least one installed package, oldest first.
    /// A version this Sokmo does not know is left out and counted.
    pub versions: Known<InstalledPhp>,
}

/// A PHP version on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPhp {
    /// Such as `8.5`.
    pub version: PhpVersion,
    /// Such as `8.5.14`.
    pub release: Option<String>,
    /// Every package of [`PhpVersion::packages`] is installed. If not, installing again repairs it.
    pub ready: bool,
    /// The IDs of the registered sites whose units run it.
    pub sites: Vec<u64>,
    /// A unit or a running process uses it, so it cannot be removed.
    pub in_use: bool,
}

impl PhpStatus {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }
}

/// Asks which PHP versions a server has. It changes nothing.
pub fn status() -> RemoteCommand {
    RemoteCommand {
        key: "php.status".into(),
        script: format!("{HELPER} php status"),
        display: "Read the PHP versions".into(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_versions_parse() {
        for version in PhpVersion::ALL {
            assert_eq!(version.as_str().parse(), Ok(version));
            assert_eq!(serde_json::to_string(&version).unwrap(), format!("\"{version}\""));
        }
        for bad in [
            "", "8", "8.2", "8.7", "8.30", "08.4", "8.4 ", "8.4\n", "8.4-fpm", "../8.4", "php8.4",
        ] {
            assert_eq!(bad.parse::<PhpVersion>(), Err(UnknownPhpVersion), "{bad:?}");
            let json = serde_json::to_string(bad).unwrap();
            assert!(serde_json::from_str::<PhpVersion>(&json).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn every_package_belongs_to_its_version() {
        for version in PhpVersion::ALL {
            let packages = version.packages();
            let prefix = format!("php{version}-");
            assert!(packages.iter().all(|name| name.starts_with(&prefix)));
            assert_eq!(
                packages.contains(&format!("{prefix}opcache")),
                version < PhpVersion::V8_5
            );
        }
    }

    #[test]
    fn a_version_from_the_future_is_skipped_and_counted() {
        let status = PhpStatus::parse(
            r#"{"versions":[
                {"version":"8.5","release":"8.5.31","ready":true,"sites":[7],"in_use":true,"mood":"good"},
                {"version":"8.7","release":"8.7.0","ready":true,"sites":[8],"in_use":true}
            ],"era":"later"}"#,
        )
        .unwrap();
        assert_eq!(status.versions.len(), 1);
        assert_eq!(status.versions[0].version, PhpVersion::V8_5);
        assert_eq!(status.versions.skipped(), 1);
    }

    #[test]
    fn a_version_has_one_state_on_every_day() {
        let states = |today| PhpVersion::ALL.map(|version| version.state(today));
        use PhpState::{Ended, New, SecurityOnly, Suggested, Supported};
        assert_eq!(states((2026, 12, 22)), [SecurityOnly, Supported, Suggested, New]);
        assert_eq!(states((2026, 12, 31))[1], Supported);
        assert_eq!(states((2027, 1, 1))[1], SecurityOnly);
        assert_eq!(states((2027, 12, 31))[0], SecurityOnly);
        assert_eq!(states((2028, 1, 1)), [Ended, SecurityOnly, SecurityOnly, New]);
        for version in PhpVersion::ALL {
            let support = version.support();
            assert!(support.released < support.active_until && support.active_until < support.security_until);
        }
        assert!(PhpVersion::ALL.is_sorted_by_key(|version| version.support().released));
    }

    #[test]
    fn a_status_survives_the_trip() {
        let status = PhpStatus {
            versions: vec![InstalledPhp {
                version: PhpVersion::V8_5,
                release: Some("8.5.14".into()),
                ready: true,
                sites: vec![7],
                in_use: true,
            }]
            .into(),
        };
        let text = serde_json::to_string(&status).unwrap();
        assert_eq!(PhpStatus::parse(&format!("{text}\n")), Some(status));
        assert_eq!(PhpStatus::parse("Error: Unknown operation"), None);
    }
}
