//! Per-day series for the charts. Each series is one query over its window, then one entry
//! for every day of the window, so a quiet day is a zero (or `null`) rather than a gap. Days are UTC
//! dates, like the rest of the panel's clock.

use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

pub use crate::models::UPTIME_DAYS;

/// How many days the overview's deploy chart and the agents page's call counts cover.
pub const RECENT_DAYS: i64 = 14;

/// The last `days` days, oldest first and ending today, and the instant the first one starts.
pub fn window(days: i64) -> laravel::Result<(Vec<Date>, Timestamp)> {
    let today = laravel::now().start_of_day()?;
    let first = today.minus((days - 1).days());
    let dates = (0..days).map(|offset| first.plus(offset.days()).date()).collect();

    Ok((dates, first.timestamp()))
}

#[derive(Serialize, db::FromRow)]
pub struct AuditDay {
    date: Date,
    total: i64,
    bad: i64,
}

pub async fn audit_activity(team_id: u64) -> laravel::Result<Vec<AuditDay>> {
    let (dates, since) = window(RECENT_DAYS)?;
    let team_id = signed(team_id);
    let mut counts: HashMap<_, _> = db::query!(
        "SELECT created_at::date AS date, COUNT(*) AS total,
            COUNT(*) FILTER (WHERE result IN ('failed', 'error', 'denied', 'rejected', 'forbidden', 'unauthorized')) AS bad
         FROM audit_logs
         WHERE team_id = {team_id} AND created_at >= {since}
         GROUP BY created_at::date"
    )
    .select_as::<AuditDay>()
    .await?
    .into_iter()
    .map(|day| (day.date, day))
    .collect();

    Ok(dates
        .into_iter()
        .map(|date| counts.remove(&date).unwrap_or(AuditDay { date, total: 0, bad: 0 }))
        .collect())
}

/// One day of the overview's deploy chart. Failed and rolled-back deploys count as failed; queued
/// and running ones are not counted yet.
#[derive(Debug, Serialize)]
pub struct DeployDay {
    pub date: Date,
    pub succeeded: i64,
    pub failed: i64,
}

#[derive(db::FromRow)]
struct DeployCount {
    day: Date,
    succeeded: i64,
    failed: i64,
}

/// The team's deploys per day over the last [`RECENT_DAYS`], by the day they were started.
pub async fn deploys_per_day(team_id: u64) -> laravel::Result<Vec<DeployDay>> {
    let (dates, since) = window(RECENT_DAYS)?;
    let team_id = signed(team_id);

    let counts: HashMap<Date, DeployCount> = db::query!(
        "SELECT created_at::date AS day,
            COUNT(*) FILTER (WHERE status = 'succeeded') AS succeeded,
            COUNT(*) FILTER (WHERE status IN ('failed', 'rolled_back')) AS failed
        FROM deployments
        WHERE team_id = {team_id} AND created_at >= {since}
        GROUP BY day"
    )
    .select_as::<DeployCount>()
    .await?
    .into_iter()
    .map(|count| (count.day, count))
    .collect();

    Ok(dates
        .into_iter()
        .map(|date| {
            let count = counts.get(&date);
            DeployDay {
                date,
                succeeded: count.map_or(0, |count| count.succeeded),
                failed: count.map_or(0, |count| count.failed),
            }
        })
        .collect())
}

/// One day of a site's uptime calendar: the share of its health checks that answered 200, from 0
/// to 100 with two decimals, or `null` on a day without checks.
#[derive(Debug, Serialize)]
pub struct UptimeDay {
    pub date: Date,
    pub percent: Option<f64>,
}

#[derive(db::FromRow)]
struct CheckCount {
    day: Date,
    checks: i64,
    passed: i64,
}

/// The site's uptime per day over the last [`UPTIME_DAYS`]. A check passes as the health check
/// itself decides: a 200 answer.
pub async fn uptime_days(site_id: u64) -> laravel::Result<Vec<UptimeDay>> {
    let (dates, _) = window(UPTIME_DAYS)?;
    let first = dates[0];
    let site_id = signed(site_id);

    let percents: HashMap<Date, f64> = db::query!(
        "SELECT day, checks, passed FROM site_uptime_days
         WHERE site_id = {site_id} AND day >= {first}"
    )
    .select_as::<CheckCount>()
    .await?
    .into_iter()
    .filter(|count| count.checks > 0)
    .map(|count| (count.day, percent(count.passed, count.checks)))
    .collect();

    Ok(dates
        .into_iter()
        .map(|date| UptimeDay {
            percent: percents.get(&date).copied(),
            date,
        })
        .collect())
}

/// `part` of `whole` as a percentage, rounded to two decimals.
fn percent(part: i64, whole: i64) -> f64 {
    (part as f64 * 10_000.0 / whole as f64).round() / 100.0
}

/// One day of a token's MCP calls.
#[derive(Debug, Serialize)]
pub struct CallDay {
    pub date: Date,
    pub count: i64,
}

#[derive(db::FromRow)]
struct CallCount {
    token_id: Option<String>,
    actor_name: String,
    day: Date,
    calls: i64,
}

/// Who made a group of MCP calls: the token's id, which calls record since it was added, or else
/// the token's name, which older calls carry as their actor.
#[derive(Debug, PartialEq, Eq, Hash)]
enum Caller {
    Id(u64),
    Name(String),
}

/// The team's MCP calls per caller and day over the last [`RECENT_DAYS`], from the audit log.
/// Calls refused for a bad token never reach a team, so they are not here.
pub async fn calls_per_day(team_id: u64) -> laravel::Result<CallsPerDay> {
    let (dates, since) = window(RECENT_DAYS)?;
    let team_id = signed(team_id);

    let rows: Vec<CallCount> = db::query!(
        "SELECT meta->'call'->>'token_id' AS token_id, actor_name, created_at::date AS day, COUNT(*) AS calls
        FROM audit_logs
        WHERE team_id = {team_id} AND actor_type = 'agent' AND created_at >= {since}
            AND meta->'call'->>'grant_id' IS NULL
        GROUP BY 1, 2, 3"
    )
    .select_as()
    .await?;

    let mut counts: HashMap<(Caller, Date), i64> = HashMap::new();
    for row in rows {
        let caller = match row.token_id {
            Some(id) => match id.parse() {
                Ok(id) => Caller::Id(id),
                Err(_) => continue,
            },
            None => Caller::Name(row.actor_name),
        };
        *counts.entry((caller, row.day)).or_default() += row.calls;
    }

    Ok(CallsPerDay { dates, counts })
}

/// The calls [`calls_per_day`] counted, read per token with [`CallsPerDay::for_token`].
pub struct CallsPerDay {
    dates: Vec<Date>,
    counts: HashMap<(Caller, Date), i64>,
}

impl CallsPerDay {
    /// The token's calls on each day. `by_name` says whether calls that carry only a name are the
    /// token's: true for the newest token of that name.
    pub fn for_token(&self, id: u64, name: &str, by_name: bool) -> Vec<CallDay> {
        self.dates
            .iter()
            .map(|&date| {
                let by_id = self.counts.get(&(Caller::Id(id), date)).copied().unwrap_or(0);
                let named = if by_name {
                    self.counts
                        .get(&(Caller::Name(name.to_owned()), date))
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                };
                CallDay {
                    date,
                    count: by_id + named,
                }
            })
            .collect()
    }
}

/// An id as the `bigint` the tables store.
fn signed(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::percent;

    #[test]
    fn percentages_round_to_two_decimals() {
        assert_eq!(percent(2, 3), 66.67);
        assert_eq!(percent(0, 5), 0.0);
        assert_eq!(percent(5, 5), 100.0);
    }
}
