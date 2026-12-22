//! Per-day series for the charts. Each series is one query over its window, then one entry
//! for every day of the window. Only uptime is stored by UTC day.

use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::time::tz::{TimeZone, TimeZoneDatabase};
use laravel::time::{Dates, Timestamp, ZonedDateTime};
use serde::Serialize;

pub use crate::models::UPTIME_DAYS;

/// How many days the overview's deploy chart and the agents page's call counts cover.
pub const RECENT_DAYS: i64 = 14;

pub const ZONE_COOKIE: &str = "sokmo_timezone";

/// Now, in the time zone the browser reported.
///
/// Zones come from the data built into the panel. Browsers still report names such as
/// `Asia/Calcutta` that Ubuntu no longer installs, so neither the system nor PostgreSQL is asked.
pub fn local_now(request: &Request) -> ZonedDateTime {
    let zone = request
        .cookie(ZONE_COOKIE)
        .filter(|name| name.len() <= 64)
        .and_then(|name| TimeZoneDatabase::bundled().get(&name).ok())
        .unwrap_or(TimeZone::UTC);

    laravel::now().with_time_zone(zone)
}

/// The last `days` calendar dates, oldest first, and the instant each one starts.
struct Window {
    dates: Vec<Date>,
    starts: Vec<Timestamp>,
}

impl Window {
    fn new(now: &ZonedDateTime, days: i64) -> laravel::Result<Self> {
        let first = now.date().minus((days - 1).days());
        let dates: Vec<Date> = (0..days).map(|offset| first.plus(offset.days())).collect();
        let starts = dates
            .iter()
            .map(|date| Ok(date.to_zoned_datetime(now.time_zone().clone())?.timestamp()))
            .collect::<laravel::Result<_>>()?;

        Ok(Self { dates, starts })
    }

    fn since(&self) -> Timestamp {
        self.starts[0]
    }

    /// The starts as a PostgreSQL array. `width_bucket` over it numbers a row's day from 1.
    fn bounds(&self) -> String {
        let starts: Vec<String> = self.starts.iter().map(ToString::to_string).collect();
        format!("{{{}}}", starts.join(","))
    }

    /// The dates with the row counted for each.
    fn each<T>(self, rows: impl IntoIterator<Item = (i32, T)>) -> impl Iterator<Item = (Date, Option<T>)> {
        let mut rows: HashMap<i32, T> = rows.into_iter().collect();
        self.dates
            .into_iter()
            .zip(1..)
            .map(move |(date, day)| (date, rows.remove(&day)))
    }
}

#[derive(Serialize)]
pub struct AuditDay {
    date: Date,
    total: i64,
    bad: i64,
}

#[derive(db::FromRow)]
struct AuditCount {
    day: i32,
    total: i64,
    bad: i64,
}

pub async fn audit_activity(team_id: u64, now: &ZonedDateTime) -> laravel::Result<Vec<AuditDay>> {
    let window = Window::new(now, RECENT_DAYS)?;
    let (since, bounds) = (window.since(), window.bounds());
    let team_id = signed(team_id);
    let counts = db::query!(
        "SELECT width_bucket(created_at, {bounds}::timestamp[]) AS day, COUNT(*) AS total,
            COUNT(*) FILTER (WHERE result IN ('failed', 'error', 'denied', 'rejected', 'forbidden', 'unauthorized')) AS bad
         FROM audit_logs
         WHERE team_id = {team_id} AND created_at >= {since}
         GROUP BY 1"
    )
    .select_as::<AuditCount>()
    .await?;

    Ok(window
        .each(counts.into_iter().map(|count| (count.day, count)))
        .map(|(date, count)| AuditDay {
            date,
            total: count.as_ref().map_or(0, |count| count.total),
            bad: count.map_or(0, |count| count.bad),
        })
        .collect())
}

/// One day of the overview's deploy chart. Queued and running deploys are not counted yet.
#[derive(Debug, Serialize)]
pub struct DeployDay {
    pub date: Date,
    pub succeeded: i64,
    /// Failed, and the last release was put back.
    pub went_back: i64,
    pub failed: i64,
}

#[derive(db::FromRow)]
struct DeployCount {
    day: i32,
    succeeded: i64,
    went_back: i64,
    failed: i64,
}

/// The deploys per day over the last [`RECENT_DAYS`], by the day they were started: of the whole team, or only
/// of a project or a server.
pub async fn deploys_per_day(
    team_id: u64,
    project_id: Option<u64>,
    server_id: Option<u64>,
    now: &ZonedDateTime,
) -> laravel::Result<Vec<DeployDay>> {
    let window = Window::new(now, RECENT_DAYS)?;
    let (since, bounds) = (window.since(), window.bounds());
    let team_id = signed(team_id);
    let (project, server) = (project_id.map(signed), server_id.map(signed));

    let counts = db::query!(
        "SELECT width_bucket(created_at, {bounds}::timestamp[]) AS day,
            COUNT(*) FILTER (WHERE status = 'succeeded') AS succeeded,
            COUNT(*) FILTER (WHERE status = 'rolled_back') AS went_back,
            COUNT(*) FILTER (WHERE status = 'failed') AS failed
        FROM deployments
        WHERE team_id = {team_id} AND created_at >= {since}
          AND ({project}::bigint IS NULL OR site_id IN (SELECT id FROM sites WHERE project_id = {project}))
          AND ({server}::bigint IS NULL OR site_id IN (SELECT id FROM sites WHERE server_id = {server}))
        GROUP BY 1"
    )
    .select_as::<DeployCount>()
    .await?;

    Ok(window
        .each(counts.into_iter().map(|count| (count.day, count)))
        .map(|(date, count)| DeployDay {
            date,
            succeeded: count.as_ref().map_or(0, |count| count.succeeded),
            went_back: count.as_ref().map_or(0, |count| count.went_back),
            failed: count.map_or(0, |count| count.failed),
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
    let dates = Window::new(&laravel::now(), UPTIME_DAYS)?.dates;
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
    day: i32,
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
pub async fn calls_per_day(team_id: u64, now: &ZonedDateTime) -> laravel::Result<CallsPerDay> {
    let window = Window::new(now, RECENT_DAYS)?;
    let (since, bounds) = (window.since(), window.bounds());
    let team_id = signed(team_id);

    let rows: Vec<CallCount> = db::query!(
        "SELECT meta->'call'->>'token_id' AS token_id, actor_name,
            width_bucket(created_at, {bounds}::timestamp[]) AS day, COUNT(*) AS calls
        FROM audit_logs
        WHERE team_id = {team_id} AND actor_type = 'agent' AND created_at >= {since}
            AND meta->'call'->>'grant_id' IS NULL
        GROUP BY 1, 2, 3"
    )
    .select_as()
    .await?;

    let mut counts: HashMap<(Caller, i32), i64> = HashMap::new();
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

    Ok(CallsPerDay {
        dates: window.dates,
        counts,
    })
}

/// The calls [`calls_per_day`] counted, read per token with [`CallsPerDay::for_token`].
pub struct CallsPerDay {
    dates: Vec<Date>,
    /// By caller and the day's number in `dates`, from 1.
    counts: HashMap<(Caller, i32), i64>,
}

impl CallsPerDay {
    /// The token's calls on each day. `by_name` says whether calls that carry only a name are the
    /// token's: true for the newest token of that name.
    pub fn for_token(&self, id: u64, name: &str, by_name: bool) -> Vec<CallDay> {
        self.dates
            .iter()
            .zip(1..)
            .map(|(&date, day)| {
                let calls = |caller| self.counts.get(&(caller, day)).copied().unwrap_or(0);
                let named = if by_name {
                    calls(Caller::Name(name.to_owned()))
                } else {
                    0
                };
                CallDay {
                    date,
                    count: calls(Caller::Id(id)) + named,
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
    use super::{Timestamp, Window, percent};

    #[test]
    fn windows_start_at_local_midnight_across_daylight_saving() -> laravel::Result<()> {
        for (clock, start, dates) in [
            (
                "2026-03-09T04:00:00Z",
                "2026-03-08T05:00:00Z",
                ["2026-03-08", "2026-03-09"],
            ),
            (
                "2026-11-02T05:00:00Z",
                "2026-11-01T04:00:00Z",
                ["2026-11-01", "2026-11-02"],
            ),
        ] {
            let now = clock.parse::<Timestamp>()?.in_tz("America/New_York")?;
            let window = Window::new(&now, 2)?;
            assert_eq!(window.since(), start.parse::<Timestamp>()?);
            assert_eq!(window.dates.iter().map(ToString::to_string).collect::<Vec<_>>(), dates);
        }
        Ok(())
    }

    #[test]
    fn percentages_round_to_two_decimals() {
        assert_eq!(percent(2, 3), 66.67);
        assert_eq!(percent(0, 5), 0.0);
        assert_eq!(percent(5, 5), 100.0);
    }
}
