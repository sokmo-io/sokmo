//! How many PHP sites a server has room for, and how each keeps its processes.
//!
//! The database programs come first, so their share of the memory stands here too.

use crate::database::DatabaseKind;

/// The four panel services peaked at 161 MiB including cache over three days on 2 GB servers, so we keep 256 MiB.
const PANEL: u64 = 256;

/// What the panel keeps on this server, in MiB.
pub fn panel_memory(runs_panel: bool) -> u64 {
    if runs_panel { PANEL } else { 0 }
}

/// PostgreSQL's shared buffers on a server with this much memory. All sizes are in MiB.
pub fn postgres_buffers(memory: u64) -> u64 {
    let percent = match (memory + 512) / 1024 {
        0..=2 => 15,
        3..=4 => 20,
        _ => 25,
    };
    (memory * percent / 100 / 128 * 128).max(128)
}

/// How many connections PostgreSQL takes on a server with this much memory.
pub fn postgres_connections(memory: u64) -> u64 {
    match (memory + 512) / 1024 {
        0..=3 => 100,
        4..=7 => 150,
        _ => 200,
    }
}

/// The cache of each database program on a server with sites. Two programs together get a third more
/// than one alone.
pub fn database_cache(memory: u64, two: bool) -> u64 {
    let alone = postgres_buffers(memory);
    if two {
        (alone * 2 / 3 / 128 * 128).max(128)
    } else {
        alone
    }
}

/// From this much memory on, MySQL also measures itself. Below, that costs more than it is worth.
pub const MEASURES_ITSELF: u64 = 7500;

/// What a program holds beside its full cache after a busy time. Measured on 1, 2 and 4 GB. While 40
/// clients sort and count at once, MySQL takes up to 360. MariaDB was measured with the smallest
/// [`temporary_cache`].
pub fn database_beside_cache(kind: DatabaseKind, cache: u64, memory: u64) -> u64 {
    match kind {
        DatabaseKind::Postgresql => 128,
        DatabaseKind::Mariadb => 128 + temporary_cache(cache) - temporary_cache(0),
        DatabaseKind::Mysql if memory >= MEASURES_ITSELF => 448,
        DatabaseKind::Mysql => 224,
    }
}

/// For all temporary tables of MySQL or MariaDB together, beside its cache. Larger ones go to the disk.
pub fn temporary_cache(cache: u64) -> u64 {
    (cache / 8).clamp(16, 256)
}

/// What database programs leave for Ubuntu, the sites and the panel.
pub fn database_reserve(sites: bool, panel: bool) -> u64 {
    let kept = if sites { 600 } else { 384 };
    kept + panel_memory(panel)
}

/// Whether `other` fits on a server with this much memory, also when it is busy, beside PostgreSQL if
/// `postgres`, and beside what Ubuntu, the sites and the panel keep.
pub fn database_fits(memory: u64, other: DatabaseKind, postgres: bool, sites: bool, panel: bool) -> bool {
    let cache = database_cache(memory, postgres);
    let mut needed = database_reserve(sites, panel) + cache + database_beside_cache(other, cache, memory);
    if postgres {
        needed += cache + database_beside_cache(DatabaseKind::Postgresql, cache, memory);
    }
    needed <= memory
}

/// [`sites_memory`] on a server that has MySQL or MariaDB, with PostgreSQL or without it.
pub fn sites_memory_beside(memory: u64, other: Option<DatabaseKind>, panel: bool) -> (u64, u64) {
    let databases = match other {
        None => postgres_buffers(memory),
        Some(other) => {
            // One alone never takes more than two together.
            let cache = database_cache(memory, true);
            2 * cache + database_beside_cache(other, cache, memory)
        }
    };
    let max = memory.saturating_sub(databases + 384 + panel_memory(panel)).max(256);
    (max * 9 / 10, max)
}

/// What all sites of a server may use together: from the first number on the kernel takes memory
/// back from them, and the second is the end.
pub fn sites_memory(memory: u64, panel: bool) -> (u64, u64) {
    sites_memory_beside(memory, None, panel)
}

/// A site at rest with one process, for a large app. A process more takes [`PROCESS`].
const SITE: u64 = 45;
const PROCESS: u64 = 6;

/// How much has to be free before a second PHP-FPM tries a release, in MiB. It takes [`SITE`] for a large
/// app; the example shop took 33 with two processes. The server keeps as much again.
pub const TRIAL: u64 = 2 * SITE;

/// How a PHP site keeps its processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhpPool {
    /// How many requests it answers at once.
    pub processes: u8,
    /// They always run. Otherwise they start with a visitor and end after a quiet minute.
    pub ready: bool,
}

impl PhpPool {
    /// The lines of PHP-FPM's pool file.
    pub fn directives(self) -> String {
        let Self { processes, ready } = self;
        if ready {
            return format!(
                "; With a fixed number, a burst of slow requests never waits for new processes.\n\
                 pm = static\npm.max_children = {processes}"
            );
        }
        format!(
            "; This server has many PHP sites. Processes start with a visitor and end after a quiet\n\
             ; minute, because those of all sites together would not fit in its memory.\n\
             pm = ondemand\npm.max_children = {processes}\npm.process_idle_timeout = 60s"
        )
    }
}

/// The room for PHP sites on a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhpRoom {
    processes: u8,
    /// Up to this many sites, the processes of each always run.
    pub ready: u64,
    /// With more sites, even their first processes do not fit beside the requests.
    pub sites: u64,
}

impl PhpRoom {
    /// `memory` is what the server reports, in MiB. Measured on 4 GB with a real Laravel app: with 40
    /// sites whose processes always run, the server lived on swap.
    pub fn new(memory: u64, panel: bool) -> Self {
        Self::beside(memory, None, panel)
    }

    /// [`PhpRoom::new`] on a server that has MySQL or MariaDB.
    pub fn beside(memory: u64, other: Option<DatabaseKind>, panel: bool) -> Self {
        Self::beside_redis(memory, other, 0, panel)
    }

    /// [`PhpRoom::beside`] on a server that keeps `redis` free for the Redis of its sites. See
    /// [`crate::redis::kept_free`].
    pub fn beside_redis(memory: u64, other: Option<DatabaseKind>, redis: u64, panel: bool) -> Self {
        // The kernel keeps a part of the memory, so a 4 GB server reports less.
        let processes = match (memory + 512) / 1024 {
            0..=1 => 4,
            2..=3 => 8,
            _ => 16,
        };
        let room = sites_memory_beside(memory, other, panel).0.saturating_sub(redis);
        Self {
            processes,
            ready: room / 2 / (SITE + PROCESS * u64::from(processes)),
            sites: room * 3 / 4 / SITE,
        }
    }

    /// For each site, when the server has `sites` PHP sites.
    pub fn pool(self, sites: u64) -> PhpPool {
        PhpPool {
            processes: self.processes,
            ready: sites <= self.ready,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_memory_comes_out_of_the_sites_once() {
        let mysql = Some(DatabaseKind::Mysql);
        for (total, other, panel, high, max, ready, sites) in [
            (1963, None, false, 1190, 1323, 6, 19),
            (1963, None, true, 960, 1067, 5, 16),
            (1963, mysql, false, 989, 1099, 5, 16),
            (1963, mysql, true, 758, 843, 4, 12),
            (3915, None, false, 2486, 2763, 8, 41),
            (3915, None, true, 2256, 2507, 8, 37),
            (3915, mysql, false, 2054, 2283, 7, 34),
            (3915, mysql, true, 1824, 2027, 6, 30),
        ] {
            let limits = sites_memory_beside(total, other, panel);
            let room = PhpRoom::beside(total, other, panel);
            assert_eq!(limits, (high, max), "{total} {other:?} panel={panel}");
            assert_eq!((room.ready, room.sites), (ready, sites));
        }
        assert_eq!(sites_memory(957, true), (230, 256));
    }

    #[test]
    fn panel_memory_must_fit_beside_both_databases() {
        assert!(database_fits(1464, DatabaseKind::Mysql, true, true, true));
        assert!(!database_fits(1463, DatabaseKind::Mysql, true, true, true));
        assert!(database_fits(1463, DatabaseKind::Mysql, true, true, false));
    }

    #[test]
    fn the_processes_follow_the_memory_and_the_sites() {
        // What /proc/meminfo reports on servers of 1, 2, 4 and 8 GB.
        for (memory, processes, ready, sites) in
            [(957, 4, 2, 6), (1963, 8, 6, 19), (3915, 16, 8, 41), (7937, 16, 17, 84)]
        {
            let room = PhpRoom::new(memory, false);
            assert_eq!((room.ready, room.sites), (ready, sites), "{memory}");
            assert_eq!(room.pool(ready), PhpPool { processes, ready: true });
            assert_eq!(
                room.pool(ready + 1),
                PhpPool {
                    processes,
                    ready: false
                }
            );
        }
    }

    #[test]
    fn the_connections_follow_the_memory() {
        for (memory, connections) in [(957, 100), (1963, 100), (3915, 150), (7937, 200), (15990, 200)] {
            assert_eq!(postgres_connections(memory), connections, "{memory}");
        }
    }

    #[test]
    fn a_second_database_program_takes_its_part_from_the_sites() {
        let mysql = Some(DatabaseKind::Mysql);
        for (memory, cache, sites, ready) in [(1963, 128, 1099, 5), (3915, 512, 2283, 7), (7937, 1280, 4545, 14)] {
            assert_eq!(database_cache(memory, true), cache);
            assert_eq!(sites_memory_beside(memory, mysql, false).1, sites);
            assert_eq!(PhpRoom::beside(memory, mysql, false).ready, ready);
            assert_eq!(sites_memory_beside(memory, None, false), sites_memory(memory, false));
        }
        assert!((512..70_000).all(|memory| database_cache(memory, false) <= 2 * database_cache(memory, true)));
    }

    #[test]
    fn redis_takes_its_part_from_the_php_sites_only() {
        let kept = crate::redis::kept_free(256);
        for (memory, ready, sites) in [(1963, 3, 11), (3915, 6, 32), (7937, 16, 75)] {
            let room = PhpRoom::beside_redis(memory, None, kept, false);
            assert_eq!((room.ready, room.sites), (ready, sites), "{memory}");
            assert_eq!(
                PhpRoom::beside_redis(memory, None, 0, false),
                PhpRoom::new(memory, false)
            );
        }
        // More than there is leaves sites that start with a visitor.
        assert!(!PhpRoom::beside_redis(957, None, 5000, false).pool(1).ready);
    }

    #[test]
    fn mysql_beside_postgresql_needs_two_gigabytes() {
        let fits = |memory, postgres, sites| database_fits(memory, DatabaseKind::Mysql, postgres, sites, false);
        assert!(!fits(957, true, true));
        assert!(!fits(957, true, false));
        assert!(fits(957, false, true));
        assert!(fits(1963, true, true) && fits(3915, true, true) && fits(7937, true, true));
    }

    #[test]
    fn a_very_small_server_still_answers() {
        let pool = PhpRoom::new(400, false).pool(1);
        assert_eq!(
            pool,
            PhpPool {
                processes: 4,
                ready: true
            }
        );
        assert!(pool.directives().contains("\npm = static\npm.max_children = 4"));
        let pool = PhpRoom::new(400, false).pool(9).directives();
        assert!(pool.contains("\npm = ondemand\npm.max_children = 4\npm.process_idle_timeout = 60s"));
    }
}
