//! Which updates wait on a server, and what still runs files that an update replaced.
//!
//! The agent answers from the server's own signed package lists. Each fact comes with the time it
//! was read, so that silence never looks like "up to date".

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::known::Known;

pub mod changes;

use changes::ServerChanges;

/// The first sokmo-agent that answers `updates status`.
pub const UPDATES_AGENT: (u64, u64, u64) = (0, 13, 0);

/// The first sokmo-agent whose `updates restart` also reloads PHP sites that started while apt installed.
pub const RELOADS_STARTED_AGENT: (u64, u64, u64) = (0, 16, 0);

/// How old the last good look at a source may be. Afterwards nobody knows what waits.
pub const LOOK_VALID: Duration = Duration::from_secs(48 * 60 * 60);

/// A time this far ahead of the server's own clock is still a normal difference.
const CLOCK_SLACK: u64 = 5 * 60;

/// The agent's answer to `updates status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatesStatus {
    /// The server's clock, in seconds since 1970. All other times are by the same clock.
    pub now: u64,
    /// Every package source, and the ones that should be there but are not.
    pub sources: Known<UpdateSource>,
    /// What waits. `None` when apt could not say.
    pub waiting: Option<Known<WaitingUpdate>>,
    /// What still runs files that an update replaced.
    pub old_files: Known<OldFiles>,
    /// What changed by itself. `None` from an agent before 0.15.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<ServerChanges>,
}

/// A place where packages come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSource {
    /// Whose packages it has.
    pub kind: SourceKind,
    /// Its host, such as `packages.sury.org`.
    pub name: String,
    /// The last time it was read without any error.
    pub read_at: Option<u64>,
    /// Why the last try failed.
    pub problem: Option<SourceProblem>,
}

/// Whose packages a source has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Ubuntu itself.
    Ubuntu,
    /// packages.sury.org.
    Php,
    /// apt.postgresql.org.
    Postgresql,
    /// repo.mysql.com.
    Mysql,
    /// deb.mariadb.org.
    Mariadb,
    /// apt.sokmo.io.
    Sokmo,
    /// Any other source, also one with a word from a newer agent.
    #[serde(other)]
    Other,
}

/// Why a source could not be read. A fixed list: apt's own text can hold a password from a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceProblem {
    /// Another program used apt for too long.
    Busy,
    /// Its signature is missing, wrong or made with an expired key.
    Signature,
    /// Its lists are past their own end date.
    Expired,
    /// No answer, or an error instead of the lists.
    Unreachable,
    /// The server should have this source, but does not.
    Missing,
    /// Anything else, also a word from a newer agent.
    #[serde(other)]
    Unreadable,
}

/// Packages that wait together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingUpdate {
    /// Where they come from.
    pub kind: WaitingKind,
    /// The version of PHP or of a database program, such as `8.4` or `18`.
    #[serde(default)]
    pub program: Option<String>,
    /// The new release, such as `8.4.29`. Only for PHP and database programs.
    #[serde(default)]
    pub release: Option<String>,
    /// How many packages.
    pub packages: u32,
}

/// Where a waiting package comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    /// The PHP source.
    Php,
    /// The PostgreSQL source. Every minor release counts as a security update.
    Postgresql,
    /// The MySQL source, which has only the version that the server has.
    Mysql,
    /// The MariaDB source, in the same way.
    Mariadb,
    /// Ubuntu's security archive.
    UbuntuSecurity,
    /// A kernel from Ubuntu's security archive. It works after a restart.
    Kernel,
    /// Everything else. The server does not install it by itself.
    Other,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

/// Something that started before an update and still uses the files from then.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OldFiles {
    /// What it is.
    pub kind: OldFilesKind,
    /// The site's ID. Only for sites.
    #[serde(default)]
    pub site: Option<u64>,
    /// The systemd unit. Only for services.
    #[serde(default)]
    pub unit: Option<String>,
    /// The replaced files are PHP's own, so the site runs the older PHP.
    #[serde(default)]
    pub php: bool,
}

/// What uses replaced files, which decides how it can get the new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OldFilesKind {
    /// A PHP site. The agent reloads it by itself. Requests of up to 10 seconds finish.
    PhpSite,
    /// A Rust or Go site. Its restart leaves a gap, so a person decides.
    Site,
    /// PostgreSQL. Its restart cuts every connection, so a person decides.
    Postgresql,
    /// MySQL or MariaDB, for the same reason. The name of the unit says which one.
    Mysql,
    /// A service that can restart at any time.
    Service,
    /// Something that only a restart of the server renews.
    Server,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

/// What to tell a person about a server's updates. The first that fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatesState {
    /// Something could not be read, or not for too long.
    Unknown,
    /// A fix waits, or something that can restart by itself still uses old files.
    Behind,
    /// Neither. Always shown with the time of the look.
    UpToDate,
}

impl UpdatesStatus {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }

    /// The entries this version of Sokmo cannot read.
    pub fn skipped(&self) -> usize {
        self.sources.skipped() + self.waiting.as_ref().map_or(0, Known::skipped) + self.old_files.skipped()
    }

    /// How long ago a time of this answer was, `passed` seconds after the answer came. `None` for a
    /// time in the server's future: its clock was changed, so the age is not known.
    pub fn age(&self, at: u64, passed: u64) -> Option<u64> {
        (at <= self.now + CLOCK_SLACK).then(|| self.now.saturating_sub(at) + passed)
    }

    /// Whether `source` was read without an error, and not too long ago.
    pub fn current(&self, source: &UpdateSource, passed: u64) -> bool {
        source
            .read_at
            .and_then(|at| self.age(at, passed))
            .is_some_and(|age| age <= LOOK_VALID.as_secs())
    }

    /// How long ago the oldest of the good looks was. `None` when a source has none.
    pub fn looked(&self, passed: u64) -> Option<u64> {
        let ages: Option<Vec<u64>> = self
            .sources
            .iter()
            .map(|source| self.age(source.read_at?, passed))
            .collect();
        ages?.into_iter().max()
    }

    /// The state, `passed` seconds after the answer came.
    pub fn state(&self, passed: u64) -> UpdatesState {
        let ubuntu = self.sources.iter().any(|source| source.kind == SourceKind::Ubuntu);
        let Some(waiting) = &self.waiting else {
            return UpdatesState::Unknown;
        };
        if !ubuntu || self.skipped() > 0 || self.sources.iter().any(|source| !self.current(source, passed)) {
            UpdatesState::Unknown
        } else if waiting.iter().any(|update| update.kind != WaitingKind::Other)
            || self.old_files.iter().any(|old| old.kind != OldFilesKind::Server)
        {
            UpdatesState::Behind
        } else {
            UpdatesState::UpToDate
        }
    }
}

/// Asks which updates wait. It changes nothing.
pub fn status() -> RemoteCommand {
    RemoteCommand {
        key: "updates.status".into(),
        script: format!("{HELPER} updates status"),
        display: "Read which updates wait".into(),
        stdin: None,
        timeout: Duration::from_secs(60),
    }
}

/// What [`restart`] says while apt or dpkg works. Nothing changes then.
pub const INSTALLING: &str = "The server is installing packages. Try again in a few minutes.";

/// What [`restart`] says when another one or a refresh is at work.
pub const RESTARTING: &str = "Another restart is still going on. Try again in a minute.";

/// Reloads the PHP sites and restarts the services that use old files, then answers like
/// [`status`]. Rust and Go sites and the database programs stay as they are.
pub fn restart() -> RemoteCommand {
    RemoteCommand {
        key: "updates.restart".into(),
        script: format!("{HELPER} updates restart"),
        display: "Restart what still runs from before the updates".into(),
        stdin: None,
        timeout: Duration::from_secs(300),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3600;
    const NOW: u64 = 1_800_000_000;

    fn source(kind: SourceKind, hours: Option<u64>) -> UpdateSource {
        UpdateSource {
            kind,
            name: "example.com".into(),
            read_at: hours.map(|hours| NOW - hours * HOUR),
            problem: None,
        }
    }

    fn waits(kind: WaitingKind) -> WaitingUpdate {
        WaitingUpdate {
            kind,
            program: None,
            release: None,
            packages: 1,
        }
    }

    fn fine() -> UpdatesStatus {
        UpdatesStatus {
            now: NOW,
            sources: vec![source(SourceKind::Ubuntu, Some(1)), source(SourceKind::Php, Some(2))].into(),
            waiting: Some(Known::default()),
            old_files: Known::default(),
            changes: None,
        }
    }

    #[test]
    fn only_a_fresh_look_at_every_source_is_up_to_date() {
        assert_eq!(fine().state(0), UpdatesState::UpToDate);
        assert_eq!(fine().looked(60), Some(2 * HOUR + 60));
        // The panel hears nothing more, and the answer it has gets old.
        assert_eq!(fine().state(46 * HOUR), UpdatesState::UpToDate);
        assert_eq!(fine().state(46 * HOUR + 1), UpdatesState::Unknown);

        for bad in [
            vec![],
            vec![source(SourceKind::Php, Some(1))],
            vec![source(SourceKind::Ubuntu, Some(1)), source(SourceKind::Php, None)],
            vec![source(SourceKind::Ubuntu, Some(49)), source(SourceKind::Php, Some(1))],
        ] {
            let status = UpdatesStatus {
                sources: bad.into(),
                ..fine()
            };
            assert_eq!(status.state(0), UpdatesState::Unknown, "{status:?}");
        }
        let status = UpdatesStatus {
            waiting: None,
            ..fine()
        };
        assert_eq!(status.state(0), UpdatesState::Unknown);
    }

    #[test]
    fn a_time_in_the_future_is_not_a_fresh_look() {
        let mut ahead = source(SourceKind::Ubuntu, Some(0));
        ahead.read_at = Some(NOW + HOUR);
        let status = UpdatesStatus {
            sources: vec![ahead].into(),
            ..fine()
        };
        assert_eq!(status.state(0), UpdatesState::Unknown);
        assert_eq!(status.looked(0), None);
    }

    #[test]
    fn a_fix_or_old_files_mean_behind() {
        for kind in [
            WaitingKind::Php,
            WaitingKind::Postgresql,
            WaitingKind::UbuntuSecurity,
            WaitingKind::Kernel,
            WaitingKind::Unknown,
        ] {
            let status = UpdatesStatus {
                waiting: Some(vec![waits(kind)].into()),
                ..fine()
            };
            assert_eq!(status.state(0), UpdatesState::Behind, "{kind:?}");
        }
        let status = UpdatesStatus {
            waiting: Some(vec![waits(WaitingKind::Other)].into()),
            ..fine()
        };
        assert_eq!(status.state(0), UpdatesState::UpToDate);
        for (kind, state) in [
            (OldFilesKind::Site, UpdatesState::Behind),
            (OldFilesKind::Unknown, UpdatesState::Behind),
            // Nearly every update of a system library leaves one, until the server restarts.
            (OldFilesKind::Server, UpdatesState::UpToDate),
        ] {
            let status = UpdatesStatus {
                old_files: vec![OldFiles {
                    kind,
                    site: None,
                    unit: None,
                    php: false,
                }]
                .into(),
                ..fine()
            };
            assert_eq!(status.state(0), state, "{kind:?}");
        }
    }

    #[test]
    fn an_answer_from_the_future_is_readable() {
        let answer = format!(
            r#"{{"now":{NOW},"weather":"fine",
            "sources":[
                {{"kind":"ubuntu","name":"archive.ubuntu.com","read_at":{NOW},"problem":null}},
                {{"kind":"snap","name":"snaps.example.com","read_at":null,"problem":"too_sunny","since":4}},
                {{"kind":"php","address":["a","new","shape"]}}
            ],
            "waiting":[
                {{"kind":"php","program":"8.7","release":"8.7.1","packages":3,"colour":"red"}},
                {{"kind":"firmware","packages":1}},
                {{"kind":"php","packages":"three"}}
            ],
            "old_files":[
                {{"kind":"php_site","site":7,"php":true}},
                {{"kind":"container","unit":"shop"}},
                "just a word"
            ]}}"#
        );
        let status = UpdatesStatus::parse(&answer).unwrap();
        assert_eq!(status.skipped(), 3);
        assert_eq!(status.sources[1].kind, SourceKind::Other);
        assert_eq!(status.sources[1].problem, Some(SourceProblem::Unreadable));
        let waiting = status.waiting.as_ref().unwrap();
        assert_eq!(waiting[0].program.as_deref(), Some("8.7"));
        assert_eq!(waiting[1].kind, WaitingKind::Unknown);
        assert_eq!(status.old_files[1].kind, OldFilesKind::Unknown);
        assert_eq!(status.state(0), UpdatesState::Unknown);
        assert_eq!(UpdatesStatus::parse("Error: Unknown operation"), None);
    }

    #[test]
    fn a_status_survives_the_trip() {
        let text = serde_json::to_string(&fine()).unwrap();
        assert_eq!(UpdatesStatus::parse(&format!("{text}\n")), Some(fine()));
    }
}
