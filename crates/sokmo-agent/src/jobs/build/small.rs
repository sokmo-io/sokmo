//! What lowers the memory of a build script on a small server.
//!
//! Each is only the value that a program begins with. What the app sets in its script or in `.npmrc`, and what
//! somebody writes in the build command, comes later and counts.

use anyhow::{Context, Result};

use crate::host::Host;

/// A server that is sold with 2 GB tells a little less.
const SMALL_KIB: u64 = 2 * 1024 * 1024;

/// Fewer arenas of the C library, one thread for the native parts of Vite and its plugins.
const VALUES: [&str; 3] = ["MALLOC_ARENA_MAX=2", "RAYON_NUM_THREADS=1", "TOKIO_WORKER_THREADS=1"];
/// A small young heap. Node.js before 18.20 ends with an error when it finds this there.
const YOUNG_HEAP: &str = "NODE_OPTIONS=--max-semi-space-size=2";

/// For the environment of the build script with this version of Node.js.
pub fn values(host: &impl Host, node: &str) -> Result<Vec<String>> {
    let text = host.exec("/usr/bin/cat", &["/proc/meminfo"])?;
    let total: u64 = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse().ok())
        .context("Missing MemTotal")?;
    if total > SMALL_KIB {
        return Ok(Vec::new());
    }
    let major: u32 = node
        .split('.')
        .next()
        .and_then(|major| major.parse().ok())
        .unwrap_or_default();
    let heap = (major >= 20).then_some(YOUNG_HEAP);
    Ok(VALUES.into_iter().chain(heap).map(String::from).collect())
}
