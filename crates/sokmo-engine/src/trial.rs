//! A PHP release answers beside the live one first, on its own server and without a visitor.
//!
//! The agent starts a second PHP-FPM for it, asks its pages and ends it. The live PHP-FPM, `current` and
//! the web server know nothing of it.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ValidationError;
use crate::shell::quote;

/// Can try a release beside the live one.
pub const TRY_RELEASE_AGENT: (u64, u64, u64) = (0, 16, 0);

/// Longer than the agent takes at most: the start of PHP, the pages, and the end.
pub(crate) const LONGEST: Duration = Duration::from_secs(150);

/// What `site try` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "trial", rename_all = "snake_case")]
pub enum Trial {
    /// The release was asked.
    Asked {
        /// When the trial began, in Unix seconds of the server.
        since: u64,
        /// Every page that was asked for, up to the first one that did not pass.
        pages: Vec<TriedPage>,
    },
    /// The server has too little free memory for a second PHP-FPM.
    NoMemory {
        /// What it has, in MiB.
        free: u64,
        /// What a trial needs, in MiB.
        needed: u64,
    },
    /// The kernel ended a process of the trial, because the memory ran out. The trial is the first to go
    /// then, so this says nothing about the release.
    OutOfMemory,
    /// The second PHP-FPM did not start. It loads nothing of the release at its start, so this says nothing
    /// about the release.
    NotStarted,
    /// A word from a newer agent, so nobody here knows what it says about the release.
    #[serde(other)]
    Unknown,
}

/// How one page answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriedPage {
    /// Such as `/up`.
    pub path: String,
    /// The last answer, which is not `200` when the page did not pass. Absent when there was none in time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// It answered `200` often enough in a row.
    pub passed: bool,
}

impl Trial {
    /// The first page that did not pass.
    pub fn failed(&self) -> Option<&TriedPage> {
        match self {
            Self::Asked { pages, .. } => pages.iter().find(|page| !page.passed),
            _ => None,
        }
    }

    /// Why there was no trial, for the log of the deploy.
    pub(crate) fn left_out(&self) -> Option<String> {
        let why = match self {
            Self::Asked { .. } => return None,
            Self::NoMemory { free, needed } => {
                format!("Not tried first: the server has {free} MB of free memory, and a trial needs {needed} MB")
            }
            Self::OutOfMemory => "The server ran out of memory during the trial and ended it".to_owned(),
            Self::NotStarted => "Not tried first: a second PHP did not start on the server".to_owned(),
            Self::Unknown => "The trial does not count: the agent on the server is newer than this Sokmo, which does \
                              not know its answer. Update Sokmo"
                .to_owned(),
        };
        Some(format!("{why}. Sokmo checks the release right after the switch."))
    }
}

impl TriedPage {
    pub(crate) fn said(&self) -> String {
        match self.status {
            Some(status) => format!("{} answered {status}", self.path),
            None => format!("{} did not answer in time", self.path),
        }
    }
}

/// The shell command that tries a release. It prints a [`Trial`].
pub(crate) fn command(id: u64, folder: &str, path: &str) -> Result<String, ValidationError> {
    crate::target::validate_health_path(path)?;
    crate::target::parse_release_folder(folder)?;
    Ok(format!(
        "{} site try {id} {} {}",
        crate::agent::HELPER,
        quote(folder),
        quote(path)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_the_agent_is_read_again() {
        let page = |status, passed| TriedPage {
            path: "/up".into(),
            status,
            passed,
        };
        for (trial, json) in [
            (
                Trial::Asked {
                    since: 7,
                    pages: vec![page(None, false)],
                },
                r#"{"trial":"asked","since":7,"pages":[{"path":"/up","passed":false}]}"#,
            ),
            (
                Trial::NoMemory { free: 60, needed: 90 },
                r#"{"trial":"no_memory","free":60,"needed":90}"#,
            ),
            (Trial::NotStarted, r#"{"trial":"not_started"}"#),
        ] {
            let said = crate::agent::answer(&trial).unwrap();
            assert_eq!(said.replace('\n', ""), json);
            assert_eq!(serde_json::from_str::<Trial>(&said).unwrap(), trial);
        }
        assert_eq!(page(Some(500), false).said(), "/up answered 500");

        assert_eq!(page(None, false).said(), "/up did not answer in time");
    }

    #[test]
    fn a_strange_path_or_folder_never_reaches_the_server() {
        assert_eq!(
            command(1, "1111111aaaaaaa-7", "/up").unwrap(),
            "sudo -n /usr/sbin/sokmo-agent site try 1 '1111111aaaaaaa-7' '/up'"
        );
        assert!(command(1, "current", "/up").is_err());
        assert!(command(1, "../1111111", "/up").is_err());
        assert!(command(1, "1111111aaaaaaa-7", "up; id").is_err());
    }
}
