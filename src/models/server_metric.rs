use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Server;

/// How long snapshots are kept.
pub const METRICS_KEPT_DAYS: i64 = 7;

/// One run of the health scripts in `ops/provision/health` on a server. A column is `None` when
/// its script failed (see `errors`), and the update counts are also `None` when the server could
/// not tell (the script printed `-1`).
#[model]
pub struct ServerMetric {
    pub id: u64,
    pub server_id: u64,
    pub captured_at: Timestamp,

    pub root_total_bytes: Option<i64>,
    pub root_used_bytes: Option<i64>,
    pub root_free_bytes: Option<i64>,
    pub root_used_percent: Option<i16>,
    pub root_inodes_used_percent: Option<i16>,
    pub home_total_bytes: Option<i64>,
    pub home_used_bytes: Option<i64>,
    pub home_free_bytes: Option<i64>,
    pub home_used_percent: Option<i16>,
    pub home_inodes_used_percent: Option<i16>,
    pub home_same_fs: Option<bool>,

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
    pub reboot_required_packages: Option<String>,
    pub kernel_running: Option<String>,
    pub updates_pending: Option<i32>,
    pub security_updates_pending: Option<i32>,
    pub services_need_restart: Option<i32>,
    pub uptime_seconds: Option<i64>,

    pub errors: Option<String>,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

impl ServerMetric {
    /// The 1-minute load as a share of the CPUs, 0 to 100: a load of 2.0 on 4 CPUs is 50.
    pub fn cpu_percent(&self) -> Option<f32> {
        let (load, cpus) = (self.load_1m?, self.cpus?);
        if cpus <= 0 {
            return None;
        }

        Some((load / f64::from(cpus) * 100.0).clamp(0.0, 100.0).round() as f32)
    }

    /// The fuller of `/` and `/home`.
    pub fn disk_used_percent(&self) -> Option<i16> {
        match (self.root_used_percent, self.home_used_percent) {
            (Some(root), Some(home)) => Some(root.max(home)),
            (root, home) => root.or(home),
        }
    }

    /// Free bytes of the disk that [`Self::disk_used_percent`] describes.
    pub fn disk_free_bytes(&self) -> Option<i64> {
        if self.home_used_percent > self.root_used_percent {
            self.home_free_bytes
        } else {
            self.root_free_bytes
        }
    }

    /// Used and total bytes of the disk that [`Self::disk_used_percent`] describes.
    pub fn disk_bytes(&self) -> Option<(i64, i64)> {
        if self.home_used_percent > self.root_used_percent {
            self.home_used_bytes.zip(self.home_total_bytes)
        } else {
            self.root_used_bytes.zip(self.root_total_bytes)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, laravel::db::Json)]
#[serde(default)]
pub struct MetricAlerts {
    pub(crate) cpu: MetricAlert,
    pub(crate) memory: MetricAlert,
    pub(crate) disk: MetricAlert,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(crate) struct MetricAlert {
    // None inherits the panel default. Zero explicitly turns the alert off.
    limit: Option<u8>,
    pub last: Option<Timestamp>,
    pub since: Option<Timestamp>,
    pub open: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct MetricLimits {
    pub cpu: u8,
    pub memory: u8,
    pub disk: u8,
}

impl MetricAlerts {
    pub fn limits(&self, disk_default: u8) -> MetricLimits {
        MetricLimits {
            cpu: self.cpu.limit.unwrap_or(90),
            memory: self.memory.limit.unwrap_or(90),
            disk: self.disk.limit.unwrap_or(disk_default.clamp(1, 100)),
        }
    }

    pub fn configure(&mut self, limits: MetricLimits, disk_default: u8, now: Timestamp) {
        let old = self.limits(disk_default);
        for (alert, before, after) in [
            (&mut self.cpu, old.cpu, limits.cpu),
            (&mut self.memory, old.memory, limits.memory),
            (&mut self.disk, old.disk, limits.disk),
        ] {
            if before != after {
                *alert = MetricAlert {
                    limit: Some(after),
                    last: Some(now),
                    ..Default::default()
                };
            }
        }
    }

    pub fn open(&self) -> Vec<&'static str> {
        [(self.cpu, "CPU load"), (self.memory, "Memory"), (self.disk, "Disk")]
            .into_iter()
            .filter_map(|(alert, label)| alert.open.then_some(label))
            .collect()
    }
}
