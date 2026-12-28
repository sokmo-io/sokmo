//! How much memory a build on a server gets, and whether the server has it.

use sokmo_engine::build::frontend::FRONTEND_MEMORY;
use sokmo_engine::build::{LEAST_MEMORY, MEMORY};

use crate::models::{BuildState, Server, ServerMetric, Site, SiteBuild};
use crate::services::recognise::Library;

const MIB: i64 = 1024 * 1024;

/// What such an app gets when nobody chose another number, in MiB.
pub const fn memory_for(frontend: bool) -> u32 {
    if frontend { FRONTEND_MEMORY } else { MEMORY }
}

/// The frontends that need the most to build. A small server with a limit that fits it cannot build them.
pub const HEAVY: [Library; 2] = [Library::Vue, Library::Svelte];

/// A server that is sold with 1 GB says at least this, in MiB.
const SOLD_WITH_1_GB: u32 = 900;

/// Why this server is too small for a build with such a frontend, as far as its memory was measured. A person can still
/// choose it.
pub fn too_small(server: &Server, memory: Memory, library: Option<Library>) -> Option<String> {
    let total = memory.total.filter(|_| memory.suggested(true) < FRONTEND_MEMORY)?;
    if library.is_some_and(|library| HEAVY.contains(&library)) {
        return Some(format!(
            "Vue and Svelte need a server with 2 GB of memory to build, and {} has {}. Let GitHub Actions build it \
             instead. You can still try it here.",
            server.name,
            sold_as(total)
        ));
    }
    // The React starter kit was built in 573 MB on servers that are sold with 1 GB (#1136).
    (total < SOLD_WITH_1_GB).then(|| {
        format!(
            "This app needs a server with 1 GB of memory to build, and {} has less. Let GitHub Actions build it instead.",
            server.name
        )
    })
}

/// A server that is sold with 1 GB says a little less.
fn sold_as(mib: u32) -> String {
    let halves = mib.div_ceil(512).max(1);
    if halves.is_multiple_of(2) {
        format!("{} GB", halves / 2)
    } else {
        format!("{}.5 GB", halves / 2)
    }
}

/// What a server has, in MiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub total: Option<u32>,
    pub free: Option<u32>,
    pub swap: Option<u32>,
}

impl Memory {
    pub async fn of(server_id: u64) -> laravel::Result<Self> {
        let reading = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server_id) & ServerMetric::mem_total_bytes.is_not_null())
            .order_by(ServerMetric::captured_at.desc())
            .first()
            .await?;
        Ok(reading.as_ref().map(Self::read).unwrap_or_default())
    }

    pub fn read(reading: &ServerMetric) -> Self {
        let mib = |bytes: Option<i64>| bytes.and_then(|bytes| u32::try_from(bytes / MIB).ok());
        Self {
            total: mib(reading.mem_total_bytes),
            free: mib(reading.mem_available_bytes),
            swap: mib(reading.swap_total_bytes),
        }
    }

    /// Never more than the server has, with room for its sites beside it.
    pub fn suggested(self, frontend: bool) -> u32 {
        let wanted = memory_for(frontend);
        let most = self.total.map_or(wanted, |total| total / 5 * 3);
        wanted.min(most).max(LEAST_MEMORY)
    }

    /// What a person chose, or else the suggestion.
    pub fn limit(self, chosen: Option<i32>, frontend: bool) -> u32 {
        let chosen = chosen.and_then(|chosen| u32::try_from(chosen).ok());
        chosen.unwrap_or_else(|| self.suggested(frontend))
    }

    /// The most a person may choose.
    pub fn most(self) -> u32 {
        let all = self.total.unwrap_or(4096).saturating_add(self.swap.unwrap_or_default());
        all.clamp(LEAST_MEMORY, 4096)
    }
}

/// What a build of the site may use now, as the row of the build has it.
pub async fn memory_limit(site: &Site, frontend: bool) -> laravel::Result<i32> {
    let memory = Memory::of(site.server_id).await?;
    Ok(memory.limit(site.build_memory_mib, frontend).try_into()?)
}

/// So many of the last good builds say how much memory the next one can need. An app changes, so old ones do not count.
const MEASURED: u64 = 5;

/// The most memory that one of the last good builds of the site used, because a build with kept packages takes less
/// than one without. The server wants this much free before the next one begins, and the page shows it.
pub async fn highest_peak(site_id: u64) -> laravel::Result<Option<i32>> {
    let good = SiteBuild::site_id.eq(site_id) & SiteBuild::state.eq(BuildState::Built);
    let peaks: Vec<Option<i32>> = SiteBuild::query()
        .filter(good & SiteBuild::peak_mib.is_not_null())
        .order_by(SiteBuild::id.desc())
        .limit(MEASURED)
        .pluck(SiteBuild::peak_mib)
        .await?;
    Ok(peaks.into_iter().flatten().max())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_server_is_named_as_it_is_sold() {
        for (mib, sold) in [
            (458, "0.5 GB"),
            (957, "1 GB"),
            (1024, "1 GB"),
            (1450, "1.5 GB"),
            (1967, "2 GB"),
        ] {
            assert_eq!(sold_as(mib), sold);
        }
    }
}
