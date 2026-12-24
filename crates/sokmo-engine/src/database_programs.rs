//! The database programs of a server: how to ask for them, and whether one more fits in its memory.

use std::time::Duration;

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::database::{DatabaseKind, DatabaseProgram};
use crate::known::Known;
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
    if sites { 600 } else { 384 }
}

/// What a program gets from the agent on a server with this much memory. `two` is whether it shares the
/// server with another one: then both get a smaller cache. Measured on servers of 1, 2 and 4 GB: MySQL
/// 9.7 holds 170 to 224 MB at rest, and 322 MB under work with the smallest cache.
pub fn need(kind: DatabaseKind, memory: u64, two: bool, sites: bool) -> DatabaseNeed {
    let beside = database_beside_cache(kind, memory);
    let shared = database_cache(memory, two);
    let cache = if kind == DatabaseKind::Mysql && !sites {
        // Without sites it takes half of what is left for its cache.
        let postgres = if two {
            shared + database_beside_cache(DatabaseKind::Postgresql, memory)
        } else {
            0
        };
        let left = memory.saturating_sub(kept(sites) + beside + postgres);
        (left / 2 / 128 * 128).max(shared)
    } else {
        shared
    };
    let now = match kind {
        DatabaseKind::Postgresql => 60,
        DatabaseKind::Mysql => beside,
        DatabaseKind::Mariadb => 110,
    };
    DatabaseNeed {
        now,
        most: cache + beside,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::room::database_fits;
    use DatabaseKind::{Mysql, Postgresql};

    #[test]
    fn a_second_program_needs_a_server_of_two_gigabytes() {
        // What /proc/meminfo reports on servers of 1, 2, 4 and 8 GB.
        assert!(!database_fits(957, Mysql, true, true));
        assert!(database_fits(957, Mysql, false, true));
        assert!(database_fits(1963, Mysql, true, true));
        // Together they fit wherever the agent lets both in.
        for memory in [1963, 3915, 7937] {
            for sites in [true, false] {
                let both = need(Postgresql, memory, true, sites).most + need(Mysql, memory, true, sites).most;
                assert!(kept(sites) + both <= memory, "{memory} {sites}");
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
    }

    #[test]
    fn a_program_from_the_future_does_not_hide_the_others() {
        let text = r#"[{"kind":"mysql","version":"9.7.4","running":true,"memory_bytes":233832448,
            "memory_limit_bytes":null,"connections":3,"max_connections":60},{"kind":"other","version":"1"}]"#;
        let programs = parse_status(text).unwrap();
        assert_eq!((programs.len(), programs.skipped()), (1, 1));
        assert_eq!(programs[0].kind, Mysql);
        assert!(parse_status("Unknown operation").is_none());
    }
}
