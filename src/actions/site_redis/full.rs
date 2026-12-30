//! One message when the Redis of a site is nearly full, and one when there is room again. Asked with the readings of
//! its server, and only an answer of now counts: without one, everything stays as it was told.

use std::time::{Duration, Instant};

use laravel::db;
use laravel::model::update;
use laravel::time::Timestamp;
use sokmo_engine::redis::RedisStatus;

use super::super::metric_alerts::Reading;
use super::super::metrics::{begin_after_last, reached};
use super::waiting::status_on;
use super::{Room, is_connected, old_agent, places};
use crate::models::{Server, Site, SiteRedis, SiteRedisChange};
use crate::notifications;
use crate::services::remote::Connection;

/// From here on the page asks for more room too: `HIGH` in `resources/js/lib/redis.ts`. There is room again from
/// 5 points below, as for the disk of a server.
const NEARLY_FULL: u8 = 80;

/// The other readings of the server wait for this. The next run goes on after the last site.
const TIME: Duration = Duration::from_secs(30);

const MIB: u64 = 1024 * 1024;

/// How full one Redis is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fullness {
    pub used_mb: u64,
    pub limit_mb: u64,
    pub percent: u8,
}

impl Fullness {
    /// Nothing for a Redis that did not answer or is being removed.
    fn of(status: &RedisStatus) -> Option<Self> {
        if !status.running || status.removing {
            return None;
        }
        let (used, limit) = (status.used_bytes?, status.limit_bytes.filter(|limit| *limit > 0)?);
        Some(Self {
            used_mb: used.saturating_add(MIB / 2) / MIB,
            limit_mb: limit / MIB,
            percent: u8::try_from(used.saturating_mul(100) / limit).unwrap_or(100).min(100),
        })
    }
}

/// Looks at every Redis of a server. `sites` are all of its sites.
pub async fn watch(connection: &Connection, server: &Server, sites: &[Site]) {
    if old_agent(server).is_some() {
        return;
    }
    if let Err(error) = look(connection, server, sites).await {
        tracing::warn!(server_id = server.id, %error, "could not look how full Redis is");
    }
}

async fn look(connection: &Connection, server: &Server, sites: &[Site]) -> laravel::Result<()> {
    let ids: Vec<u64> = sites
        .iter()
        .filter(|site| !site.removing())
        .map(|site| site.id)
        .collect();
    // One that is not sure, or never ran, is asked about elsewhere first.
    let sure = SiteRedis::unsure.eq(false) & SiteRedis::version.is_not_null();
    let has = SiteRedis::query()
        .filter(SiteRedis::site_id.is_in(ids) & sure)
        .get()
        .await?;
    if has.is_empty() {
        return Ok(());
    }
    let changing = SiteRedisChange::open().pluck(SiteRedisChange::site_id).await?;
    let redis_of = |site: &Site| has.iter().find(|redis| redis.site_id == site.id);
    let mut sites: Vec<Site> = sites
        .iter()
        .filter(|site| redis_of(site).is_some() && !changing.contains(&site.id))
        .cloned()
        .collect();
    let key = format!("server:{}:redis-of-site", server.id);
    begin_after_last(&key, &mut sites).await;
    let until = Instant::now() + TIME;
    for site in &sites {
        if Instant::now() >= until {
            break;
        }
        reached(&key, site).await;
        let Some(redis) = redis_of(site) else { continue };
        // The answer is not older than this.
        let asked_at = laravel::now().timestamp();
        // One that hangs must not take the time of the readings that follow.
        let left = until.saturating_duration_since(Instant::now());
        let Ok(answer) = tokio::time::timeout(left, status_on(connection, site)).await else {
            tracing::warn!(site_id = site.id, "the Redis of a site did not answer in time");
            break;
        };
        let known = match answer {
            Ok(status) => match Fullness::of(&status) {
                Some(full) => Box::pin(record(server, site, redis.id, asked_at, full)).await,
                None => Ok(()),
            },
            Err(error) => Err(error),
        };
        if let Err(error) = known {
            tracing::warn!(site_id = site.id, %error, "could not look how full the Redis of a site is");
        }
    }
    Ok(())
}

/// Saves the message together with what was told, so that two workers send one.
async fn record(server: &Server, site: &Site, id: u64, asked_at: Timestamp, full: Fullness) -> laravel::Result<()> {
    db::transaction(async |_| {
        let Some(mut redis) = SiteRedis::query().lock_for_update().find(id).await? else {
            return Ok(());
        };
        // The limit changed while the server answered, or a change of this Redis began.
        let changing = SiteRedisChange::open().filter(SiteRedisChange::site_id.eq(site.id));
        if redis.unsure || u64::from(redis.limit_mb.unsigned_abs()) != full.limit_mb || changing.exists().await? {
            return Ok(());
        }
        let mut alert = redis.memory_alert.unwrap_or_default();
        let told = alert.transition(asked_at, Some(Reading::percent(full.percent)), NEARLY_FULL, 0);
        update!(redis {
            memory_alert: Some(alert)
        })
        .await?;
        if told.is_none() {
            return Ok(());
        }
        let notice = if alert.open {
            let room = Room::beside(server, site.id).await?;
            let places = places(site);
            // The settings can name a Redis elsewhere.
            let only_cache = is_connected(site) && places.cache && !places.queue && !places.sessions;
            notifications::redis_nearly_full(site, server, full, &room, only_cache)
        } else {
            notifications::redis_has_room(site, full)
        };
        Box::pin(notifications::notify(notice)).await?;
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(used: u64) -> RedisStatus {
        RedisStatus {
            running: true,
            used_bytes: Some(used),
            limit_bytes: Some(64 * MIB),
            ..RedisStatus::default()
        }
    }

    #[test]
    fn only_a_redis_that_answers_has_a_fullness() {
        let percent = |status: RedisStatus| Fullness::of(&status).map(|full| full.percent);
        assert_eq!(percent(answer(64 * MIB * 80 / 100)), Some(79));
        assert_eq!(percent(answer(64 * MIB * 80 / 100 + 1)), Some(80));
        assert_eq!(percent(answer(70 * MIB)), Some(100));
        assert_eq!(percent(answer(u64::MAX)), Some(100));
        for silent in [
            RedisStatus::default(),
            RedisStatus {
                running: false,
                ..answer(MIB)
            },
            RedisStatus {
                removing: true,
                ..answer(MIB)
            },
            RedisStatus {
                used_bytes: None,
                ..answer(MIB)
            },
            RedisStatus {
                limit_bytes: Some(0),
                ..answer(MIB)
            },
        ] {
            assert_eq!(percent(silent), None);
        }
    }
}
