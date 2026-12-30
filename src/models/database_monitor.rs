use laravel::model::{BelongsTo, model};
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::database_programs::CheckFailure;

use crate::models::Server;

/// Polls farther apart than this cannot establish a new outage or warning.
const GAP_MINUTES: i64 = 5;
/// Checks that fail for this long are worth a warning.
const WARN_MINUTES: i64 = 10;

fn recent(last: Timestamp, now: Timestamp) -> bool {
    last >= now.minus(GAP_MINUTES.minutes())
}

/// A database program that takes no connections or could not be checked. See
/// [`crate::actions::database_answers`].
#[model]
pub struct DatabaseMonitor {
    pub id: u64,
    pub server_id: u64,
    /// The key of a [`DatabaseKind`]. Read it with [`DatabaseMonitor::program`].
    pub kind: String,
    #[default]
    pub consecutive_failures: i32,
    /// When the current run of failed checks began. The outage has the start of all of it.
    pub failing_since: Timestamp,
    pub checked_at: Timestamp,
    /// Set after as many checks as for a site. Only from then on a page or a message says it. It stays while the
    /// program answers again and has not stayed well yet; `consecutive_failures` is 0 then.
    pub down_since: Option<Timestamp>,
    /// What systemd says about it: `running`, `restarting`, `failed` or `stopped`.
    pub unit_state: Option<String>,
    /// The run of checks that failed themselves. It outlives a silent check, and for ten minutes a good one too, so
    /// that a check that works now and then does not warn again and again.
    pub unchecked: Option<laravel::db::Json<MissedChecks>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

impl DatabaseMonitor {
    pub fn continues(&self, now: Timestamp) -> bool {
        recent(self.checked_at, now)
    }

    /// The last check failed itself, so it says nothing about the program.
    pub fn missed_last(&self) -> bool {
        self.unchecked.as_ref().is_some_and(|run| run.0.last >= self.checked_at)
    }

    /// Nothing but failed checks for ten minutes. Whether the program still is away, nobody knows by now.
    pub fn lost_sight(&self) -> bool {
        self.missed_last() && self.unchecked.as_ref().is_some_and(|run| run.0.blind())
    }

    /// Whether the message about this program speaks for its sites. Before that message only a last check that was
    /// silent does. One that failed itself says nothing about them.
    pub fn speaks_for_sites(&self) -> bool {
        match self.down_since {
            Some(_) => !self.lost_sight(),
            None => !self.missed_last(),
        }
    }

    pub fn program(&self) -> DatabaseKind {
        DatabaseKind::from_key(&self.kind).unwrap_or_default()
    }

    /// systemd says that it runs, so a start would do nothing.
    pub fn runs(&self) -> bool {
        self.unit_state.as_deref() == Some("running")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MissedChecks {
    since: Timestamp,
    /// Since when no other answer came in between, not even a silent one.
    alone: Timestamp,
    pub last: Timestamp,
    pub reason: CheckFailure,
    /// The team has the warning.
    pub told: bool,
    /// The program took a connection after `last`.
    answered: bool,
}

impl MissedChecks {
    /// `in_a_row`: the check before this one failed too.
    pub fn next(previous: Option<&Self>, in_a_row: bool, now: Timestamp, reason: CheckFailure) -> Self {
        // After hours without checks, a warning of before says nothing about now.
        let previous = previous.filter(|run| in_a_row || run.last >= now.minus(WARN_MINUTES.minutes()));
        let goes_on = previous.filter(|run| !run.answered && (run.reported() || recent(run.last, now)));
        Self {
            since: goes_on.map_or(now, |run| run.since),
            alone: goes_on.filter(|_| in_a_row).map_or(now, |run| run.alone),
            last: now,
            reason,
            told: previous.is_some_and(|run| run.told),
            answered: false,
        }
    }

    pub fn reported(&self) -> bool {
        self.last >= self.since.plus(WARN_MINUTES.minutes())
    }

    fn blind(&self) -> bool {
        self.last >= self.alone.plus(WARN_MINUTES.minutes())
    }

    /// Whether the team should hear it now. While it knows of an outage, only once Sokmo lost sight of it.
    pub fn to_tell(&self, down: bool) -> bool {
        !self.told && self.reported() && (!down || self.blind())
    }

    /// What stays of it when the program took a connection: that the team was told, for ten more minutes.
    pub fn after_answer(&self, now: Timestamp) -> Option<Self> {
        let stays = self.told && self.last > now.minus(WARN_MINUTES.minutes());
        stays.then(|| Self {
            answered: true,
            ..self.clone()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_minutes_of_failed_checks_are_needed_and_one_warning_is_enough() {
        let now = "2026-12-29T06:00:00Z".parse::<Timestamp>().unwrap();
        let mut previous = None;
        let mut warnings = Vec::new();
        for minute in 0_i64..=22 {
            let at = now.plus(minute.minutes());
            let check = MissedChecks::next(previous.as_ref(), true, at, CheckFailure::Missing);
            if check.reported() && !previous.as_ref().is_some_and(MissedChecks::reported) {
                warnings.push(minute);
            }
            previous = Some(check);
        }
        assert_eq!(warnings, [10]);
        let later = MissedChecks::next(previous.as_ref(), true, now.plus(1.hour()), CheckFailure::Interrupted);
        assert!(later.reported());
        let told = previous.map(|run| MissedChecks { told: true, ..run });
        let later = MissedChecks::next(told.as_ref(), false, now.plus(1.hour()), CheckFailure::Interrupted);
        assert!(!later.reported() && !later.told);
    }

    #[test]
    fn one_lost_poll_every_ten_minutes_still_warns_once() {
        let now = "2026-12-29T06:00:00Z".parse::<Timestamp>().unwrap();
        let mut previous = None;
        let mut warnings = Vec::new();
        for minute in (0_i64..60).filter(|minute| minute % 10 != 9) {
            let next = MissedChecks::next(
                previous.as_ref(),
                true,
                now.plus(minute.minutes()),
                CheckFailure::Failed,
            );
            if next.reported() && !previous.as_ref().is_some_and(MissedChecks::reported) {
                warnings.push(minute);
            }
            previous = Some(next);
        }
        assert_eq!(warnings, [10]);
    }

    #[test]
    fn a_gap_cannot_finish_a_run_of_failed_checks() {
        let now = "2026-12-29T06:00:00Z".parse::<Timestamp>().unwrap();
        let before = MissedChecks {
            last: now.plus(9.minutes()),
            ..MissedChecks::next(None, false, now, CheckFailure::Failed)
        };
        let after = MissedChecks::next(Some(&before), true, now.plus(15.minutes()), CheckFailure::Missing);
        assert!(!after.reported());
        assert_eq!(after.since, after.last);
    }
}
