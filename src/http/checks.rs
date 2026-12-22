//! The last health checks of many sites at once, as small as they get.

use std::collections::{BTreeMap, HashMap};

use laravel::db;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::PULSE_STRIP_LENGTH;

/// A check as the strip query reads it: status code, response time, and its minute since 1970.
type Check = (i32, Option<i32>, i64);

/// The health strip of a site in a list. A page may hold hundreds, so it only says what differs from
/// a `200` every minute.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PulseStrip {
    /// The minute of the newest check, counted from 1970.
    at: i64,
    /// Response times, oldest first. `null` when there was no answer.
    ms: Vec<Option<i32>>,
    /// The status codes other than 200, by their place in `ms`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    codes: BTreeMap<usize, i32>,
    /// The minutes between one check and the next. Left out when each is 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    gaps: Option<Vec<i64>>,
}

impl PulseStrip {
    /// `None` without checks. They come oldest first.
    fn new(checks: &[Check]) -> Option<Self> {
        let (_, _, at) = *checks.last()?;
        let gaps: Vec<i64> = checks.windows(2).map(|pair| pair[1].2 - pair[0].2).collect();
        Some(Self {
            at,
            ms: checks.iter().map(|(_, ms, _)| *ms).collect(),
            codes: checks
                .iter()
                .enumerate()
                .filter(|(_, (code, ..))| *code != 200)
                .map(|(index, (code, ..))| (index, *code))
                .collect(),
            gaps: gaps.iter().any(|gap| *gap != 1).then_some(gaps),
        })
    }

    pub fn last_response_ms(&self) -> Option<i32> {
        self.ms.last().copied().flatten()
    }
}

#[derive(db::FromRow)]
struct SiteChecks {
    id: i64,
    #[db(json)]
    checks: Vec<Check>,
}

/// The strips of these sites, by site ID. A site without checks has none.
pub async fn strips(sites: &[i64]) -> laravel::Result<HashMap<i64, PulseStrip>> {
    if sites.is_empty() {
        return Ok(HashMap::new());
    }
    let length = PULSE_STRIP_LENGTH.cast_signed();
    let rows: Vec<SiteChecks> = db::query!(
        "SELECT sites.id, json_agg(
                json_build_array(status_code, response_ms, FLOOR(EXTRACT(EPOCH FROM checked_at) / 60)::bigint)
                ORDER BY checked_at, recent.id
            ) AS checks
        FROM sites
        CROSS JOIN LATERAL (
            SELECT id, status_code, response_ms, checked_at FROM health_checks
            WHERE site_id = sites.id ORDER BY checked_at DESC, id DESC LIMIT {length}
        ) AS recent
        WHERE sites.id IN ({...sites})
        GROUP BY sites.id"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| Some((row.id, PulseStrip::new(&row.checks)?)))
        .collect())
}

/// One round of checks over many sites: each site's newest check, or the one before it, and so on.
#[derive(db::FromRow, Serialize)]
pub struct CheckRound {
    at: Timestamp,
    /// Of the checks that passed, in milliseconds.
    p50: Option<f64>,
    p95: Option<f64>,
    passed: i64,
    total: i64,
}

/// The last rounds of these sites, oldest first.
pub async fn rounds(sites: &[u64]) -> laravel::Result<Vec<CheckRound>> {
    if sites.is_empty() {
        return Ok(Vec::new());
    }
    let sites: Vec<i64> = sites.iter().map(|id| id.cast_signed()).collect();
    let length = PULSE_STRIP_LENGTH.cast_signed();
    db::query!(
        "SELECT MAX(checked_at) AS at,
            percentile_cont(0.5) WITHIN GROUP (ORDER BY response_ms) FILTER (WHERE status_code = 200) AS p50,
            percentile_cont(0.95) WITHIN GROUP (ORDER BY response_ms) FILTER (WHERE status_code = 200) AS p95,
            COUNT(*) FILTER (WHERE status_code = 200) AS passed,
            COUNT(*) AS total
        FROM sites
        CROSS JOIN LATERAL (
            SELECT status_code, response_ms, checked_at,
                ROW_NUMBER() OVER (ORDER BY checked_at DESC, id DESC) AS round
            FROM health_checks
            WHERE site_id = sites.id ORDER BY checked_at DESC, id DESC LIMIT {length}
        ) AS recent
        WHERE sites.id IN ({...sites})
        GROUP BY round
        ORDER BY round DESC"
    )
    .select_as()
    .await
}
