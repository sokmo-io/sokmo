//! How many PHP sites a server has room for, and how each keeps its processes.

/// PostgreSQL's shared buffers on a server with this much memory. All sizes are in MiB.
pub fn postgres_buffers(memory: u64) -> u64 {
    let percent = match (memory + 512) / 1024 {
        0..=2 => 15,
        3..=4 => 20,
        _ => 25,
    };
    (memory * percent / 100 / 128 * 128).max(128)
}

/// What all sites of a server may use together: from the first number on the kernel takes memory
/// back from them, and the second is the end.
pub fn sites_memory(memory: u64) -> (u64, u64) {
    let max = memory.saturating_sub(postgres_buffers(memory) + 384).max(256);
    (max * 9 / 10, max)
}

/// A site at rest with one process, for a large app. A process more takes [`PROCESS`].
const SITE: u64 = 45;
const PROCESS: u64 = 6;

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
    pub fn new(memory: u64) -> Self {
        // The kernel keeps a part of the memory, so a 4 GB server reports less.
        let processes = match (memory + 512) / 1024 {
            0..=1 => 4,
            2..=3 => 8,
            _ => 16,
        };
        let (room, _) = sites_memory(memory);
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
    fn the_processes_follow_the_memory_and_the_sites() {
        // What /proc/meminfo reports on servers of 1, 2, 4 and 8 GB.
        for (memory, processes, ready, sites) in
            [(957, 4, 2, 6), (1963, 8, 6, 19), (3915, 16, 8, 41), (7937, 16, 17, 84)]
        {
            let room = PhpRoom::new(memory);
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
    fn a_very_small_server_still_answers() {
        let pool = PhpRoom::new(400).pool(1);
        assert_eq!(
            pool,
            PhpPool {
                processes: 4,
                ready: true
            }
        );
        assert!(pool.directives().contains("\npm = static\npm.max_children = 4"));
        let pool = PhpRoom::new(400).pool(9).directives();
        assert!(pool.contains("\npm = ondemand\npm.max_children = 4\npm.process_idle_timeout = 60s"));
    }
}
