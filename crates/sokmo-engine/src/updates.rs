//! Which updates wait on a server, and what still runs files that an update replaced.
//!
//! The agent answers from the server's own signed package lists. Each fact comes with the time it
//! was read, so that silence never looks like "up to date".

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::known::{self, Known};

pub mod changes;

use changes::ServerChanges;

/// The first sokmo-agent that answers `updates status`.
pub const UPDATES_AGENT: (u64, u64, u64) = (0, 13, 0);

/// The first sokmo-agent whose `updates restart` also reloads PHP sites that started while apt installed.
pub const RELOADS_STARTED_AGENT: (u64, u64, u64) = (0, 16, 0);

/// The first agent that says when a restart is planned.
pub const REBOOT_PLAN_AGENT: (u64, u64, u64) = (0, 21, 0);

/// How old the last good look at a source may be. Afterwards nobody knows what waits.
pub const LOOK_VALID: Duration = Duration::from_secs(48 * 60 * 60);

/// From how long before the end of a key a page warns.
pub const KEY_WARNS: Duration = Duration::from_secs(60 * 24 * 60 * 60);

/// A time this far ahead of the server's own clock is still a normal difference.
const CLOCK_SLACK: u64 = 5 * 60;

/// What the server knows about a scheduled restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RebootPlan {
    /// No reboot is scheduled.
    None,
    /// A reboot is scheduled at this Unix second, whoever requested it.
    At(u64),
}

/// The agent's answer to `updates status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatesStatus {
    /// The server's clock, in seconds since 1970. All other times are by the same clock.
    pub now: u64,
    /// Absent on older agents or when the schedule could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known::one")]
    pub reboot_plan: Option<RebootPlan>,
    /// Every package source, and the ones that should be there but are not.
    pub sources: Known<UpdateSource>,
    /// What waits. `None` when apt could not say.
    pub waiting: Option<Known<WaitingUpdate>>,
    /// The agent itself is on hold, even if no update waits for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_held: bool,
    /// What still runs files that an update replaced.
    pub old_files: Known<OldFiles>,
    /// PHP sites left for a later reload after a successful restart. Absent on older agents and on status.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known::one")]
    pub php_sites_starting: Option<usize>,
    /// Site files the agent could not read, with the reason and what to check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub record_errors: Vec<String>,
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
    /// When the key that signs it ends, in seconds since 1970. `None` when it has no end, when the agent
    /// cannot say, and from an agent before 0.17.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_ends: Option<u64>,
    /// Whether an update of the agent brings the next key. Otherwise a person renews it where it came from.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_renews_key: bool,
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
    /// nginx.org.
    Nginx,
    /// Caddy's folder on dl.cloudsmith.io.
    Caddy,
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
    /// It calls itself something else than at the last look. apt reads it again after a person agrees.
    Renamed,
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
    /// The server does not install it by itself, so a person does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
    /// The package on hold. Absent on older agents and when the holds could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
    /// A hold stops this group, without naming a package to release.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocked_by_hold: bool,
    /// Database packages the nightly rules leave alone. Empty when checked and clear, absent on older agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_database: Option<Vec<String>>,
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
    /// The Nginx source. Its stable branch gets fixes only.
    Nginx,
    /// The Caddy source. Its releases mix fixes with other changes, and do not say which.
    Caddy,
    /// Ubuntu's security archive.
    UbuntuSecurity,
    /// A kernel from Ubuntu's security archive. It works after a restart.
    Kernel,
    /// sokmo-agent. The server installs it by itself.
    Sokmo,
    /// Everything else. The server does not install it by itself.
    Other,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

/// Who installs a waiting update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Installer {
    /// The server, at night.
    Server,
    /// Somebody who runs the command for it.
    Person,
}

impl WaitingUpdate {
    /// The one place that decides it, for every page and list. Nobody knows it of a kind from a newer agent.
    pub fn installer(&self) -> Option<Installer> {
        match self.kind {
            _ if self.by_hand || self.held.is_some() || self.blocked_by_hold => Some(Installer::Person),
            WaitingKind::UbuntuSecurity | WaitingKind::Postgresql => self.kept_database.as_ref().map(|names| {
                if names.is_empty() {
                    Installer::Server
                } else {
                    Installer::Person
                }
            }),
            WaitingKind::Other => Some(Installer::Person),
            WaitingKind::Unknown => None,
            _ => Some(Installer::Server),
        }
    }
}

impl WaitingKind {
    /// Whether a server without it is behind.
    pub fn is_fix(self) -> bool {
        !matches!(self, Self::Sokmo | Self::Other)
    }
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

    /// What the panel says after a successful restart.
    pub fn restart_message(&self) -> &'static str {
        match self.php_sites_starting {
            Some(1) => "One PHP site was still starting. Sokmo will try to reload it at the next check.",
            Some(2..) => "Some PHP sites were still starting. Sokmo will try to reload them at the next check.",
            _ if self.old_files.iter().any(|old| old.kind != OldFilesKind::Server) => {
                "Restarted what Sokmo can restart. The page names what is left."
            }
            Some(0) if self.old_files.is_empty() && self.old_files.skipped() == 0 => {
                "Everything uses the new files now."
            }
            // An older agent does not say whether a PHP site was still starting.
            _ => "Restarted what was ready.",
        }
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

    /// Whether `source` was read without an error at the last try, and not too long ago. While apt itself is
    /// at work, the look before counts.
    pub fn current(&self, source: &UpdateSource, passed: u64) -> bool {
        matches!(source.problem, None | Some(SourceProblem::Busy))
            && source
                .read_at
                .and_then(|at| self.age(at, passed))
                .is_some_and(|age| age <= LOOK_VALID.as_secs())
    }

    /// The end of the key of `source`, when it is near or over.
    pub fn key_ends(&self, source: &UpdateSource, passed: u64) -> Option<u64> {
        source
            .key_ends
            .filter(|end| *end <= self.now + passed + KEY_WARNS.as_secs())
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
        } else if waiting.iter().any(|update| update.kind.is_fix())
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
            key_ends: None,
            agent_renews_key: false,
        }
    }

    fn waits(kind: WaitingKind) -> WaitingUpdate {
        WaitingUpdate {
            kind,
            program: None,
            release: None,
            packages: 1,
            by_hand: false,
            held: None,
            blocked_by_hold: false,
            kept_database: None,
        }
    }

    fn fine() -> UpdatesStatus {
        UpdatesStatus {
            now: NOW,
            reboot_plan: None,
            sources: vec![source(SourceKind::Ubuntu, Some(1)), source(SourceKind::Php, Some(2))].into(),
            waiting: Some(Known::default()),
            agent_held: false,
            record_errors: Vec::new(),
            php_sites_starting: None,
            old_files: Known::default(),
            changes: None,
        }
    }

    #[test]
    fn restart_says_when_a_php_site_will_reload_later() {
        let mut report = serde_json::to_value(fine()).unwrap();
        let message = |report: &serde_json::Value| UpdatesStatus::parse(&report.to_string()).unwrap().restart_message();
        report["php_sites_starting"] = 1.into();
        assert_eq!(
            message(&report),
            "One PHP site was still starting. Sokmo will try to reload it at the next check."
        );
        report["php_sites_starting"] = 2.into();
        assert_eq!(
            message(&report),
            "Some PHP sites were still starting. Sokmo will try to reload them at the next check."
        );
        report["php_sites_starting"] = 0.into();
        assert_eq!(message(&report), "Everything uses the new files now.");
        report["old_files"] = serde_json::json!([{"kind": "server", "unit": "dbus.service"}]);
        assert_eq!(message(&report), "Restarted what was ready.");
        report["old_files"] = serde_json::json!(["a word from the future"]);
        assert_eq!(message(&report), "Restarted what was ready.");
        assert_eq!(fine().restart_message(), "Restarted what was ready.");
    }

    #[test]
    fn reboot_plan_round_trips_and_is_optional_on_older_agents() -> serde_json::Result<()> {
        let mut report = serde_json::to_value(fine())?;
        assert!(report.get("reboot_plan").is_none());
        assert_eq!(UpdatesStatus::parse(&report.to_string()), Some(fine()));
        for plan in [serde_json::json!("none"), serde_json::json!({"at": NOW + HOUR})] {
            report["reboot_plan"] = plan.clone();
            let read = UpdatesStatus::parse(&report.to_string());
            assert_eq!(serde_json::to_value(read)?["reboot_plan"], plan);
        }
        Ok(())
    }

    #[test]
    fn an_unknown_reboot_plan_does_not_hide_other_updates() -> serde_json::Result<()> {
        let mut report = serde_json::to_value(fine())?;
        report["reboot_plan"] = serde_json::json!({"at": "unknown"});
        assert_eq!(UpdatesStatus::parse(&report.to_string()), Some(fine()));
        Ok(())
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
    fn only_a_reported_hold_changes_who_installs_nginx() {
        let old = serde_json::json!({"kind":"nginx", "packages":1});
        let read = |fields| serde_json::from_value::<WaitingUpdate>(fields).unwrap();
        let nginx = read(old.clone());
        assert_eq!(nginx.installer(), Some(Installer::Server));
        assert!(serde_json::to_value(nginx).unwrap().get("held").is_none());

        let mut held = old;
        held["held"] = serde_json::json!("nginx");
        assert_eq!(read(held).installer(), Some(Installer::Person));
    }

    #[test]
    fn an_older_agent_cannot_promise_a_database_update() {
        for kind in ["ubuntu_security", "postgresql"] {
            let read = |fields: serde_json::Value| serde_json::from_value::<WaitingUpdate>(fields).unwrap().installer();
            let mut update = serde_json::json!({"kind": kind, "packages": 1});
            assert_eq!(read(update.clone()), None);
            update["kept_database"] = serde_json::json!([]);
            assert_eq!(read(update.clone()), Some(Installer::Server));
            update["kept_database"] = serde_json::json!(["postgresql-16"]);
            assert_eq!(read(update), Some(Installer::Person));
        }
    }

    #[test]
    fn a_person_installs_what_the_server_leaves() {
        for (kind, by_hand, installer) in [
            (WaitingKind::Php, false, Some(Installer::Server)),
            (WaitingKind::Php, true, Some(Installer::Person)),
            (WaitingKind::Caddy, true, Some(Installer::Person)),
            (WaitingKind::Sokmo, false, Some(Installer::Server)),
            (WaitingKind::Unknown, false, None),
            // It does not say it.
            (WaitingKind::Other, false, Some(Installer::Person)),
        ] {
            let update = WaitingUpdate { by_hand, ..waits(kind) };
            assert_eq!(update.installer(), installer, "{kind:?} {by_hand}");
        }
    }

    #[test]
    fn a_source_that_fails_now_is_unknown_at_once() {
        for (problem, state) in [
            (SourceProblem::Unreachable, UpdatesState::Unknown),
            (SourceProblem::Signature, UpdatesState::Unknown),
            (SourceProblem::Renamed, UpdatesState::Unknown),
            (SourceProblem::Unreadable, UpdatesState::Unknown),
            // Nothing is wrong with the source, and apt works on the updates right now.
            (SourceProblem::Busy, UpdatesState::UpToDate),
        ] {
            let mut php = source(SourceKind::Php, Some(3));
            php.problem = Some(problem);
            let status = UpdatesStatus {
                sources: vec![source(SourceKind::Ubuntu, Some(1)), php].into(),
                ..fine()
            };
            assert_eq!(status.state(0), state, "{problem:?}");
        }
    }

    #[test]
    fn the_end_of_a_key_is_told_60_days_before() {
        const DAY: u64 = 24 * HOUR;
        let status = fine();
        for (days, passed, told) in [(61, 0, false), (60, 0, true), (61, DAY, true), (1, 0, true)] {
            let mut php = source(SourceKind::Php, Some(1));
            php.key_ends = Some(NOW + days * DAY);
            assert_eq!(status.key_ends(&php, passed).is_some(), told, "{days} {passed}");
        }
        let mut php = source(SourceKind::Php, Some(1));
        assert_eq!(status.key_ends(&php, 0), None);
        php.key_ends = Some(NOW - DAY);
        assert_eq!(status.key_ends(&php, 0), Some(NOW - DAY));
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
            WaitingKind::Nginx,
            WaitingKind::Caddy,
            WaitingKind::Unknown,
        ] {
            let status = UpdatesStatus {
                waiting: Some(vec![waits(kind)].into()),
                ..fine()
            };
            assert_eq!(status.state(0), UpdatesState::Behind, "{kind:?}");
        }
        let status = UpdatesStatus {
            waiting: Some(vec![waits(WaitingKind::Other), waits(WaitingKind::Sokmo)].into()),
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
