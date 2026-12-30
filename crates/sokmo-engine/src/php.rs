//! The PHP versions a server can have, and the agent's report about them.

pub mod cache;
pub mod extensions;
pub mod jobs;
pub mod more;
pub mod room;
pub mod settings;
pub mod usage;

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::known::{self, Known};
use extensions::PhpExtensions;
use settings::PhpSettings;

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

    /// Until when it gets fixes.
    pub fn dates(self) -> PhpDates {
        let support = self.support();
        PhpDates {
            all_until: iso(support.active_until),
            until: iso(support.security_until),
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

/// The last days of [`PhpSupport`] for a page, such as `2030-12-31`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhpDates {
    /// The last day with fixes of all kinds.
    pub all_until: String,
    /// The last day with security fixes.
    pub until: String,
}

/// Such as `2030-12-31`.
pub fn iso((year, month, day): Day) -> String {
    format!("{year}-{month:02}-{day:02}")
}

/// Each major version of Laravel that Sokmo knows, with the last day of its security fixes. The newest is last.
/// From <https://laravel.com/docs/13.x/releases#support-policy>.
const LARAVEL: [(u32, Day); 4] = [
    (10, (2025, 2, 4)),
    (11, (2026, 3, 12)),
    (12, (2027, 2, 24)),
    (13, (2028, 3, 17)),
];

/// How long a major version of Laravel gets security fixes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LaravelSupport {
    /// The last day with security fixes, such as `2027-02-24`.
    pub until: String,
    /// Whether that day is near or over.
    pub state: LaravelState,
    /// The version to update to. `None` when Sokmo knows no newer one that still gets security fixes.
    pub newer: Option<u32>,
}

/// Where a version of Laravel is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaravelState {
    /// Gets security fixes for more than two months.
    Supported,
    /// Gets its last security fixes within two months.
    Ending,
    /// Gets no security fixes any more.
    Ended,
}

/// `None` for a version that Sokmo does not know.
pub fn laravel_support(major: u32, today: Day) -> Option<LaravelSupport> {
    let (_, until) = LARAVEL.into_iter().find(|(known, _)| *known == major)?;
    let state = if today > until {
        LaravelState::Ended
    } else if today >= two_months_before(until) {
        LaravelState::Ending
    } else {
        LaravelState::Supported
    };
    Some(LaravelSupport {
        until: iso(until),
        state,
        newer: LARAVEL
            .last()
            .filter(|(newest, until)| *newest > major && today <= *until)
            .map(|(newest, _)| *newest),
    })
}

/// Only to compare with: 30 February is fine here.
fn two_months_before((year, month, day): Day) -> Day {
    if month > 2 {
        (year, month - 2, day)
    } else {
        (year - 1, month + 10, day)
    }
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
    /// What `php` runs in a terminal outside the folders of the sites. In the folder of a PHP site it is
    /// the site's own version. Nothing without PHP, and from agents before 0.14.0.
    #[serde(default, deserialize_with = "known::one")]
    pub terminal: Option<PhpVersion>,
    /// The version most sites run, to suggest for `terminal`. The newest if several have as many.
    #[serde(default, deserialize_with = "known::one")]
    pub suggested: Option<PhpVersion>,
    /// The program that answers to `php` when it is not Sokmo's, such as `/usr/local/bin/php`. Someone
    /// put it there, so it stays, and `terminal` has no effect.
    #[serde(default)]
    pub other_php: Option<String>,
    /// The sites whose values somebody chose. Nothing from agents before 0.15.0.
    #[serde(default)]
    pub settings: Known<ChosenPhp>,
    /// What each version of the package source has, also a version that is not installed. Empty without
    /// the source, and from agents that cannot add extensions.
    #[serde(default)]
    pub extensions: Known<VersionExtensions>,
    /// The sites that have extensions of their own.
    #[serde(default)]
    pub site_extensions: Known<SiteExtensions>,
    /// Site files the agent could not read, with the reason and what to check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub record_errors: Vec<String>,
}

/// The extensions of a PHP version on a server, by [`extensions::Extension::id`]. The ones that every
/// site needs are not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionExtensions {
    /// Such as `8.5`.
    pub version: PhpVersion,
    /// The packages that the server has.
    pub installed: Vec<String>,
    /// The packages that the server has or can install.
    pub available: Vec<String>,
    /// Those that somebody turned on for the whole server. Every site has them, and Sokmo leaves them.
    pub everywhere: Vec<String>,
}

/// The extensions of a registered site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteExtensions {
    /// The site's ID.
    pub site: u64,
    /// What somebody added.
    pub on: PhpExtensions,
    /// When the temporary ones among them end, in seconds since 1970.
    #[serde(default)]
    pub until: Option<u64>,
    /// Those of `on` that PHP does not load.
    #[serde(default)]
    pub failing: Vec<String>,
}

/// The chosen PHP values of a registered site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenPhp {
    /// The site's ID.
    pub site: u64,
    /// What was chosen.
    pub settings: PhpSettings,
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
    /// Settings that are not the same for `sites` as in a terminal. `None` when they could not be read.
    #[serde(default)]
    pub differences: Option<Vec<PhpDifference>>,
}

/// A PHP setting with one value for the web and another in a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpDifference {
    /// One of [`COMPARED`].
    pub setting: String,
    /// As PHP prints it, such as `128M`.
    pub web: String,
    /// `-1` is no limit for the memory, and `0` none for the time.
    pub terminal: String,
}

/// The settings that make the same code behave in another way in a terminal. The limits for uploads
/// are not here: they mean nothing there.
pub const COMPARED: [&str; 3] = ["memory_limit", "max_execution_time", "date.timezone"];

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

/// Makes `version` the one that `php` runs outside the folders of the sites. It has to be installed.
pub fn choose_terminal(version: PhpVersion) -> RemoteCommand {
    RemoteCommand {
        key: "php.terminal".into(),
        script: format!("{HELPER} php terminal {version}"),
        display: format!("Use PHP {version} in the terminal"),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laravel_gets_security_fixes_through_its_last_day() {
        use LaravelState::{Ended, Ending, Supported};
        for (major, day, state) in [
            (12, (2026, 12, 23), Supported),
            (12, (2026, 12, 24), Ending),
            (12, (2027, 2, 24), Ending),
            (12, (2027, 2, 25), Ended),
            (13, (2028, 1, 16), Supported),
            (13, (2028, 1, 17), Ending),
            (13, (2028, 3, 18), Ended),
            (11, (2026, 12, 23), Ended),
        ] {
            assert_eq!(laravel_support(major, day).unwrap().state, state, "{major} on {day:?}");
        }
        let twelve = laravel_support(12, (2027, 1, 1)).unwrap();
        assert_eq!((twelve.until.as_str(), twelve.newer), ("2027-02-24", Some(13)));
        assert_eq!(laravel_support(13, (2027, 1, 1)).unwrap().newer, None);
        // Laravel 13 is over then too, so an old panel does not send anybody there.
        assert_eq!(laravel_support(12, (2028, 3, 18)).unwrap().newer, None);
        for unknown in [0, 9, 14] {
            assert!(laravel_support(unknown, (2030, 1, 1)).is_none());
        }
    }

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
            ],"era":"later","terminal":"8.7","suggested":"8.5"}"#,
        )
        .unwrap();
        assert_eq!(status.versions.len(), 1);
        assert_eq!(status.versions[0].version, PhpVersion::V8_5);
        assert_eq!(status.versions.skipped(), 1);
        assert_eq!((status.terminal, status.suggested), (None, Some(PhpVersion::V8_5)));
        // An agent before 0.14.0 says nothing about the terminal.
        let older = PhpStatus::parse(r#"{"versions":[]}"#).unwrap();
        assert_eq!((older.terminal, older.suggested, older.other_php), (None, None, None));
        assert!(older.extensions.is_empty() && older.site_extensions.is_empty());
        // A newer agent can offer an extension that this Sokmo does not know.
        let newer =
            PhpStatus::parse(r#"{"versions":[],"site_extensions":[{"site":7,"on":["acme"]},{"site":8,"on":["gmp"]}]}"#)
                .unwrap();
        assert_eq!((newer.site_extensions.len(), newer.site_extensions.skipped()), (1, 1));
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
        let dates = PhpVersion::V8_5.dates();
        assert_eq!((&*dates.all_until, &*dates.until), ("2027-12-31", "2029-12-31"));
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
                differences: Some(vec![PhpDifference {
                    setting: "memory_limit".into(),
                    web: "128M".into(),
                    terminal: "-1".into(),
                }]),
            }]
            .into(),
            terminal: Some(PhpVersion::V8_5),
            suggested: Some(PhpVersion::V8_5),
            other_php: Some("/usr/local/bin/php".into()),
            settings: vec![ChosenPhp {
                site: 7,
                settings: PhpSettings {
                    memory: Some(256),
                    ..PhpSettings::default()
                },
            }]
            .into(),
            extensions: vec![VersionExtensions {
                version: PhpVersion::V8_5,
                installed: vec!["imagick".into()],
                available: vec!["gmp".into(), "imagick".into()],
                everywhere: vec![],
            }]
            .into(),
            record_errors: Vec::new(),
            site_extensions: vec![SiteExtensions {
                site: 7,
                on: PhpExtensions::of(["imagick"]).unwrap(),
                until: None,
                failing: vec![],
            }]
            .into(),
        };
        let text = serde_json::to_string(&status).unwrap();
        assert_eq!(PhpStatus::parse(&format!("{text}\n")), Some(status));
        assert_eq!(PhpStatus::parse("Error: Unknown operation"), None);
    }
}
