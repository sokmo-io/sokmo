//! How fast a site answered its health checks, by the hour.

use laravel::db;
use laravel::time::Timestamp;
use serde::Serialize;

/// With fewer answers "the slowest 5%" is not even one of them.
const ANSWERS_FOR_SLOWEST: i64 = 20;

const HOUR: i64 = 3600;

#[derive(Clone, Copy, Debug)]
pub enum Range {
    Day,
    Week,
    Month,
}

impl Range {
    /// How many seconds one entry covers, and how many entries there are.
    fn steps(self) -> (i64, i64) {
        match self {
            Self::Day => (HOUR, 24),
            Self::Week => (HOUR, 7 * 24),
            Self::Month => (6 * HOUR, 30 * 4),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AnswerTimes {
    from: Timestamp,
    at: Timestamp,
    /// Seconds from one entry to the next.
    every: i64,
    /// The first hour with checks. Before it nothing was kept.
    since: Option<Timestamp>,
    /// One entry for each step from `from` to now, also when nobody asked.
    steps: Vec<Answers>,
    deploys: Vec<Deploys>,
}

#[derive(Clone, Debug, Default, Serialize)]
struct Answers {
    checks: i64,
    failed: i64,
    /// Of the checks that passed, in ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    typical: Option<i32>,
    /// 5% of the answers were slower than this.
    #[serde(skip_serializing_if = "Option::is_none")]
    slowest: Option<i32>,
}

#[derive(db::FromRow)]
struct Step {
    place: i64,
    checks: i64,
    failed: i64,
    typical: Option<i32>,
    slowest: Option<i32>,
}

/// The deploys of one step that put a release in place, also when the last one came back.
#[derive(Debug, Serialize, db::FromRow)]
struct Deploys {
    /// The newest of them.
    at: Timestamp,
    sha: Option<String>,
    count: i64,
    went_back: bool,
}

impl AnswerTimes {
    pub async fn load(site_id: u64, range: Range) -> laravel::Result<Self> {
        let at = laravel::now().timestamp();
        let (every, count) = range.steps();
        // Whole hours of UTC, so that the entries stay where they are while the time moves on.
        let start = (at.as_second().div_euclid(every) - count + 1) * every;
        let from = Timestamp::from_second(start)?;
        let site_id = i64::try_from(site_id)?;

        // The answers of all hours of a step together: the median of medians is not the median.
        let rows: Vec<Step> = db::query!(
            "WITH hours AS (
                SELECT (EXTRACT(EPOCH FROM hour)::bigint - {start}) / {every} AS place, checks, times
                FROM site_answer_hours WHERE site_id = {site_id} AND hour >= {from}
            ), answers AS (
                SELECT place, COUNT(*) AS passed,
                    percentile_cont(ARRAY[0.5, 0.95]) WITHIN GROUP (ORDER BY ms::float8) AS shares
                FROM hours, unnest(times) AS ms GROUP BY place
            )
            SELECT place, SUM(checks) AS checks, SUM(checks) - COALESCE(MAX(passed), 0) AS failed,
                ROUND(MAX(shares[1]))::int AS typical,
                CASE WHEN MAX(passed) >= {ANSWERS_FOR_SLOWEST} THEN ROUND(MAX(shares[2]))::int END AS slowest
            FROM hours LEFT JOIN answers USING (place)
            GROUP BY place"
        )
        .select_as()
        .await?;
        let mut steps = vec![Answers::default(); usize::try_from(count)?];
        for row in rows {
            if let Some(step) = usize::try_from(row.place).ok().and_then(|place| steps.get_mut(place)) {
                *step = Answers {
                    checks: row.checks,
                    failed: row.failed,
                    typical: row.typical,
                    slowest: row.slowest,
                };
            }
        }

        let since = db::query!("SELECT MIN(hour) FROM site_answer_hours WHERE site_id = {site_id}")
            .scalar::<Option<Timestamp>>()
            .await?
            .flatten();
        let deploys = db::query!(
            "SELECT MAX(d.created_at) AS at, (array_agg(r.sha ORDER BY d.created_at DESC, d.id DESC))[1] AS sha,
                COUNT(*) AS count, bool_or(d.status = 'rolled_back') AS went_back
            FROM deployments d LEFT JOIN releases r ON r.id = d.release_id
            WHERE d.site_id = {site_id} AND d.created_at >= {from} AND d.status IN ('succeeded', 'rolled_back')
            GROUP BY (EXTRACT(EPOCH FROM d.created_at)::bigint - {start}) / {every}
            ORDER BY 1"
        )
        .select_as()
        .await?;

        Ok(Self {
            from,
            at,
            every,
            since,
            steps,
            deploys,
        })
    }
}
