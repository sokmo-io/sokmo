//! Panel versions, as in release tags: `v1.2.3`, or `v1.2.3-rc.1` before a release.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    numbers: (u64, u64, u64),
    /// Last, so that a release sorts after its own prereleases.
    released: bool,
}

impl Version {
    pub fn running() -> laravel::Result<Self> {
        env!("CARGO_PKG_VERSION").parse()
    }

    pub fn is_release(self) -> bool {
        self.released
    }

    /// The release that a prerelease leads to, or this one.
    pub fn final_release(self) -> Self {
        Self { released: true, ..self }
    }
}

impl TryFrom<String> for Version {
    type Error = laravel::Error;

    fn try_from(text: String) -> laravel::Result<Self> {
        text.parse()
    }
}

impl From<Version> for String {
    fn from(version: Version) -> Self {
        version.to_string()
    }
}

impl FromStr for Version {
    type Err = laravel::Error;

    fn from_str(text: &str) -> laravel::Result<Self> {
        let invalid = || laravel::Error::msg("invalid panel version");
        let plain = text.strip_prefix('v').unwrap_or(text);
        let (numbers, released) = match plain.split_once('-') {
            Some((numbers, label)) if !label.is_empty() => (numbers, false),
            Some(_) => return Err(invalid()),
            None => (plain, true),
        };
        let mut parts = numbers.split('.').map(|part| {
            let digits = !part.is_empty() && part.len() <= 9 && part.bytes().all(|byte| byte.is_ascii_digit());
            digits.then(|| part.parse::<u64>().ok()).flatten().ok_or_else(invalid)
        });
        let mut next = || parts.next().ok_or_else(invalid)?;
        let numbers = (next()?, next()?, next()?);
        if parts.next().is_some() {
            return Err(invalid());
        }
        Ok(Self { numbers, released })
    }
}

/// The tag without a prerelease label, which nothing here needs.
impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (major, minor, patch) = self.numbers;
        write!(formatter, "v{major}.{minor}.{patch}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_and_a_release_beats_its_prereleases() {
        let version = |text: &str| text.parse::<Version>().unwrap();
        assert!(version("v0.10.0") > version("v0.9.9"));
        assert!(version("v0.2.0") > version("v0.2.0-rc.1"));
        assert!(version("v0.2.1-rc.1") > version("v0.2.0"));
        assert_eq!(version("0.2.0").to_string(), "v0.2.0");
    }

    #[test]
    fn other_tags_are_not_versions() {
        for text in [
            "",
            "v",
            "v1",
            "v1.2",
            "v1.2.3.4",
            "v1..3",
            "v1.2.x",
            "v+1.2.3",
            "v1.2.3-",
            "agent-v1.2.3",
            "v1.2.3\n",
            "v1.2.9999999999",
        ] {
            assert!(text.parse::<Version>().is_err(), "{text}");
        }
    }
}
