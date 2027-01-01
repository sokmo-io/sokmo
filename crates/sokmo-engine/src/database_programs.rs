//! The database programs of a server: how to ask for them, and whether one more fits in its memory.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::database::{DatabaseKind, DatabaseProgram};
use crate::known::{self, Known};
use crate::look::UnitState;
use crate::php::room::{database_beside_cache, database_cache};

/// The first sokmo-agent that installs a database program beside the server's setup, and tells which
/// ones there are.
pub const DATABASE_PROGRAMS_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Asks which database programs a server has, and what they use. It changes nothing.
pub fn status() -> RemoteCommand {
    RemoteCommand {
        key: "database.status".into(),
        script: format!("{HELPER} database status"),
        display: "Read the database programs".into(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// The answer to [`status`]. Programs that this version does not know are left out.
pub fn parse_status(text: &str) -> Option<Known<DatabaseProgram>> {
    serde_json::from_str(text).ok()
}

/// An installation that ended halfway, in the same answer since 0.17.0. The server takes no other program
/// or version before it is complete. It has not the fields of a [`DatabaseProgram`], so an older panel
/// leaves it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnfinishedProgram {
    /// Which program.
    pub kind: DatabaseKind,
    /// The version that was asked for, such as `9.7`.
    pub version: String,
    /// Always true: it tells this entry from the others.
    pub unfinished: bool,
}

/// The unfinished installation in the answer to [`status`].
pub fn parse_unfinished(text: &str) -> Option<UnfinishedProgram> {
    let entries: Known<UnfinishedProgram> = serde_json::from_str(text).ok()?;
    entries.iter().find(|entry| entry.unfinished).cloned()
}

/// The first sokmo-agent that says whether a database program takes connections, and starts one.
pub const DATABASE_ANSWERS_AGENT: (u64, u64, u64) = (0, 15, 0);

/// Asks whether each database program takes connections. It needs no password and changes nothing.
pub fn answers() -> RemoteCommand {
    RemoteCommand {
        key: "database.answers".into(),
        script: format!("{HELPER} database answers"),
        display: "Ask the database programs".into(),
        stdin: None,
        timeout: Duration::from_secs(20),
    }
}

/// The answer to [`answers`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseAnswers {
    /// How long the server runs, in seconds.
    pub uptime: u64,
    /// Sokmo or apt works on the server at this moment, so a program can be away on purpose. Only said
    /// when one is silent or could not be checked.
    #[serde(default)]
    pub busy: bool,
    /// Each program that is installed completely.
    pub programs: Known<DatabaseAnswer>,
    /// Absent before 0.22.0. An older panel reads only the definite answers above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<Known<UncheckedDatabase>>,
}

/// One program for which the agent has no connection result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncheckedDatabase {
    /// Which program.
    pub kind: DatabaseKind,
    /// Why its check gave no result.
    pub reason: CheckFailure,
}

/// A reason safe to show, never the command or its output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckFailure {
    /// The agent could not identify the local instance.
    UnknownProgram,
    /// The installation is still in progress.
    Installing,
    /// An executable was missing.
    Missing,
    /// The check ended on a signal.
    Interrupted,
    /// PostgreSQL's check made no connection attempt.
    Invalid,
    /// The check could not run, or a newer agent gave another reason.
    #[serde(other)]
    Failed,
}

impl CheckFailure {
    /// One next step for the person looking after this server.
    pub fn advice(self, kind: DatabaseKind) -> &'static str {
        match self {
            Self::Interrupted => "Look in the server journal for the signal that stopped the check.",
            Self::Failed => match kind {
                DatabaseKind::Mysql => "Check that mysqladmin can run on the server.",
                DatabaseKind::Mariadb => "Check that mariadb-admin can run on the server.",
                DatabaseKind::Postgresql => "Check that the postgres user can run pg_isready on the server.",
            },
            _ => "Repair the database installation on the server.",
        }
    }

    /// The reason in one sentence.
    pub fn explanation(self) -> &'static str {
        match self {
            Self::UnknownProgram => "Sokmo could not find the database to ask.",
            Self::Installing => "The installation has not finished.",
            Self::Missing => "The program that checks connections is missing.",
            Self::Interrupted => "The check was interrupted.",
            Self::Invalid => "The check stopped before it tried to connect.",
            Self::Failed => "The connection check could not run.",
        }
    }
}

/// Whether one program takes connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseAnswer {
    /// Which program.
    pub kind: DatabaseKind,
    /// One that has all its connections in use still answers.
    pub answers: bool,
    /// What systemd says about one that is silent.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known::one")]
    pub state: Option<UnitState>,
    /// Since when, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
}

/// A running program must not be restarted on a failed check alone.
pub const RUNNING_UNCHECKED: &str =
    "It is running, but Sokmo could not check its connections. Check the database installation on the server.";
/// A start was sent but its result is unknown.
pub const START_UNCHECKED: &str =
    "Sokmo could not check whether it started. Check the database installation on the server.";

/// Starts a database program that takes no connections, and waits for it.
pub fn start(kind: DatabaseKind) -> RemoteCommand {
    RemoteCommand {
        key: "database.start".into(),
        script: format!("{HELPER} database start {}", kind.key()),
        display: format!("Start {}", kind.name()),
        stdin: None,
        // The agent waits 45 seconds, after any other command that changes the server.
        timeout: Duration::from_secs(90),
    }
}

/// The answer to [`start`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseStart {
    /// It takes connections.
    pub answers: bool,
    /// It did not end, but it is not ready either: it can still be repairing its data.
    #[serde(default)]
    pub starting: bool,
    /// What its log says about a start that did not work.
    #[serde(default)]
    pub log: Vec<String>,
}

/// What a program needs in memory. All sizes are in MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatabaseNeed {
    /// Just after its start, before a site uses it.
    pub now: u64,
    /// With a full cache and many connections.
    pub most: u64,
}

/// What Ubuntu and the sites always keep. A server without sites needs less.
pub fn kept(sites: bool) -> u64 {
    crate::php::room::database_reserve(sites, false)
}

/// What a program gets from the agent on a server with this much memory. `two` is whether it shares the
/// server with another one: then both get a smaller cache. Measured on servers of 1, 2 and 4 GB: MySQL
/// 9.7 holds 170 to 224 MB at rest, and 322 MB under work with the smallest cache. MariaDB 12.3 holds 110 MB
/// at rest and 224 MB after the same work.
pub fn need(kind: DatabaseKind, memory: u64, two: bool, sites: bool) -> DatabaseNeed {
    let shared = database_cache(memory, two);
    let beside = |cache| database_beside_cache(kind, cache, memory);
    let cache = if kind != DatabaseKind::Postgresql && !sites {
        // Without sites it takes half of what is left for its cache.
        let postgres = if two {
            shared + database_beside_cache(DatabaseKind::Postgresql, shared, memory)
        } else {
            0
        };
        let left = memory.saturating_sub(kept(sites) + beside(shared) + postgres);
        (left / 2 / 128 * 128).max(shared)
    } else {
        shared
    };
    let now = match kind {
        DatabaseKind::Postgresql => 60,
        DatabaseKind::Mysql => beside(cache),
        DatabaseKind::Mariadb => 110,
    };
    DatabaseNeed {
        now,
        most: cache + beside(cache),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::room::database_fits;
    use DatabaseKind::{Mariadb, Mysql, Postgresql};

    /// The panel can be older than the agent of a server.
    #[test]
    fn an_answer_with_words_from_the_future_still_says_the_rest() {
        let text = r#"{"uptime": 90, "busy": false, "since_boot": 1, "programs": [
            {"kind": "valkey", "answers": false},
            {"kind": "mysql", "answers": false, "state": "failed", "since": 1766556000, "why": "disk"},
            {"kind": "postgresql", "answers": true}
        ]}"#;
        let said: DatabaseAnswers = serde_json::from_str(text).unwrap();
        let programs: Vec<_> = said
            .programs
            .iter()
            .map(|one| (one.kind, one.answers, one.state))
            .collect();
        assert_eq!(
            programs,
            [(Mysql, false, Some(UnitState::Failed)), (Postgresql, true, None)]
        );
        let start: DatabaseStart = serde_json::from_str(r#"{"answers": false}"#).unwrap();
        assert!(!start.starting && start.log.is_empty());
    }

    #[test]
    fn a_second_program_needs_a_server_of_two_gigabytes() {
        // What /proc/meminfo reports on servers of 1, 2, 4 and 8 GB.
        assert!(!database_fits(957, Mysql, true, true, false));
        assert!(database_fits(957, Mysql, false, true, false));
        assert!(database_fits(1963, Mysql, true, true, false));
        // Together they fit wherever the agent lets both in.
        for memory in [1963, 3915, 7937] {
            for sites in [true, false] {
                for other in [Mysql, Mariadb] {
                    let both = need(Postgresql, memory, true, sites).most + need(other, memory, true, sites).most;
                    assert!(kept(sites) + both <= memory, "{other:?} {memory} {sites}");
                }
            }
        }
    }

    /// The numbers that sokmo-agent writes into the settings of both.
    #[test]
    fn two_programs_share_what_one_had() {
        assert_eq!(need(Postgresql, 3915, false, true).most, 768 + 128);
        assert_eq!(need(Postgresql, 3915, true, true).most, 512 + 128);
        assert_eq!(need(Mysql, 3915, true, true).most, 512 + 224);
        // From 8 GB on MySQL measures itself.
        assert_eq!(need(Mysql, 7937, true, true).most, 1280 + 448);
        // A server for databases alone has no sites to leave room for.
        assert_eq!(need(Mysql, 3915, true, false).most, 1280 + 224);
        // MariaDB has a second cache, which grows with the first. 16 MB of it are in the 128.
        assert_eq!(need(Mariadb, 1963, true, true).most, 128 + 128);
        assert_eq!(need(Mariadb, 3915, true, true).most, 512 + 128 + 48);
        assert_eq!(need(Mariadb, 3915, true, false).most, 1280 + 128 + 144);
    }

    #[test]
    fn panel_memory_survives_the_report_and_is_unknown_with_an_older_agent() {
        let mut entry = serde_json::json!({"kind": "postgresql", "version": "18.1", "running": true});
        for bytes in [Some(109_051_904), None] {
            if let Some(bytes) = bytes {
                entry["panel_memory_bytes"] = bytes.into();
            } else {
                entry.as_object_mut().unwrap().remove("panel_memory_bytes");
            }
            let answer = serde_json::json!([entry]);
            let report = parse_status(&answer.to_string()).unwrap();
            let saved = serde_json::to_value(report).unwrap();
            assert_eq!(saved[0]["kind"], "postgresql");
            assert_eq!(saved[0].get("panel_memory_bytes"), entry.get("panel_memory_bytes"));
        }
    }

    #[test]
    fn a_program_from_the_future_does_not_hide_the_others() {
        let text = r#"[{"kind":"mysql","version":"9.7.4","running":true,"memory_bytes":233832448,
            "memory_limit_bytes":null,"connections":3,"max_connections":60},{"kind":"other","version":"1"}]"#;
        let programs = parse_status(text).unwrap();
        assert_eq!((programs.len(), programs.skipped()), (1, 1));
        assert_eq!(programs[0].kind, Mysql);
        assert!(parse_status("Unknown operation").is_none());
        assert_eq!(parse_unfinished(text), None);

        // An agent from 0.17.0 on. Panels before that read the same list, without the last one.
        let text = r#"[{"kind":"postgresql","version":"18.1","running":true},
            {"kind":"mariadb","version":"11.8","unfinished":true}]"#;
        let programs = parse_status(text).unwrap();
        assert_eq!((programs.len(), programs[0].kind), (1, Postgresql));
        let unfinished = parse_unfinished(text).unwrap();
        assert_eq!((unfinished.kind, unfinished.version.as_str()), (Mariadb, "11.8"));
    }
}
