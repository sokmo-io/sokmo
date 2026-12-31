//! The weekly restore tests of a site, for its Backups tab.

use laravel::db;
use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::tz::{TimeZone, TimeZoneDatabase};
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;

use crate::actions::{restore_tests, restores};
use crate::models::{
    Backup, BackupEvery, BackupPlan, BackupRestore, RestoreHelp, RestorePurpose, RestoreStatus, RestoreStep, Server,
    Site, SitePolicy, User, newest_of,
};

const WEEKS: i64 = 8;
/// So long without a test is worth a line, also when nobody is to blame.
const OVERDUE_DAYS: i64 = 21;

/// The last restore that had every table, by the schedule or by a person.
#[derive(Serialize)]
pub struct Passed {
    at: Timestamp,
    backup_at: Timestamp,
    /// How long the server worked. `None` for a restore from before this was counted.
    seconds: Option<i32>,
    tables: Option<i32>,
    rows: Option<i64>,
}

/// A test that ended without passing.
#[derive(Serialize)]
pub struct Ended {
    status: RestoreStatus,
    at: Timestamp,
    backup_at: Timestamp,
    /// It was a test of the newest good backup. Else that one is not opened yet.
    of_last_good: bool,
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    help: Option<RestoreHelp>,
}

impl Ended {
    fn of(test: &BackupRestore, last_good: Option<&Backup>) -> Self {
        Self {
            of_last_good: last_good.is_some_and(|backup| test.backup_id == Some(backup.id)),
            status: test.status,
            at: test.finished_at.unwrap_or(test.updated_at),
            backup_at: test.backup_at,
            reason: test.error.clone(),
            help: test.help(),
        }
    }
}

/// A test that waits or runs.
#[derive(Serialize)]
pub struct Running {
    id: Uuid,
    /// The server has not got it yet.
    waiting: bool,
    step: Option<RestoreStep>,
    bytes: Option<i64>,
    backup_bytes: i64,
    /// Sokmo cannot ask the server now.
    note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeekState {
    Passed,
    Failed,
    Skipped,
    NotRun,
    /// Nothing was tested.
    None,
}

/// A calendar week where the schedule runs.
#[derive(Debug, Serialize)]
pub struct Week {
    /// Its Monday.
    from: Date,
    state: WeekState,
    /// When the test ended that decided the state.
    at: Option<Timestamp>,
    reason: Option<String>,
}

#[derive(Serialize)]
pub struct RestoreTests {
    pub(super) unknown_restore: bool,
    passed: Option<Passed>,
    /// The newest test, when it did not pass.
    last: Option<Ended>,
    /// The newest test that did not restore, until the copies open again. A later one that could not run
    /// does not clear it, and neither does an older copy that a person restored.
    failed: Option<Ended>,
    running: Option<Running>,
    next_at: Option<Timestamp>,
    /// Oldest first, from the week of the first test on.
    weeks: Vec<Week>,
    /// No backup was tested for three weeks. A test that failed is said on its own.
    overdue: bool,
    /// Why the server cannot test the newest backup.
    refused: Option<String>,
    #[serde(skip)]
    pub live: Option<(u64, i64)>,
}

impl RestoreTests {
    pub async fn load(
        site: &Site,
        server: &Server,
        newest: Option<&Backup>,
        plan: Option<&BackupPlan>,
    ) -> laravel::Result<Self> {
        let zone = plan
            .and_then(|plan| TimeZoneDatabase::bundled().get(&plan.time_zone).ok())
            .unwrap_or(TimeZone::UTC);
        let now = laravel::now();
        let monday = monday(now.timestamp(), &zone);
        let since = monday
            .minus(((WEEKS - 1) * 7).days())
            .to_zoned_datetime(zone.clone())?
            .timestamp();
        let of_site = || {
            let known = Backup::known().filter(BackupRestore::backup_id.eq(Backup::id));
            newest_of(BackupRestore::known(), BackupRestore::site_id, site.id)
                .filter(BackupRestore::backup_id.is_null() | db::exists(known))
        };
        // One that did not restore stands until the copies open again, however old it is.
        let failures =
            BackupRestore::status.eq(RestoreStatus::Failed) & BackupRestore::purpose.ne(RestorePurpose::Keep);
        let recent = of_site()
            .filter(BackupRestore::created_at.ge(since) | BackupRestore::finished_at.is_null() | failures)
            .filter(BackupRestore::purpose.ne(RestorePurpose::Keep) | BackupRestore::ready_at.is_not_null())
            .get()
            .await?;
        let passed = match recent.iter().find(|test| test.ready_at.is_some()) {
            Some(test) => Some(test.clone()),
            None => of_site().filter(BackupRestore::ready_at.is_not_null()).first().await?,
        };
        let passed_at = passed.as_ref().and_then(|test| test.ready_at);

        let tests = || recent.iter().filter(|test| test.purpose.is_test());
        let last = tests()
            .find(|test| test.finished_at.is_some() && test.status != RestoreStatus::Stopped)
            .filter(|test| test.ready_at.is_none() && test.finished_at > passed_at);
        let running = tests().find(|test| test.finished_at.is_none());

        let long_ago = now.minus(OVERDUE_DAYS.days()).timestamp();
        let failed = tests().find(|test| test.status == RestoreStatus::Failed);
        let failed_at = failed.and_then(|test| test.finished_at);
        let planned = plan.is_some_and(|plan| plan.every != BackupEvery::Off);
        let turned_on_at = plan.and_then(|plan| plan.turned_on_at);
        let waits_since = passed_at.max(failed_at).max(turned_on_at);
        let failed = match failed {
            Some(test) if !restore_tests::settled(test, plan, passed.as_ref()).await? => Some(Ended::of(test, newest)),
            _ => None,
        };

        Ok(Self {
            unknown_restore: BackupRestore::unknown_on(site).exists().await?,
            last: last.map(|test| Ended::of(test, newest)),
            failed,
            running: running.map(|test| Running {
                id: test.public_id,
                waiting: test.job_id.is_none(),
                step: test.log.last().and_then(|line| line.step),
                bytes: test.bytes,
                backup_bytes: test.backup_bytes,
                note: test.error.clone(),
            }),
            next_at: plan.and_then(|plan| plan.next_test_at),
            refused: match newest {
                Some(backup) => restore_tests::refused(server, backup).await?,
                None => None,
            },
            weeks: weeks(&recent, monday, &zone),
            live: restores::live(&recent),
            overdue: planned && waits_since.is_some_and(|at| at <= long_ago),
            passed: passed.zip(passed_at).map(|(test, at)| Passed {
                at,
                backup_at: test.backup_at,
                seconds: test.seconds,
                tables: test.tables,
                rows: test.rows,
            }),
        })
    }
}

fn monday(at: Timestamp, zone: &TimeZone) -> Date {
    let day = at.to_zoned_datetime(zone.clone()).date();
    day.minus(i64::from(day.weekday().to_monday_zero_offset()).days())
}

/// `tests` is newest first.
fn weeks(tests: &[BackupRestore], this_week: Date, zone: &TimeZone) -> Vec<Week> {
    let ended = |test: &BackupRestore| test.ready_at.or(test.finished_at);
    let mut weeks: Vec<Week> = (0..WEEKS)
        .rev()
        .map(|back| {
            let from = this_week.minus((back * 7).days());
            // An answer about the backup counts more than none, and the newest answer most.
            let decided = tests
                .iter()
                .filter_map(|test| {
                    let state = match test.status {
                        _ if test.ready_at.is_some() => WeekState::Passed,
                        RestoreStatus::Failed => WeekState::Failed,
                        RestoreStatus::Skipped => WeekState::Skipped,
                        RestoreStatus::NotRun => WeekState::NotRun,
                        _ => return None,
                    };
                    ended(test)
                        .filter(|at| monday(*at, zone) == from)
                        .map(|_| (state, test))
                })
                .min_by_key(|(state, _)| match state {
                    WeekState::Passed | WeekState::Failed => 0,
                    WeekState::Skipped => 1,
                    _ => 2,
                });
            Week {
                from,
                state: decided.map_or(WeekState::None, |(state, _)| state),
                at: decided.and_then(|(_, test)| ended(test)),
                reason: decided.and_then(|(state, test)| test.error.clone().filter(|_| state != WeekState::Passed)),
            }
        })
        .collect();
    let first = weeks.iter().position(|week| week.state != WeekState::None);
    weeks.drain(..first.unwrap_or(weeks.len()));
    weeks
}

/// Restores the site's newest backup beside its database, checks it and removes it again.
pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::deploy, &site).await?;
    Box::pin(restore_tests::start_now(&user, &site)).await?;
    inertia::flash(
        "started",
        format!(
            "Testing the newest backup of {}. The site itself is not touched.",
            site.name
        ),
    )?;

    Ok(Redirect::back())
}
