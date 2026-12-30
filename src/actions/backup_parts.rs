//! Planning and checking the parts of a database backup.

use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{MAX_PARTS, PREFERRED_PARTS};

use super::site_data;
use crate::models::Site;
use crate::services::object_storage::{Bucket, StorageError};

const MARIADB_WRITE_TIMEOUT_AGENT: (u64, u64, u64) = (0, 22, 0);
const MIB: u64 = 1024 * 1024;

/// How to cut an upload into parts.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Parts {
    pub mib: u32,
    pub count: usize,
}

impl Parts {
    pub(super) async fn for_site(site: &Site, agent: (u64, u64, u64)) -> Self {
        // Only a guide for the number of parts, so a backup goes on without it.
        let bytes = Box::pin(site_data::database(site, true))
            .await
            .ok()
            .map(|data| data.bytes());
        // Older agents can lose MariaDB's connection while sending a large part.
        let target = if site.database_program() == DatabaseKind::Mariadb && agent < MARIADB_WRITE_TIMEOUT_AGENT {
            MAX_PARTS
        } else {
            PREFERRED_PARTS
        };
        Self::for_database(bytes, target)
    }

    /// Enough for twice the database, which is far more than its compressed dump. Unused
    /// signatures cost nothing. Parts are equal because some services demand it.
    fn for_database(bytes: Option<u64>, target: usize) -> Self {
        let Some(bytes) = bytes else {
            return Self {
                mib: 16,
                count: PREFERRED_PARTS,
            };
        };
        let needed = bytes.saturating_mul(2);
        // The agent holds one part in memory, even on servers with 1 GB. Stay at 64 MiB
        // until even 10,000 such parts would be too few.
        let mib = [(16, target), (32, target), (64, MAX_PARTS)]
            .into_iter()
            .find(|&(mib, limit)| needed <= u64::from(mib) * MIB * limit as u64)
            .map_or(128, |(mib, _)| mib);
        let count = usize::try_from(needed.div_ceil(u64::from(mib) * MIB)).unwrap_or(MAX_PARTS);
        Self {
            mib,
            count: count.clamp(64, MAX_PARTS),
        }
    }
}

pub(super) async fn assemble(
    bucket: &Bucket<'_>,
    key: &str,
    upload: &str,
    bytes: u64,
    part_mib: Option<i32>,
) -> Result<bool, StorageError> {
    let parts = bucket.parts(key, upload).await?;
    let size = part_mib.and_then(|mib| u64::try_from(mib).ok()).unwrap_or_default() * MIB;
    let whole = !parts.is_empty()
        && parts.iter().zip(1..).all(|(part, number)| part.number == number)
        && parts[..parts.len() - 1].iter().all(|part| part.bytes == size)
        && parts.iter().map(|part| part.bytes).sum::<u64>() == bytes;
    if whole {
        bucket.complete(key, upload, &parts).await?;
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_hold_twice_the_database_in_1000_parts_when_possible() {
        const GIB: u64 = 1024 * MIB;
        for (bytes, mib, count) in [
            (Some(0), 16, 64),
            (Some(8 * MIB), 16, 64),
            (Some(GIB), 16, 128),
            (Some(8_000 * MIB), 16, 1_000),
            (Some(8_000 * MIB + 1), 32, 501),
            (Some(16_000 * MIB), 32, 1_000),
            (Some(16_000 * MIB + 1), 64, 501),
            (Some(32_000 * MIB), 64, 1_000),
            (Some(32_000 * MIB + 1), 64, 1_001),
            (Some(100 * GIB), 64, 3200),
            (Some(300 * GIB), 64, 9600),
            (Some(320_000 * MIB), 64, 10_000),
            (Some(320_000 * MIB + 1), 128, 5_001),
            (Some(600 * GIB), 128, 9600),
            (Some(640_000 * MIB), 128, 10_000),
            (Some(640_000 * MIB + 1), 128, 10_000),
            (Some(u64::MAX), 128, 10_000),
            (None, 16, 1000),
        ] {
            assert_eq!(
                Parts::for_database(bytes, PREFERRED_PARTS),
                Parts { mib, count },
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn older_agents_keep_small_parts_for_mariadb_until_storage_needs_larger_ones() {
        for (bytes, mib, count) in [
            (80_000 * MIB, 16, 10_000),
            (80_000 * MIB + 1, 32, 5_001),
            (160_000 * MIB, 32, 10_000),
            (160_000 * MIB + 1, 64, 5_001),
            (320_000 * MIB + 1, 128, 5_001),
        ] {
            assert_eq!(Parts::for_database(Some(bytes), MAX_PARTS), Parts { mib, count });
        }
    }
}
