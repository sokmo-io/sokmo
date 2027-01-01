//! What a channel wants to hear and when: how important a message must be, its quiet hours and the
//! time of its daily summary. All of it is about one channel, and every default is "as it was
//! before": everything, at once.

use laravel::prelude::*;
use laravel::time::civil::Time;
use laravel::time::tz::{TimeZone, TimeZoneDatabase};
use laravel::time::{Dates, Timestamp, ToSpan, ZonedDateTime};
use laravel::validation::InvalidInput;
use serde::{Deserialize, Serialize};

use crate::notifications::{Channel, EventType, Severity};

/// How important a message must be to reach a channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MinSeverity {
    #[default]
    All,
    Warning,
    Danger,
}

impl From<Severity> for MinSeverity {
    fn from(severity: Severity) -> Self {
        match severity {
            Severity::Info | Severity::Success => Self::All,
            Severity::Warning => Self::Warning,
            Severity::Danger => Self::Danger,
        }
    }
}

impl MinSeverity {
    /// The level of a message. Good news counts as much as the alert it ends, so a channel that
    /// heard about a problem always hears that it is over.
    pub fn of(event: EventType, severity: Severity) -> Self {
        match event {
            EventType::SiteRecovered
            | EventType::ServerRecovered
            | EventType::DatabaseRecovered
            | EventType::BackupFailed
            | EventType::BackupMissing
            | EventType::RestoreTestFailed => Self::Danger,
            EventType::AgentRecovered
            | EventType::CpuRecovered
            | EventType::MemoryRecovered
            | EventType::DiskRecovered
            | EventType::SchedulerStopped
            | EventType::RedisFull
            | EventType::CertificateEndsSoon => Self::Warning,
            _ => Self::from(severity),
        }
    }

    /// The highest level an event can have, so the page can say which events never arrive.
    pub fn highest_of(event: EventType) -> Self {
        match event {
            EventType::DeploySucceeded | EventType::ProvisionSucceeded => Self::All,
            EventType::CpuHigh | EventType::MemoryHigh | EventType::DiskLow => Self::Warning,
            EventType::AgentRecovered
            | EventType::CpuRecovered
            | EventType::MemoryRecovered
            | EventType::DiskRecovered
            | EventType::SchedulerStopped
            | EventType::RedisFull
            | EventType::CertificateEndsSoon => Self::Warning,
            _ => Self::Danger,
        }
    }
}

/// The settings of the channel form that say what the channel hears and when.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelRules {
    pub min_severity: MinSeverity,
    pub time_zone: String,
    pub quiet_from: Option<Time>,
    pub quiet_until: Option<Time>,
    pub quiet_holds_down: bool,
    pub digest_at: Option<Time>,
    pub escalate_after: Option<i16>,
}

impl Default for ChannelRules {
    fn default() -> Self {
        Self {
            min_severity: MinSeverity::All,
            time_zone: "UTC".to_owned(),
            quiet_from: None,
            quiet_until: None,
            quiet_holds_down: false,
            digest_at: None,
            escalate_after: None,
        }
    }
}

impl ChannelRules {
    pub fn of(channel: &Channel) -> Self {
        Self {
            min_severity: channel.min_severity,
            time_zone: channel.time_zone.clone(),
            quiet_from: channel.quiet_from,
            quiet_until: channel.quiet_until,
            quiet_holds_down: channel.quiet_holds_down,
            digest_at: channel.digest_at,
            escalate_after: channel.escalate_after,
        }
    }

    /// What the rules of single fields cannot see.
    pub fn check(&self, events: &[EventType]) -> Result<(), InvalidInput> {
        let mut errors = InvalidInput::new();
        match (self.quiet_from, self.quiet_until) {
            (Some(_), None) => {
                errors.add("quiet_until", "Pick when the quiet hours end.");
            }
            (None, Some(_)) => {
                errors.add("quiet_from", "Pick when the quiet hours start.");
            }
            (Some(from), Some(until)) if from == until => {
                errors.add("quiet_until", "Pick an end that differs from the start.");
            }
            _ => {}
        }
        if events.is_empty() && self.digest_at.is_none() && self.escalate_after.is_none() {
            errors.add(
                "events",
                "Pick at least one event, or turn on the daily summary or the second alert.",
            );
        }
        if errors.is_empty() { Ok(()) } else { Err(errors) }
    }

    /// When the first summary after `now` is due.
    pub fn next_digest(&self, now: &ZonedDateTime) -> laravel::Result<Option<Timestamp>> {
        self.digest_at
            .map(|at| next_at(at, &now.with_time_zone(zone(&self.time_zone))))
            .transpose()
    }
}

impl EventType {
    /// Whether a message about this event may wait for the end of the quiet hours.
    fn may_wait(self, holds_down: bool) -> bool {
        match self {
            Self::Test | Self::DailyDigest | Self::QuietHours => false,
            Self::SiteDown
            | Self::SiteRecovered
            | Self::ServerDown
            | Self::ServerRecovered
            | Self::DatabaseDown
            | Self::DatabaseRecovered
            | Self::PanelSecurity
            | Self::StillDown => holds_down,
            _ => true,
        }
    }
}

impl Channel {
    /// Zones come from the data built into the panel, like those of the charts.
    pub fn zone(&self) -> TimeZone {
        zone(&self.time_zone)
    }

    /// Whether a message about `event` waits at `now`.
    pub fn holds(&self, event: EventType, now: Timestamp) -> bool {
        event.may_wait(self.quiet_holds_down) && self.is_quiet(now)
    }

    fn is_quiet(&self, now: Timestamp) -> bool {
        let (Some(from), Some(until)) = (self.quiet_from, self.quiet_until) else {
            return false;
        };
        is_quiet(from, until, &now.to_zoned_datetime(self.zone()))
    }
}

fn zone(name: &str) -> TimeZone {
    TimeZoneDatabase::bundled().get(name).unwrap_or(TimeZone::UTC)
}

/// Whether `now` lies in quiet hours that begin at `from` and end at the next `until`. Both ends are
/// real instants: a time that summer time skips comes an hour later, and one that happens twice
/// counts the first time.
fn is_quiet(from: Time, until: Time, now: &ZonedDateTime) -> bool {
    // The night that began yesterday may still last.
    [now.date().minus(1.day()), now.date()].into_iter().any(|day| {
        let last_day = if until <= from { day.plus(1.day()) } else { day };
        let at = |date: laravel::time::civil::Date, time: Time| {
            date.to_datetime(time).to_zoned_datetime(now.time_zone().clone())
        };
        match (at(day, from), at(last_day, until)) {
            (Ok(start), Ok(end)) => start <= *now && *now < end,
            _ => false,
        }
    })
}

/// The first `at` o'clock after `now` in the zone of `now`.
fn next_at(at: Time, now: &ZonedDateTime) -> laravel::Result<Timestamp> {
    let mut day = now.date();
    loop {
        let next = day.to_datetime(at).to_zoned_datetime(now.time_zone().clone())?;
        if next > *now {
            return Ok(next.timestamp());
        }
        day = day.plus(1.day());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certificate_ends_soon_reaches_warning_channels_both_ways() {
        let event = EventType::SUBSCRIBABLE
            .into_iter()
            .find(|event| event.label() == "Certificate ends soon")
            .expect("the team can choose Certificate ends soon");
        assert!(event.is_default());
        assert_eq!(MinSeverity::highest_of(event), MinSeverity::Warning);
        assert_eq!(MinSeverity::of(event, Severity::Success), MinSeverity::Warning);
    }

    fn quiet(from: &str, until: &str, zone_name: &str, now: &str) -> bool {
        let now: Timestamp = now.parse().unwrap();
        is_quiet(
            from.parse().unwrap(),
            until.parse().unwrap(),
            &now.to_zoned_datetime(zone(zone_name)),
        )
    }

    #[test]
    fn quiet_hours_cross_midnight_and_end_on_the_minute() {
        for (now, expected) in [
            ("2026-12-22T21:59:59Z", false),
            ("2026-12-22T22:00:00Z", true),
            ("2026-12-23T00:00:00Z", true),
            ("2026-12-23T06:59:59Z", true),
            ("2026-12-23T07:00:00Z", false),
        ] {
            assert_eq!(quiet("22:00", "07:00", "UTC", now), expected, "{now}");
        }
        assert!(quiet("12:00", "13:00", "UTC", "2026-12-22T12:30:00Z"));
        assert!(!quiet("12:00", "13:00", "UTC", "2026-12-22T22:30:00Z"));
        assert!(quiet("20:00", "00:00", "UTC", "2026-12-22T23:59:59Z"));
        assert!(!quiet("20:00", "00:00", "UTC", "2026-12-23T00:00:00Z"));
    }

    #[test]
    fn quiet_hours_follow_the_channels_zone() {
        // 22:00 in Kuala Lumpur is 14:00 UTC.
        assert!(quiet("22:00", "07:00", "Asia/Kuala_Lumpur", "2026-12-22T14:00:00Z"));
        assert!(!quiet("22:00", "07:00", "Asia/Kuala_Lumpur", "2026-12-22T23:00:00Z"));
        assert!(!quiet("22:00", "07:00", "UTC", "2026-12-22T14:00:00Z"));
    }

    #[test]
    fn quiet_hours_survive_summer_time() {
        let berlin = |from, until, now| quiet(from, until, "Europe/Berlin", now);
        // 29 March 2026: 02:00 becomes 03:00. The night is an hour shorter and still ends at 07:00.
        assert!(berlin("22:00", "07:00", "2026-03-29T04:59:59Z"));
        assert!(!berlin("22:00", "07:00", "2026-03-29T05:00:00Z"));
        // 02:30 does not exist, so the quiet hours end at 03:30 (01:30 UTC).
        assert!(berlin("22:00", "02:30", "2026-03-29T01:29:59Z"));
        assert!(!berlin("22:00", "02:30", "2026-03-29T01:30:00Z"));
        // 25 October 2026: 03:00 becomes 02:00. 02:30 comes twice and the first one ends them.
        assert!(berlin("22:00", "02:30", "2026-10-25T00:29:59Z"));
        assert!(!berlin("22:00", "02:30", "2026-10-25T00:30:00Z"));
        assert!(!berlin("22:00", "02:30", "2026-10-25T01:15:00Z"));
        // Quiet hours that begin in the hour that repeats begin once.
        assert!(berlin("02:30", "06:00", "2026-10-25T01:15:00Z"));
    }

    #[test]
    fn the_summary_comes_once_a_day_across_summer_time() {
        let next = |now: &str| {
            let now: Timestamp = now.parse().unwrap();
            next_at("02:30".parse().unwrap(), &now.to_zoned_datetime(zone("Europe/Berlin")))
                .unwrap()
                .to_string()
        };
        assert_eq!(next("2026-03-28T01:30:00Z"), "2026-03-29T01:30:00Z");
        assert_eq!(next("2026-03-29T01:30:00Z"), "2026-03-30T00:30:00Z");
        assert_eq!(next("2026-10-24T00:30:00Z"), "2026-10-25T00:30:00Z");
        assert_eq!(next("2026-10-25T00:30:00Z"), "2026-10-26T01:30:00Z");
    }
}
