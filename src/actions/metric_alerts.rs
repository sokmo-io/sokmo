use laravel::db;
use laravel::model::update;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::{MetricAlert, Server, ServerMetric, ServerStatus};
use crate::notifications::{self, EventType};

// Allow a minute of jitter in the five-minute SSH polls.
const DISK_MINUTES: i64 = 4;
const BUSY_MINUTES: i64 = 9;
const GB: i64 = 1_000_000_000;

pub async fn observe(metric: &ServerMetric, disk_default: u8) -> laravel::Result<()> {
    db::transaction(async |_| {
        let Some(mut server) = Server::query().lock_for_update().find(metric.server_id).await? else {
            return Ok(());
        };
        if server.known_status() != ServerStatus::Ready {
            return Ok(());
        }

        let mut alerts = server.metric_alerts;
        let limits = alerts.limits(disk_default);
        let at = metric.captured_at;
        let cpu = metric.cpu_percent().map(|value| Reading::percent(value as u8));
        let memory = metric.mem_used_percent.map(|value| Reading::percent(value as u8));
        let disk = disk_reading(metric, limits.disk);
        for (alert, reading, limit, minutes, raised, recovered) in [
            (
                &mut alerts.cpu,
                cpu,
                limits.cpu,
                BUSY_MINUTES,
                EventType::CpuHigh,
                EventType::CpuRecovered,
            ),
            (
                &mut alerts.memory,
                memory,
                limits.memory,
                BUSY_MINUTES,
                EventType::MemoryHigh,
                EventType::MemoryRecovered,
            ),
            (
                &mut alerts.disk,
                disk,
                limits.disk,
                DISK_MINUTES,
                EventType::DiskLow,
                EventType::DiskRecovered,
            ),
        ] {
            if let Some(reading) = alert.transition(at, reading, limit, minutes) {
                let event = if alert.open { raised } else { recovered };
                let notice = notifications::metric_notice(&server, event, reading.used, limit, reading.disk);
                Box::pin(notifications::notify(notice)).await?;
            }
        }
        update!(server { metric_alerts: alerts }).await?;
        Ok(())
    })
    .await
}

#[derive(Clone, Copy)]
pub(super) struct Reading {
    used: u8,
    disk: Option<(&'static str, i64)>,
}

impl Reading {
    pub(super) fn percent(used: u8) -> Self {
        Self { used, disk: None }
    }

    fn high(self, limit: u8) -> bool {
        self.used >= limit || self.disk.is_some_and(|(_, free)| free < 2 * GB)
    }

    fn normal(self, limit: u8) -> bool {
        self.used <= limit.saturating_sub(5) && self.disk.is_none_or(|(_, free)| free >= 3 * GB)
    }
}

fn disk_reading(metric: &ServerMetric, limit: u8) -> Option<Reading> {
    let root = Reading {
        used: metric.root_used_percent? as u8,
        disk: Some(("/", metric.root_free_bytes?)),
    };
    if metric.home_same_fs? {
        return Some(root);
    }
    let home = Reading {
        used: metric.home_used_percent? as u8,
        disk: Some(("/home", metric.home_free_bytes?)),
    };
    // Both mounts must clear. Report the one keeping the incident open.
    [root, home]
        .into_iter()
        .max_by_key(|fs| (fs.high(limit), !fs.normal(limit), fs.used))
}

impl MetricAlert {
    pub(super) fn transition(
        &mut self,
        at: Timestamp,
        reading: Option<Reading>,
        limit: u8,
        minutes: i64,
    ) -> Option<Reading> {
        if limit == 0 || self.last.is_some_and(|last| last >= at) {
            return None;
        }
        let previous = self.last.replace(at);
        if self.open {
            let normal = reading.filter(|value| value.normal(limit))?;
            self.open = false;
            self.since = None;
            return Some(normal);
        }

        let Some(high) = reading.filter(|value| value.high(limit)) else {
            self.since = None;
            return None;
        };
        // A missed poll breaks evidence of sustained pressure, never an open incident.
        if previous.is_none_or(|last| at > last.plus(7.minutes())) {
            self.since = Some(at);
        }
        let since = self.since.get_or_insert(at);
        self.open = at >= since.plus(minutes.minutes());
        self.open.then_some(high)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MetricAlerts;

    #[test]
    fn pending_and_open_alerts_survive_reloads_and_ignore_old_samples() -> laravel::Result<()> {
        let start: Timestamp = "2026-12-22T12:00:00Z".parse()?;
        let mut alerts: MetricAlerts = serde_json::from_str("{}")?;
        let limit = alerts.limits(85).cpu;
        let mut transitions = Vec::new();
        for (minutes, value) in [
            (0, Some(99)),
            (5, None),
            (6, Some(99)),
            (11, Some(90)),
            (14, Some(98)),
            (15, Some(95)),
            (20, None),
            (25, Some(86)),
            (30, Some(92)),
            (29, Some(40)),
            (35, Some(85)),
            (40, Some(75)),
        ] {
            alerts = serde_json::from_str(&serde_json::to_string(&alerts)?)?;
            if alerts
                .cpu
                .transition(
                    start.plus(minutes.minutes()),
                    value.map(Reading::percent),
                    limit,
                    BUSY_MINUTES,
                )
                .is_some()
            {
                transitions.push((minutes, alerts.cpu.open));
            }
        }
        assert_eq!(transitions, [(15, true), (35, false)]);
        Ok(())
    }

    #[test]
    fn disk_needs_headroom_in_both_bytes_and_percent() -> laravel::Result<()> {
        let start: Timestamp = "2026-12-22T12:00:00Z".parse()?;
        let mut alert = MetricAlert::default();
        let mut transitions = Vec::new();
        for (minutes, used, free) in [
            (0, 60, GB),
            (10, 60, GB),
            (13, 60, GB),
            (14, 60, GB),
            (19, 60, 2 * GB),
            (24, 82, 3 * GB),
            (29, 80, 3 * GB),
        ] {
            let reading = Reading {
                used,
                disk: Some(("/", free)),
            };
            if alert
                .transition(start.plus(minutes.minutes()), Some(reading), 85, DISK_MINUTES)
                .is_some()
            {
                transitions.push((minutes, alert.open));
            }
        }
        assert_eq!(transitions, [(14, true), (29, false)]);
        Ok(())
    }
}
