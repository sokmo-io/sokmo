//! How full a server's disk is, and how long it lasts when the readings that are kept can say so.

use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::http::resources::METRICS_FRESH_SECONDS;
use crate::models::METRICS_KEPT_DAYS;

/// One reading in this many hours is enough for a line through a week.
const READING_HOURS: i64 = 3;
const DAY: f64 = 86_400.0;
/// Shorter than this, one deploy or one night of logs looks like a trend.
const TREND_DAYS: f64 = 3.0;
/// How much of the change a straight line must explain. Files that come and go, or one big upload, stay below.
const STEADY: f64 = 0.9;
/// A week of readings cannot tell what happens after this.
const AHEAD_DAYS: f64 = 60.0;
const SOON_DAYS: f64 = 30.0;
const ALMOST_FULL_PERCENT: i16 = 90;

/// The fuller of `/` and `/home`.
#[derive(Serialize)]
pub struct DiskOutlook {
    used_percent: i16,
    /// The words for the server's state use this on every page.
    almost_full: bool,
    /// How much more it holds than at the first of the readings, with at least a day between them.
    #[serde(skip_serializing_if = "Option::is_none")]
    grew_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    over_days: Option<i64>,
    /// Only while the disk fills steadily and soon.
    #[serde(skip_serializing_if = "Option::is_none")]
    full_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct Readings {
    server_id: i64,
    used_percent: i16,
    free: i64,
    first: i64,
    last: i64,
    seconds: f64,
    age: f64,
    /// Bytes in a second. `None` with one reading.
    slope: Option<f64>,
    steady: Option<f64>,
}

impl DiskOutlook {
    pub fn almost_full(&self) -> bool {
        self.almost_full
    }

    pub async fn for_server(server_id: u64) -> laravel::Result<Option<Self>> {
        let id = i64::try_from(server_id)?;
        Ok(Self::for_servers(&[id]).await?.remove(&id))
    }

    /// By the server's ID. One that was never measured is left out.
    pub async fn for_servers(ids: &[i64]) -> laravel::Result<HashMap<i64, Self>> {
        let ids = ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        let ids = format!("{{{ids}}}");
        let now = laravel::now().timestamp();
        let from = now.minus(METRICS_KEPT_DAYS.days());
        let step = READING_HOURS;
        let readings: Vec<Readings> = db::query!(
            "WITH latest AS (
                SELECT s.id AS server_id, m.home FROM servers s CROSS JOIN LATERAL (
                    SELECT COALESCE(home_used_percent > root_used_percent, false) AS home FROM server_metrics
                    WHERE server_id = s.id ORDER BY captured_at DESC, id DESC LIMIT 1
                ) m WHERE s.id = ANY({ids}::bigint[])
            ), readings AS (
                SELECT kept.server_id, EXTRACT(EPOCH FROM captured_at)::float8 AS at,
                    CASE WHEN home THEN home_used_percent ELSE root_used_percent END AS percent,
                    CASE WHEN home THEN home_used_bytes ELSE root_used_bytes END AS used,
                    CASE WHEN home THEN home_free_bytes ELSE root_free_bytes END AS free
                FROM latest CROSS JOIN LATERAL (
                    (SELECT server_id, captured_at, root_used_percent, root_used_bytes, root_free_bytes,
                        home_used_percent, home_used_bytes, home_free_bytes
                     FROM server_metrics WHERE server_id = latest.server_id
                     ORDER BY captured_at DESC, id DESC LIMIT 1)
                    UNION
                    SELECT reading.* FROM generate_series({from}::timestamp, {now}::timestamp, {step} * interval '1 hour') AS slot
                    CROSS JOIN LATERAL (
                        SELECT server_id, captured_at, root_used_percent, root_used_bytes, root_free_bytes,
                        home_used_percent, home_used_bytes, home_free_bytes
                        FROM server_metrics
                        WHERE server_id = latest.server_id
                            AND captured_at >= slot AND captured_at < slot + {step} * interval '1 hour'
                        ORDER BY captured_at LIMIT 1
                    ) AS reading
                ) AS kept
                WHERE captured_at >= {from}
            )
            SELECT server_id, (array_agg(percent ORDER BY at DESC))[1] AS used_percent,
                (array_agg(free ORDER BY at DESC))[1] AS free,
                (array_agg(used ORDER BY at))[1] AS first,
                (array_agg(used ORDER BY at DESC))[1] AS last,
                max(at) - min(at) AS seconds,
                EXTRACT(EPOCH FROM {now}::timestamptz)::float8 - max(at) AS age,
                regr_slope(used::float8, at) AS slope,
                regr_r2(used::float8, at) AS steady
            FROM readings
            WHERE percent IS NOT NULL AND used IS NOT NULL AND free IS NOT NULL
            GROUP BY server_id"
        )
        .select_as()
        .await?;
        Ok(readings
            .iter()
            .map(|readings| (readings.server_id, Self::of(readings, now)))
            .collect())
    }

    fn of(readings: &Readings, now: Timestamp) -> Self {
        let days = readings.seconds / DAY;
        let fresh = readings.age <= METRICS_FRESH_SECONDS as f64;
        let left = readings
            .slope
            .filter(|slope| *slope > 0.0 && fresh && days >= TREND_DAYS)
            .filter(|_| readings.steady.is_some_and(|steady| steady >= STEADY))
            .map(|slope| readings.free as f64 / slope / DAY)
            .filter(|left| *left <= AHEAD_DAYS);
        let grew = days >= 1.0;
        Self {
            used_percent: readings.used_percent,
            almost_full: readings.used_percent >= ALMOST_FULL_PERCENT || left.is_some_and(|left| left < SOON_DAYS),
            grew_bytes: grew.then_some(readings.last - readings.first),
            over_days: grew.then_some(days.round() as i64),
            full_at: left.map(|left| now.plus(((left * 24.0).round() as i64).hours())),
        }
    }
}
