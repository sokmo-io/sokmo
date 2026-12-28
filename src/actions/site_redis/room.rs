//! How much memory the Redis of a site may have. The numbers are those of the agent, which refuses a larger one.

use std::collections::HashMap;

use laravel::db;
use serde::Serialize;
use sokmo_engine::redis;

use crate::models::Server;

/// What a person picks from: each one is twice the one before.
const LIMITS: [u32; 7] = [16, 32, 64, 128, 256, 512, redis::MOST_LIMIT];

/// Without a reading of the memory. The agent looks for itself before it changes anything.
const UNREAD: u32 = 64;

/// The limits of all Redis on a server, in MiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Room {
    /// The memory of the server. `None` before its first reading.
    pub memory: Option<u64>,
    /// What all of them may have together.
    pub most: Option<u64>,
    /// What the other sites have.
    pub others: u64,
}

impl Room {
    pub fn new(memory: Option<u64>, others: u64) -> Self {
        Self {
            memory,
            most: memory.map(redis::most_for_all),
            others,
        }
    }

    /// The room beside the other sites of the server.
    pub async fn beside(server: &Server, site_id: u64) -> laravel::Result<Self> {
        let (memory, others) = laravel::task::try_join!(
            crate::actions::php_settings::total_memory(server),
            limits(server.id, Some(site_id)),
        )?;
        Ok(Self::new(memory, others.iter().map(|limit| u64::from(*limit)).sum()))
    }

    /// Whether this site may have so much.
    pub fn holds(&self, limit: u32) -> bool {
        redis::valid_limit(limit) && self.most.is_none_or(|most| self.others + u64::from(limit) <= most)
    }

    /// What a person can pick here.
    pub fn choices(&self) -> Vec<u32> {
        LIMITS.into_iter().filter(|limit| self.holds(*limit)).collect()
    }

    /// The highest limit that fits beside the others. `None` when no Redis fits.
    pub fn highest(&self) -> Option<u32> {
        let free = self
            .most
            .map_or(u64::from(redis::MOST_LIMIT), |most| most.saturating_sub(self.others));
        let free = u32::try_from(free).unwrap_or(redis::MOST_LIMIT).min(redis::MOST_LIMIT);
        Some(free).filter(|free| redis::valid_limit(*free))
    }

    /// A small part of the memory, or the largest that still fits. `None` when not even the smallest does.
    pub fn suggested(&self) -> Option<u32> {
        let wanted = self.memory.map_or(UNREAD, |memory| {
            let gigabytes = (memory + 512) / 1024;
            u32::try_from(gigabytes.max(1) * 32)
                .unwrap_or(redis::MOST_LIMIT)
                .min(256)
        });
        self.choices().into_iter().rfind(|limit| *limit <= wanted)
    }

    /// Why there is no Redis of this size here, with the numbers.
    pub fn refusal(&self, server: &str, limit: u32) -> Option<String> {
        if self.holds(limit) {
            return None;
        }
        let most = self.most.unwrap_or_default();
        let free = most.saturating_sub(self.others);
        let taken = match self.others {
            0 => String::new(),
            others => format!(" The other sites there have {others} MB of it."),
        };
        let all = format!("All Redis on {server} together may have {most} MB, so that the sites keep enough memory.");
        Some(if free < u64::from(redis::LEAST_LIMIT) {
            format!(
                "{all}{taken} One more needs at least {} MB. Give the server more memory, or make another Redis \
                 smaller.",
                redis::LEAST_LIMIT
            )
        } else {
            format!("{all}{taken} Choose {free} MB or less.")
        })
    }
}

/// The limits on a server. During a change it is the larger of the old and the new one.
async fn limits(server_id: u64, except: Option<u64>) -> laravel::Result<Vec<u32>> {
    let (server, except) = (i64::try_from(server_id)?, except.map(i64::try_from).transpose()?);
    let rows: Vec<(i32,)> = db::query!(
        "SELECT greatest(site_redis.limit_mb, moving.limit_mb) FROM sites
         LEFT JOIN site_redis ON site_redis.site_id = sites.id
         LEFT JOIN site_redis_changes AS moving ON moving.site_id = sites.id AND moving.finished_at IS NULL
         WHERE sites.server_id = {server} AND ({except}::bigint IS NULL OR sites.id <> {except})
            AND coalesce(site_redis.limit_mb, moving.limit_mb) IS NOT NULL"
    )
    .select_as()
    .await?;
    Ok(rows.into_iter().filter_map(|(limit,)| limit.try_into().ok()).collect())
}

/// The limits on several servers. One without a Redis is not among them.
pub(super) async fn limits_on(server_ids: &[u64]) -> laravel::Result<HashMap<u64, Vec<u32>>> {
    let ids: Vec<String> = server_ids.iter().map(ToString::to_string).collect();
    let ids = format!("{{{}}}", ids.join(","));
    let rows: Vec<(i64, i32)> = db::query!(
        "SELECT sites.server_id, greatest(site_redis.limit_mb, moving.limit_mb) FROM sites
         LEFT JOIN site_redis ON site_redis.site_id = sites.id
         LEFT JOIN site_redis_changes AS moving ON moving.site_id = sites.id AND moving.finished_at IS NULL
         WHERE sites.server_id = ANY({ids}::bigint[]) AND coalesce(site_redis.limit_mb, moving.limit_mb) IS NOT NULL"
    )
    .select_as()
    .await?;
    let mut limits: HashMap<u64, Vec<u32>> = HashMap::new();
    for (server, limit) in rows {
        if let Ok(limit) = u32::try_from(limit) {
            limits.entry(u64::try_from(server)?).or_default().push(limit);
        }
    }
    Ok(limits)
}

/// What the PHP sites of a server leave free for every Redis on it, see [`sokmo_engine::php::room`].
pub async fn kept_free(server_id: u64) -> laravel::Result<u64> {
    Ok(limits(server_id, None).await?.into_iter().map(redis::kept_free).sum())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_part_of_the_memory_is_suggested_and_it_fits_beside_the_others() {
        let suggested = |memory, others| Room::new(Some(memory), others).suggested();
        assert_eq!(suggested(957, 0), Some(32));
        assert_eq!(suggested(1962, 0), Some(64));
        assert_eq!(suggested(3915, 0), Some(128));
        assert_eq!(suggested(7940, 0), Some(256));
        assert_eq!(suggested(64_000, 0), Some(256));
        // 256 MB for all on a server with 2 GB.
        assert_eq!(suggested(1962, 224), Some(32));
        assert_eq!(suggested(1962, 241), None);
        assert_eq!(Room::new(None, 500).suggested(), Some(64));
    }

    #[test]
    fn the_highest_limit_is_one_that_fits() {
        for (memory, others) in [
            (957, 0),
            (1962, 0),
            (1962, 100),
            (1962, 241),
            (64_000, 0),
            (64_000, 7_000),
        ] {
            let room = Room::new(Some(memory), others);
            match room.highest() {
                Some(limit) => {
                    assert!(room.holds(limit), "{memory} {others}");
                    assert!(!room.holds(limit + 1), "{memory} {others}");
                }
                None => assert!(room.choices().is_empty()),
            }
        }
    }

    #[test]
    fn only_what_the_agent_takes_is_offered() {
        assert_eq!(Room::new(Some(957), 0).choices(), [16, 32, 64]);
        assert_eq!(Room::new(Some(1962), 100).choices(), [16, 32, 64, 128]);
        assert_eq!(Room::new(None, 0).choices().last(), Some(&1024));
    }

    #[test]
    fn a_refusal_names_the_numbers() {
        let room = Room::new(Some(1962), 192);
        assert_eq!(room.refusal("web-1", 64), None);
        assert_eq!(
            room.refusal("web-1", 128).unwrap(),
            "All Redis on web-1 together may have 256 MB, so that the sites keep enough memory. The other sites there \
             have 192 MB of it. Choose 64 MB or less."
        );
        assert!(
            Room::new(Some(957), 64)
                .refusal("web-1", 16)
                .unwrap()
                .contains("at least 16 MB")
        );
    }
}
