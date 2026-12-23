use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::tz::{TimeZone, TimeZoneDatabase};
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};

use crate::models::{Site, StorageConnection, Team};

/// When a site's database is backed up and how long the backups stay. The row stays when the plan
/// is off.
#[model]
pub struct BackupPlan {
    pub id: u64,
    pub team_id: u64,
    pub site_id: u64,
    pub storage_connection_id: Option<u64>,
    pub every: BackupEvery,
    pub keep_days: i16,
    /// The time zone of the person who turned it on.
    pub time_zone: String,
    pub next_run_at: Option<Timestamp>,
    pub turned_on_at: Option<Timestamp>,
    pub turned_on_by: Option<String>,
    /// Since when no backup worked, counted from the end of a second try.
    pub failing_since: Option<Timestamp>,
    /// When the team last heard "Backup failed". Newer than `failing_since`: it knows.
    pub failed_told_at: Option<Timestamp>,
    /// When the team last heard "No good backup". Newer than the last good one: it knows.
    pub missing_told_at: Option<Timestamp>,
    pub recovered_told_at: Option<Timestamp>,
    /// When the newest backup is restored as a test.
    pub next_test_at: Option<Timestamp>,
    /// Since when no test passed, counted from the first that found a bad backup.
    pub test_failing_since: Option<Timestamp>,
    /// When the team last heard "Restore test failed". Newer than `test_failing_since`: it knows.
    pub test_failed_told_at: Option<Timestamp>,
    pub test_recovered_told_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub site: BelongsTo<Site>,
    #[belongs_to]
    pub storage_connection: BelongsTo<Option<StorageConnection>>,
}

/// The plan that a team's new sites get by themselves. No row: they get none.
#[model]
pub struct BackupDefault {
    pub id: u64,
    pub team_id: u64,
    pub storage_connection_id: Option<u64>,
    pub every: BackupEvery,
    pub keep_days: i16,
    pub time_zone: String,
    pub chosen_by: String,
    /// Sites that got a database after this are new.
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub storage_connection: BelongsTo<Option<StorageConnection>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BackupEvery {
    Off,
    #[default]
    Daily,
    SixHours,
}

impl BackupEvery {
    /// How often, as the end of a sentence.
    pub fn words(self) -> &'static str {
        match self {
            Self::Off => "never",
            Self::Daily => "every day",
            Self::SixHours => "every 6 hours",
        }
    }
}

/// How many days a backup can stay.
pub const KEEP_DAYS: [i16; 4] = [7, 14, 30, 90];
pub const KEEP_DAYS_DEFAULT: i16 = 14;

/// Runs start between 01:00 and 05:00.
const FIRST_HOUR: i8 = 1;
const WINDOW_MINUTES: u128 = 4 * 60;

impl BackupPlan {
    /// The first run after `after`. Each site has its own fixed minute, so a server's sites do not
    /// all start at once. The time is the one on the wall: a clock change does not move it. When
    /// the clock skips the time, the run is an hour later; when it comes twice, the first counts.
    pub fn next_run(
        every: BackupEvery,
        zone: &str,
        site: Uuid,
        after: Timestamp,
    ) -> laravel::Result<Option<Timestamp>> {
        let hours: &[i8] = match every {
            BackupEvery::Off => return Ok(None),
            BackupEvery::Daily => &[0],
            BackupEvery::SixHours => &[0, 6, 12, 18],
        };
        let zone = TimeZoneDatabase::bundled().get(zone).unwrap_or(TimeZone::UTC);
        // The end of a version 7 UUID is random.
        let offset = i8::try_from(site.as_u128() % WINDOW_MINUTES / 60)?;
        let minute = i8::try_from(site.as_u128() % WINDOW_MINUTES % 60)?;
        let mut day = after.to_zoned_datetime(zone.clone()).date();
        loop {
            for hour in hours {
                let at = day
                    .at(FIRST_HOUR + offset + hour, minute, 0, 0)
                    .to_zoned_datetime(zone.clone())?
                    .timestamp();
                if at > after {
                    return Ok(Some(at));
                }
            }
            day = day.plus(1.day());
        }
    }

    /// The site's weekly restore test: a fixed day and minute, two hours away from its nightly backup.
    pub fn next_test(zone: &str, site: Uuid, after: Timestamp) -> laravel::Result<Timestamp> {
        let weekday = i8::try_from(site.as_u128() / WINDOW_MINUTES % 7)?;
        Self::next_quiet(zone, site, after, |day| {
            day.weekday().to_monday_zero_offset() == weekday
        })
    }

    /// The same minute of the next night, for a test that has to run again.
    pub fn next_test_night(zone: &str, site: Uuid, after: Timestamp) -> laravel::Result<Timestamp> {
        Self::next_quiet(zone, site, after, |_| true)
    }

    fn next_quiet(zone: &str, site: Uuid, after: Timestamp, on: impl Fn(Date) -> bool) -> laravel::Result<Timestamp> {
        let zone = TimeZoneDatabase::bundled().get(zone).unwrap_or(TimeZone::UTC);
        let minutes = (site.as_u128() + WINDOW_MINUTES / 2) % WINDOW_MINUTES;
        let (hour, minute) = (i8::try_from(minutes / 60)?, i8::try_from(minutes % 60)?);
        let mut day = after.to_zoned_datetime(zone.clone()).date();
        loop {
            if on(day) {
                let at = day
                    .at(FIRST_HOUR + hour, minute, 0, 0)
                    .to_zoned_datetime(zone.clone())?
                    .timestamp();
                if at > after {
                    return Ok(at);
                }
            }
            day = day.plus(1.day());
        }
    }
}
