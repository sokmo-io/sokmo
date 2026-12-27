//! What a server measures about itself.

use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::models::{METRICS_KEPT_DAYS, ServerMetric};

/// How old a snapshot may be for the server cards to show it: three missed runs.
pub const METRICS_FRESH_SECONDS: i64 = 20 * 60;

/// The server page's metrics: the latest snapshot and the last 24 hours.
#[derive(Serialize)]
pub struct ServerMetrics {
    pub latest: MetricsSnapshot,
    /// Oldest first, one point per snapshot (every 5 minutes).
    pub series: Vec<MetricsPoint>,
    /// When the series ends, which is later than its last point while the server does not answer.
    pub at: Timestamp,
    /// The oldest snapshot that is kept.
    pub since: Timestamp,
}

/// The snapshots of the days that are kept, by the hour.
#[derive(Serialize)]
pub struct MetricsWeek {
    pub from: Timestamp,
    pub at: Timestamp,
    pub since: Option<Timestamp>,
    /// One entry for each hour from `from` to now. `null` when there is no snapshot of it.
    pub hours: Vec<Option<MetricsHour>>,
}

/// The average and the highest value of an hour.
#[derive(Serialize)]
pub struct MetricsHour {
    pub cpu_percent: Option<(f64, f64)>,
    pub load_1m: Option<(f64, f64)>,
    pub disk_used_percent: Option<(f64, f64)>,
    pub mem_used_percent: Option<(f64, f64)>,
}

/// One snapshot. A value is `null` when its script failed (see `errors`); the update counts are
/// also `null` when the server could not tell.
#[derive(Serialize)]
pub struct MetricsSnapshot {
    pub captured_at: Timestamp,
    pub cpu_percent: Option<f32>,
    pub disk_used_percent: Option<i16>,
    pub root_total_bytes: Option<i64>,
    pub root_used_bytes: Option<i64>,
    pub root_free_bytes: Option<i64>,
    pub root_used_percent: Option<i16>,
    pub root_inodes_used_percent: Option<i16>,
    pub home_same_fs: Option<bool>,
    pub home_total_bytes: Option<i64>,
    pub home_used_bytes: Option<i64>,
    pub home_free_bytes: Option<i64>,
    pub home_used_percent: Option<i16>,
    pub home_inodes_used_percent: Option<i16>,
    pub mem_total_bytes: Option<i64>,
    pub mem_used_bytes: Option<i64>,
    pub mem_available_bytes: Option<i64>,
    pub mem_used_percent: Option<i16>,
    pub swap_total_bytes: Option<i64>,
    pub swap_used_bytes: Option<i64>,
    pub swap_used_percent: Option<i16>,
    pub load_1m: Option<f64>,
    pub load_5m: Option<f64>,
    pub load_15m: Option<f64>,
    pub cpus: Option<i32>,
    pub reboot_required: Option<bool>,
    /// The packages that asked for the reboot.
    pub reboot_required_packages: Vec<String>,
    pub kernel_running: Option<String>,
    pub updates_pending: Option<i32>,
    pub security_updates_pending: Option<i32>,
    pub services_need_restart: Option<i32>,
    pub uptime_seconds: Option<i64>,
    /// One line per script that failed, such as `memory.sh: exit status 1: [err] ...`.
    pub errors: Vec<String>,
}

/// Of the last reading, what every tab of a server says.
#[derive(Serialize)]
pub struct ServerReading {
    pub at: Timestamp,
    pub cpu_percent: Option<f32>,
    pub mem_used_percent: Option<i16>,
    pub disk_used_percent: Option<i16>,
    pub reboot_required: Option<bool>,
    pub services_need_restart: Option<i32>,
    pub uptime_seconds: Option<i64>,
}

impl From<&MetricsSnapshot> for ServerReading {
    fn from(latest: &MetricsSnapshot) -> Self {
        Self {
            at: latest.captured_at,
            cpu_percent: latest.cpu_percent,
            mem_used_percent: latest.mem_used_percent,
            disk_used_percent: latest.disk_used_percent,
            reboot_required: latest.reboot_required,
            services_need_restart: latest.services_need_restart,
            uptime_seconds: latest.uptime_seconds,
        }
    }
}

#[derive(Serialize)]
pub struct MetricsPoint {
    pub captured_at: Timestamp,
    pub cpu_percent: Option<f32>,
    pub load_1m: Option<f64>,
    pub disk_used_percent: Option<i16>,
    pub mem_used_percent: Option<i16>,
    pub swap_used_percent: Option<i16>,
}

impl MetricsSnapshot {
    pub async fn latest(server_id: u64) -> laravel::Result<Option<Self>> {
        Ok(ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server_id))
            .order_by(ServerMetric::captured_at.desc())
            .order_by(ServerMetric::id.desc())
            .first()
            .await?
            .map(Self::from))
    }
}

impl ServerMetrics {
    /// The last 24 hours up to `latest`. One that is saved while the page loads waits for the next answer.
    pub async fn with(latest: MetricsSnapshot, server_id: u64) -> laravel::Result<Self> {
        let at = laravel::now().timestamp();
        let oldest = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server_id))
            .order_by(ServerMetric::captured_at)
            .value(ServerMetric::captured_at)
            .await?;
        let since = at.minus(24.hours());
        let series = ServerMetric::query()
            .filter(
                ServerMetric::server_id.eq(server_id)
                    & ServerMetric::captured_at.ge(since)
                    & ServerMetric::captured_at.le(latest.captured_at),
            )
            .order_by(ServerMetric::captured_at)
            .order_by(ServerMetric::id)
            .get()
            .await?
            .iter()
            .map(MetricsPoint::from)
            .collect();

        Ok(Self {
            since: oldest.unwrap_or(latest.captured_at),
            latest,
            series,
            at,
        })
    }
}

impl MetricsWeek {
    pub async fn load(server_id: u64) -> laravel::Result<Self> {
        const HOUR: i64 = 3600;
        let at = laravel::now().timestamp();
        let hours = METRICS_KEPT_DAYS * 24;
        let start = (at.as_second().div_euclid(HOUR) - hours + 1) * HOUR;
        let from = Timestamp::from_second(start)?;
        let points: Vec<MetricsPoint> = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server_id) & ServerMetric::captured_at.ge(from))
            .order_by(ServerMetric::captured_at)
            .get()
            .await?
            .iter()
            .map(MetricsPoint::from)
            .collect();

        let hour = |point: &MetricsPoint| (point.captured_at.as_second() - start) / HOUR;
        Ok(Self {
            from,
            at,
            since: points.first().map(|point| point.captured_at),
            hours: (0..hours)
                .map(|place| {
                    let first = points.partition_point(|point| hour(point) < place);
                    let after = points.partition_point(|point| hour(point) <= place);
                    (first < after).then(|| MetricsHour::of(&points[first..after]))
                })
                .collect(),
        })
    }
}

impl MetricsHour {
    fn of(points: &[MetricsPoint]) -> Self {
        fn sum_up(values: impl Iterator<Item = Option<f64>>) -> Option<(f64, f64)> {
            let values: Vec<f64> = values.flatten().collect();
            let highest = values.iter().copied().reduce(f64::max)?;
            let average = values.iter().sum::<f64>() / values.len() as f64;
            Some(((average * 100.0).round() / 100.0, highest))
        }

        Self {
            cpu_percent: sum_up(points.iter().map(|point| point.cpu_percent.map(f64::from))),
            load_1m: sum_up(points.iter().map(|point| point.load_1m)),
            disk_used_percent: sum_up(points.iter().map(|point| point.disk_used_percent.map(f64::from))),
            mem_used_percent: sum_up(points.iter().map(|point| point.mem_used_percent.map(f64::from))),
        }
    }
}

impl From<&ServerMetric> for MetricsPoint {
    fn from(metric: &ServerMetric) -> Self {
        Self {
            captured_at: metric.captured_at,
            cpu_percent: metric.cpu_percent(),
            load_1m: metric.load_1m,
            disk_used_percent: metric.disk_used_percent(),
            mem_used_percent: metric.mem_used_percent,
            swap_used_percent: metric.swap_used_percent,
        }
    }
}

impl From<ServerMetric> for MetricsSnapshot {
    fn from(metric: ServerMetric) -> Self {
        let list = |text: Option<String>, separator: char| -> Vec<String> {
            text.map(|text| {
                text.split(separator)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
        };

        Self {
            captured_at: metric.captured_at,
            cpu_percent: metric.cpu_percent(),
            disk_used_percent: metric.disk_used_percent(),
            root_total_bytes: metric.root_total_bytes,
            root_used_bytes: metric.root_used_bytes,
            root_free_bytes: metric.root_free_bytes,
            root_used_percent: metric.root_used_percent,
            root_inodes_used_percent: metric.root_inodes_used_percent,
            home_same_fs: metric.home_same_fs,
            home_total_bytes: metric.home_total_bytes,
            home_used_bytes: metric.home_used_bytes,
            home_free_bytes: metric.home_free_bytes,
            home_used_percent: metric.home_used_percent,
            home_inodes_used_percent: metric.home_inodes_used_percent,
            mem_total_bytes: metric.mem_total_bytes,
            mem_used_bytes: metric.mem_used_bytes,
            mem_available_bytes: metric.mem_available_bytes,
            mem_used_percent: metric.mem_used_percent,
            swap_total_bytes: metric.swap_total_bytes,
            swap_used_bytes: metric.swap_used_bytes,
            swap_used_percent: metric.swap_used_percent,
            load_1m: metric.load_1m,
            load_5m: metric.load_5m,
            load_15m: metric.load_15m,
            cpus: metric.cpus,
            reboot_required: metric.reboot_required,
            reboot_required_packages: list(metric.reboot_required_packages, ','),
            kernel_running: metric.kernel_running,
            updates_pending: metric.updates_pending,
            security_updates_pending: metric.security_updates_pending,
            services_need_restart: metric.services_need_restart,
            uptime_seconds: metric.uptime_seconds,
            errors: list(metric.errors, '\n'),
        }
    }
}
