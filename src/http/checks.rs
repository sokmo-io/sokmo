//! The last health checks of many sites at once, as small as they get.

use std::collections::{BTreeMap, HashMap};

use laravel::db;
use laravel::time::{Dates, Timestamp, ToSpan};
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

/// The panel keeps the checks of the last hour. Two checks of each site are in a point, so one that
/// comes a little late does not leave a gap.
const POINTS: i32 = 30;
const POINT_SECONDS: i32 = 120;

/// How fast the sites answered in the last hour. Only checks that passed count.
#[derive(Default, Serialize)]
pub struct AnswerTimes {
    /// Half of the answers were faster, in milliseconds. `None` without any.
    typical: Option<f64>,
    /// Oldest first, always the whole hour.
    points: Vec<AnswerPoint>,
}

#[derive(Serialize)]
struct AnswerPoint {
    /// When its two minutes began.
    at: Timestamp,
    typical: Option<f64>,
    /// 5% of the answers were slower than this.
    slowest: Option<f64>,
    checks: i64,
    failed: i64,
}

#[derive(db::FromRow)]
struct AnswerGroup {
    /// Counted back from now; the group without one has the whole hour.
    slot: Option<i32>,
    typical: Option<f64>,
    slowest: Option<f64>,
    checks: i64,
    failed: i64,
}

impl AnswerTimes {
    /// Of the whole team, or only of a project or a server.
    pub async fn of(team_id: u64, project_id: Option<u64>, server_id: Option<u64>) -> laravel::Result<Self> {
        let now = laravel::now().timestamp();
        let since = now.minus(i64::from(POINTS * POINT_SECONDS).seconds());
        let (team_id, project) = (i64::try_from(team_id)?, project_id.map(i64::try_from).transpose()?);
        let server = server_id.map(i64::try_from).transpose()?;
        let groups: Vec<AnswerGroup> = db::query!(
            "SELECT slot,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY response_ms) FILTER (WHERE status_code = 200) AS typical,
                percentile_cont(0.95) WITHIN GROUP (ORDER BY response_ms) FILTER (WHERE status_code = 200) AS slowest,
                COUNT(*) AS checks,
                COUNT(*) FILTER (WHERE status_code <> 200) AS failed
            FROM (
                SELECT status_code, response_ms,
                    FLOOR(EXTRACT(EPOCH FROM {now}::timestamp - checked_at) / {POINT_SECONDS}::int)::int AS slot
                FROM health_checks
                JOIN sites ON sites.id = health_checks.site_id
                WHERE sites.team_id = {team_id} AND ({project}::bigint IS NULL OR sites.project_id = {project})
                    AND ({server}::bigint IS NULL OR sites.server_id = {server})
                    AND checked_at > {since} AND checked_at <= {now}
            ) AS recent
            GROUP BY GROUPING SETS ((slot), ())"
        )
        .select_as()
        .await?;

        let typical = groups
            .iter()
            .find(|group| group.slot.is_none())
            .and_then(|group| group.typical);
        let mut by_slot: HashMap<i32, AnswerGroup> = groups
            .into_iter()
            .filter_map(|group| Some((group.slot?, group)))
            .collect();
        let points = (0..POINTS)
            .rev()
            .map(|slot| {
                let group = by_slot.remove(&slot);
                AnswerPoint {
                    at: now.minus(i64::from((slot + 1) * POINT_SECONDS).seconds()),
                    typical: group.as_ref().and_then(|group| group.typical),
                    slowest: group.as_ref().and_then(|group| group.slowest),
                    checks: group.as_ref().map_or(0, |group| group.checks),
                    failed: group.map_or(0, |group| group.failed),
                }
            })
            .collect();
        Ok(Self { typical, points })
    }
}
