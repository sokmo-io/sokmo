//! Response structs shared by several pages. Pages get these, never whole models.

use laravel::str::Uuid;
use std::collections::HashMap;
use std::net::IpAddr;

use laravel::db::{self, Builder, col};
use laravel::model::IntoEager;
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sokmo_engine::copies::AgreedCopy;
use sokmo_engine::database::DatabaseKind;
use sokmo_mcp::ToolName;

use crate::actions::database_copies::{self, Others};
use crate::actions::diary_reasons::hide_secrets;
use crate::actions::health::Unchecked;
use crate::actions::site_protection;
use crate::actions::updates::{self, UpdatesNote};
use crate::http::handlers::{
    agents, deployments, github_settings, notification_settings, servers, sites, status_pages, storage_connections,
};
use crate::http::server_marks::ServerMarks;
use crate::models::{
    ActorType, AuditLog, Backup, BackupEvery, BackupPart, BackupRestore, BackupStatus, BackupTrigger, BuildsOn,
    ConnectToken, Deployment, DeploymentStatus, Droplet, DropletState, GitHubApp, HealthCheck, METRICS_KEPT_DAYS,
    OUT_OF_REACH, Project, ProtectionMode, Provider, RestoreLine, RestoreStatus, Runtime, Server, ServerMetric,
    ServerRole, ServerStatus, SetupStatus, Site, SiteStatus, TeamRole, VisitorAnswer, VisitorQuestion, short_sha,
};
use crate::services::remote::Remote;
use crate::support::counted;

/// What the page says instead of offering a restore.
fn restore_by_hand(program: DatabaseKind) -> Option<&'static str> {
    match program {
        DatabaseKind::Postgresql => None,
        DatabaseKind::Mysql => Some("Sokmo cannot restore a backup of MySQL yet. Download it and restore it by hand."),
        DatabaseKind::Mariadb => {
            Some("Sokmo cannot restore a backup of MariaDB yet. Download it and restore it by hand.")
        }
    }
}

/// A backup in a list. It says where the file is, because a person may need it without the panel.
#[derive(Serialize)]
pub struct BackupRow {
    pub id: Uuid,
    /// The site's page, while the site exists.
    pub site_id: Option<Uuid>,
    pub site_name: String,
    pub domain: String,
    pub database: String,
    pub status: BackupStatus,
    pub error: Option<String>,
    pub actor: String,
    pub bytes: Option<i64>,
    pub postgres_version: Option<i16>,
    pub program: DatabaseKind,
    /// The version of MySQL that made it, such as `9.7.4`.
    pub release: Option<String>,
    /// Tables that may be a mix of before and after, because MySQL cannot hold them still.
    pub unsteady: Vec<String>,
    /// Why Sokmo cannot restore it.
    pub restore_off: Option<&'static str>,
    pub storage: Option<String>,
    pub bucket: Option<String>,
    pub object_key: Option<String>,
    pub file_name: String,
    pub trigger: BackupTrigger,
    /// The first one since the schedule was turned on, or a try for it.
    pub first: bool,
    /// The server read and sent everything, and storage puts it together.
    pub sent: bool,
    /// 2 for the second try.
    pub attempt: i16,
    /// Why the first one failed. Only on a second try.
    pub first_try: Option<FirstTryRow>,
    /// How often in a row a deploy stopped it.
    pub deploy_stops: i16,
    pub start_after: Option<Timestamp>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    /// When it was last restored, into a database that then had every table.
    pub tested_at: Option<Timestamp>,
    pub tested_tables: Option<i32>,
    pub tested_rows: Option<i64>,
    /// Where a failed one stopped, when its reason tells.
    pub stopped_at: Option<BackupPart>,
    /// About how much disk a restore needs. Only on the site's own page.
    pub room_needed: Option<i64>,
}

#[derive(Serialize)]
pub struct FirstTryRow {
    pub error: Option<String>,
    pub stopped_at: Option<BackupPart>,
}

impl BackupRow {
    /// Needs the site and the storage connection of each.
    pub async fn list(backups: &[Backup]) -> laravel::Result<Vec<Self>> {
        let tested: Vec<u64> = backups
            .iter()
            .filter(|backup| backup.restore_tested_at.is_some())
            .map(|backup| backup.id)
            .collect();
        let mut counts = HashMap::new();
        if !tested.is_empty() {
            let restores = BackupRestore::query()
                .filter(BackupRestore::backup_id.is_in(tested) & BackupRestore::tables.is_not_null())
                .order_by(BackupRestore::id)
                .get()
                .await?;
            for restore in restores {
                counts.insert(restore.backup_id, (restore.tables, restore.rows));
            }
        }
        Ok(backups
            .iter()
            .map(|backup| {
                let (tables, rows) = counts.get(&Some(backup.id)).copied().unwrap_or_default();
                Self {
                    tested_tables: tables,
                    tested_rows: rows,
                    ..Self::of(backup)
                }
            })
            .collect())
    }

    fn of(backup: &Backup) -> Self {
        let storage = backup.storage_connection.as_ref();
        Self {
            id: backup.public_id,
            site_id: backup.site.as_ref().map(|site| site.public_id),
            site_name: backup.site_name.clone(),
            domain: backup.domain.clone(),
            database: backup.database_name.clone(),
            status: backup.status,
            error: backup.error.clone(),
            actor: backup.actor.clone(),
            bytes: backup.bytes,
            postgres_version: backup.postgres_version,
            program: backup.program(),
            release: backup.database_release.clone(),
            unsteady: backup.unsteady_tables.0.clone(),
            restore_off: restore_by_hand(backup.program()),
            storage: storage.map(|storage| storage.name.clone()),
            bucket: storage.map(|storage| storage.bucket.clone()),
            object_key: backup.object_key.clone(),
            file_name: backup.file_name(),
            trigger: backup.trigger,
            first: backup.first,
            sent: backup.job_ended_at.is_some(),
            attempt: backup.attempt,
            first_try: backup.first_try.as_ref().map(|first_try| FirstTryRow {
                error: first_try.0.error.clone(),
                stopped_at: first_try.0.stopped_at,
            }),
            deploy_stops: backup.deploy_stops,
            start_after: backup.start_after,
            created_at: backup.created_at,
            started_at: backup.started_at,
            finished_at: backup.finished_at,
            tested_at: backup.restore_tested_at,
            tested_tables: None,
            tested_rows: None,
            stopped_at: BackupPart::reached(backup),
            room_needed: None,
        }
    }
}

/// Where a restore stands, for the site's Backups tab.
#[derive(Serialize)]
pub struct RestoreState {
    pub id: Uuid,
    pub status: RestoreStatus,
    pub actor: String,
    pub backup_id: Option<Uuid>,
    pub backup_at: Timestamp,
    pub backup_bytes: i64,
    pub database: String,
    pub restored_name: String,
    /// The site's own database, while it uses the restored one.
    pub kept_name: Option<String>,
    pub log: Vec<RestoreLine>,
    pub bytes: Option<i64>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    pub restored_bytes: Option<i64>,
    pub live_tables: Option<i32>,
    pub live_bytes: Option<i64>,
    pub error: Option<String>,
    /// The server has not got the current job yet.
    pub waiting: bool,
    /// Nobody knows how the last job ended: which database the site uses, or whether the copy is whole.
    pub unsure: bool,
    /// When the site was deployed after the backup.
    pub deploys: Vec<Timestamp>,
    /// The site went back to its own database, which has not had the migrations of the live release.
    pub deploy_again: bool,
    pub created_at: Timestamp,
    pub switched_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
}

impl RestoreState {
    /// Needs the backup.
    pub fn of(restore: &BackupRestore, deploys: Vec<Timestamp>, deploy_again: bool) -> Self {
        Self {
            id: restore.public_id,
            status: restore.status,
            actor: restore.actor.clone(),
            backup_id: restore.backup.as_ref().map(|backup| backup.public_id),
            backup_at: restore.backup_at,
            backup_bytes: restore.backup_bytes,
            database: restore.database_name.clone(),
            restored_name: restore.restored_name.clone(),
            kept_name: restore.kept_name.clone(),
            log: restore.log.0.clone(),
            bytes: restore.bytes,
            tables: restore.tables,
            rows: restore.rows,
            restored_bytes: restore.restored_bytes,
            live_tables: restore.live_tables,
            live_bytes: restore.live_bytes,
            error: restore.error.clone(),
            waiting: restore.job_id.is_none(),
            unsure: restore.unsure() || restore.unseen_switch(),
            deploys,
            deploy_again,
            created_at: restore.created_at,
            switched_at: restore.switched_at,
            finished_at: restore.finished_at,
        }
    }
}

/// The database of a restore that stands beside the one that the site uses.
#[derive(Serialize)]
pub struct DatabaseCopy {
    /// Both names that it can have, when Sokmo does not know which one the site uses.
    pub name: String,
    pub unsure: bool,
    pub backup_at: Timestamp,
    /// Since when it is the site's old one. Null for a restored one that the site does not use.
    pub switched_at: Option<Timestamp>,
    /// When the restore or the switch measured it.
    pub bytes: Option<i64>,
    /// What the dialog sends back: whoever agrees to the name agrees to the database of this job.
    pub made: Vec<AgreedCopy>,
}

impl From<&BackupRestore> for DatabaseCopy {
    fn from(restore: &BackupRestore) -> Self {
        let live = restore.resting() == RestoreStatus::Live;
        let unsure = restore.unsure_switch();
        Self {
            name: restore.copies_named(),
            unsure,
            backup_at: restore.backup_at,
            switched_at: restore.switched_at.filter(|_| live && !unsure),
            made: restore.made(),
            bytes: if unsure {
                None
            } else if live {
                restore.live_bytes
            } else {
                restore.restored_bytes
            },
        }
    }
}

/// The copies of a site's database as its server says them now.
#[derive(Serialize, Default)]
pub struct OtherCopies {
    /// Those that no [`DatabaseCopy`] describes. `None`: the server should know it, and did not say it. Or there are
    /// too many.
    pub copies: Option<Vec<OtherCopy>>,
    /// The one of [`DatabaseCopy`]. `None`: it is not there, and what has its name now is in `copies`.
    pub known: Option<KnownCopy>,
    /// Two of them are the ones that [`DatabaseCopy::unsure`] names as one.
    pub both: bool,
    /// More than one removal takes.
    pub too_many: bool,
}

#[derive(Serialize)]
pub struct OtherCopy {
    pub name: String,
    /// The job that made it, for [`DatabaseCopy::made`].
    pub job: String,
    pub bytes: Option<u64>,
}

#[derive(Serialize)]
pub struct KnownCopy {
    /// Its size now.
    pub bytes: Option<u64>,
}

impl OtherCopies {
    /// `None` when nobody can say it: an older agent, or a program without a mark on a copy.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let remote = laravel::resolve::<dyn Remote>().await?;
        Ok(match Box::pin(database_copies::others(&*remote, site)).await? {
            Others::NotAsked => None,
            Others::Silent => Some(Self::default()),
            Others::TooMany => Some(Self {
                too_many: true,
                ..Self::default()
            }),
            Others::Known { copies, known, both } => Some(Self {
                both,
                known: known.map(|copy| KnownCopy { bytes: copy.bytes }),
                too_many: false,
                copies: Some(
                    copies
                        .into_iter()
                        .map(|copy| OtherCopy {
                            name: copy.name,
                            job: copy.job,
                            bytes: copy.bytes,
                        })
                        .collect(),
                ),
            }),
        })
    }
}

/// The project a page is about or filtered by.
#[derive(Serialize)]
pub struct ProjectRef {
    pub id: Uuid,
    pub name: String,
}

impl From<&Project> for ProjectRef {
    fn from(project: &Project) -> Self {
        Self {
            id: project.public_id,
            name: project.name.clone(),
        }
    }
}

#[derive(Serialize)]
pub struct ServerCard {
    pub project_id: Uuid,
    pub id: Uuid,
    pub name: String,
    pub ip_address: String,
    pub size_label: String,
    pub provider: Provider,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    pub role: ServerRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_count: Option<usize>,
    /// On a database server, the sites that keep their database there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosted: Option<Vec<HostedSite>>,
    pub status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreachable_since: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics_error: Option<String>,
    pub open_alerts: Vec<&'static str>,
    pub provision_step: i16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_expires_at: Option<Timestamp>,
    /// On the servers page, whose rows say the same as the server's own page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<ServerMarks>,
    /// How far creating its droplet is, while the server has not connected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub droplet_state: Option<DropletState>,
    /// The latest snapshot's 1-minute load per CPU, 0 to 100. The four metrics are left out when
    /// there is no snapshot from the last [`METRICS_FRESH_SECONDS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    /// The fuller of `/` and `/home`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_used_percent: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_used_percent: Option<i16>,
    /// Used and total bytes of that disk and of the memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<(i64, i64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_bytes: Option<(i64, i64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reboot_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics_at: Option<Timestamp>,
    /// The sokmo-agent version on a server run through the agent; missing on root servers and
    /// before the first check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    /// The agent is out of date or its settings are not applied (the server page says why).
    pub agent_needs_attention: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updates: Option<UpdatesNote>,
}

/// A site whose database lives on another server.
#[derive(Serialize)]
pub struct HostedSite {
    pub site_id: Uuid,
    /// `private` or `public`.
    pub network: Option<String>,
}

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

#[derive(Serialize)]
pub struct SiteCard {
    pub id: Uuid,
    pub server_id: Uuid,
    pub name: String,
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    pub runtime: Runtime,
    pub status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    pub note: String,
    /// When the deploy in `note` shipped; the page says how long ago that is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployed_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deploy_failed: bool,
}

/// A site by name and state, for the tabs of its server that do not list the sites.
#[derive(Serialize)]
pub struct SiteState {
    pub id: Uuid,
    pub name: String,
    pub domain: String,
    pub runtime: Runtime,
    pub status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deploy_failed: bool,
}

/// One health check, for the site page's chart.
#[derive(Serialize)]
pub struct PulseCheck {
    pub status_code: i32,
    /// Missing when the check got no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    pub checked_at: Timestamp,
}

impl From<&HealthCheck> for PulseCheck {
    fn from(check: &HealthCheck) -> Self {
        Self {
            status_code: check.status_code,
            response_ms: check.response_ms,
            checked_at: check.checked_at,
        }
    }
}

/// A site as the site, environment and deployment pages show it...
#[derive(Serialize)]
pub struct SiteDetail {
    pub id: Uuid,
    /// Only the site's own page needs it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub name: String,
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    pub slug: String,
    pub base_dir: String,
    pub repository: String,
    /// The GitHub App may not read it any more.
    pub repository_lost: bool,
    pub branch: String,
    pub runtime: Runtime,
    pub binary_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php_version: Option<String>,
    /// Missing for Laravel PHP, which listens on a socket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<i32>,
    pub health_path: String,
    pub status: SiteStatus,
    pub server_id: Uuid,
    pub server_name: String,
    pub server_provider: Provider,
    pub server_ip: IpAddr,
    pub server_unreachable: bool,
    pub server_status: ServerStatus,
    /// `pending`, `running`, `ok` or `failed`: whether the units, web server, timer and database are on
    /// the server yet...
    pub setup_status: SetupStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_error: Option<String>,
    /// Saved changes wait for a deploy or other work on the site to end.
    pub setup_waiting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_status: Option<&'static str>,
    pub environment_claimed: bool,
    pub environment_restart: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_error: Option<String>,
    /// The server had another `APP_KEY`, and nobody decided yet.
    pub app_key_kept: bool,
    /// The program of its database, wherever that is, or `sqlite` when it is a file.
    pub database_kind: String,
    pub removing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removal_error: Option<String>,
    pub release_id: Option<u64>,
    pub repeated_releases: Vec<u64>,
    pub release_unknown: bool,
    /// The app still runs this release, although `release_sha` is in place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_sha: Option<String>,
    /// When Sokmo last went back to an older copy of itself. Only beside `running_sha`: a deploy from before
    /// that is not restarted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sha: Option<String>,
    /// What compiled the live release, such as `Go 1.27.1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    /// Other domains that serve the app...
    pub aliases: Vec<String>,
    /// Other domains that send visitors to `domain`...
    pub redirects: Vec<String>,
    /// Whether the `www` counterpart redirects to `domain`...
    pub www_redirect: bool,
    /// The host that redirects, such as `www.shop.example.com`, when `www_redirect` is on...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub www_redirect_from: Option<String>,
    /// Queue worker processes, 1 to 8...
    pub workers: i16,
    /// Queues in priority order; empty means the default queue...
    pub queues: Vec<String>,
    /// What its web server does with scanners and too many requests. `None`: its server cannot do that.
    pub protection: Option<ProtectionMode>,
    pub to_look_at: SiteToLookAt,
    /// The questions that it answers for visitors without a site.
    pub default_for: Vec<VisitorQuestion>,
    pub builds_on: BuildsOn,
}

/// What somebody changed about the builds of a site or a server, for the Diary.
fn build_words(entry: &AuditLog) -> String {
    let target = &entry.target;
    let meta = entry.meta.as_ref();
    let to = meta.and_then(|meta| meta["to"].as_str());
    if entry.action == "server.composer" {
        return match to {
            Some(version) => format!("asked for Composer {version} on {target}."),
            None => format!("asked for the newest Composer on {target}."),
        };
    }
    let changed = meta.and_then(|meta| meta["changed"].as_array()).into_iter().flatten();
    let changed: Vec<_> = changed.filter_map(Value::as_str).collect();
    let also = match changed.as_slice() {
        [] => String::new(),
        changed => format!(", and changed {}", changed.join(", ")),
    };
    match to {
        Some("server") => format!("chose to build {target} on its server{also}."),
        Some(_) => format!("chose to build {target} with GitHub Actions{also}."),
        None => format!("changed how {target} is built: {}.", changed.join(", ")),
    }
}

/// What somebody did with the protection of a site, for the Diary.
fn protection_words(entry: &AuditLog) -> String {
    let target = &entry.target;
    let meta = entry.meta.as_ref();
    match meta.and_then(|meta| meta["to"].as_str()) {
        Some("on") => return format!("turned Protection on for {target}."),
        Some("off") => return format!("turned Protection off for {target}."),
        Some(_) => return format!("let Protection watch {target} for 7 days."),
        None => {}
    }
    let changed = meta.and_then(|meta| meta["changed"].as_array()).into_iter().flatten();
    let changed: Vec<&str> = changed.filter_map(Value::as_str).collect();
    if changed.is_empty() {
        return format!("kept the protection of {target} as it is.");
    }
    format!("changed the protection of {target}: {}.", changed.join(", "))
}

/// What somebody has to look at, by the part of the site's page that has it. Its menu marks those.
#[derive(Default, Serialize, db::FromRow)]
pub struct SiteToLookAt {
    /// The last deploy failed or was rolled back.
    pub deploy: bool,
    /// The schedule has no good backup since the last try.
    pub backup: bool,
    /// The newest backup did not restore.
    pub restore_test: bool,
    /// A site that was deployed has no worker running.
    pub worker: bool,
    /// A limit refuses far more than usual, or Watch is over and nobody has decided.
    pub protection: bool,
}

impl SiteToLookAt {
    async fn load(site: &Site) -> laravel::Result<Self> {
        let id = i64::try_from(site.id)?;
        let live = site.current_release_id.is_some();
        let protection = site.protection_needs.is_some();
        let found = db::query!(
            "SELECT COALESCE((
                    SELECT status IN ('failed', 'rolled_back') AND NOT build_stopped
                        AND cause IS DISTINCT FROM {OUT_OF_REACH} FROM deployments
                    WHERE site_id = {id} ORDER BY created_at DESC, id DESC LIMIT 1
                ), false) AS deploy,
                COALESCE(plan.every <> 'off' AND plan.failing_since IS NOT NULL, false) AS backup,
                COALESCE(plan.every <> 'off' AND plan.test_failing_since IS NOT NULL, false) AS restore_test,
                {live} AND EXISTS (
                    SELECT 1 FROM daemons WHERE site_id = {id} AND kind = 'worker' AND status <> 'active'
                ) AS worker,
                {protection} AS protection
             FROM (SELECT 1) AS one LEFT JOIN backup_plans AS plan ON plan.site_id = {id}"
        )
        .select_one_as()
        .await?;
        Ok(found.unwrap_or_default())
    }
}

impl SiteDetail {
    pub async fn load(site: &Site) -> laravel::Result<Self> {
        let mut detail = Self::from(site);
        detail.status = Unchecked::of_team(site.team_id).await?.status(site.id, site.status);
        if detail.status == SiteStatus::Unchecked {
            detail.response_ms = None;
        }
        detail.to_look_at = SiteToLookAt::load(site).await?;
        detail.default_for = VisitorAnswer::by_site(site.id).await?;
        detail.repository_lost |= out_of_reach(site).await?;
        detail.repeated_releases = crate::actions::releases::repeated(site).await?;
        detail.project_id = Project::query()
            .filter(Project::id.eq(site.project_id))
            .value(Project::public_id)
            .await?;
        Ok(detail)
    }

    /// What a site detail reads besides the site's own columns and [`Site::load_latest_check`]...
    pub fn relations() -> impl IntoEager<Site> {
        (Site::server, Site::favicon_version, Site::current_release)
    }
}

/// The owner took the whole GitHub App away. Then nothing asks for the repository, so nothing marks the site.
async fn out_of_reach(site: &Site) -> laravel::Result<bool> {
    let app = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await?;
    Ok(app.map_or(site.repository_id.is_some(), |app| app.installation_id.is_none()))
}

impl From<&Site> for SiteDetail {
    fn from(site: &Site) -> Self {
        Self {
            favicon_url: site.favicon_url(),
            id: site.public_id,
            project_id: None,
            name: site.name.clone(),
            domain: site.domain.clone(),
            slug: site.slug.clone(),
            base_dir: site.base_dir(),
            repository: site.repository.clone(),
            repository_lost: site.repository_lost_at.is_some(),
            branch: site.branch.clone(),
            runtime: site.runtime,
            binary_name: site.binary_name.clone(),
            php_version: site.php_version.clone(),
            database_kind: site.database_kind.clone(),
            port: (site.runtime != Runtime::Php).then_some(site.port),
            health_path: site.health_path.clone(),
            status: site.status,
            server_id: site.server.public_id,
            server_name: site.server.name.clone(),
            server_provider: site.server.provider,
            server_ip: site.server.ip_address,
            server_unreachable: site.server.unreachable_since().is_some(),
            server_status: site.server.status,
            setup_status: site.setup_status,
            setup_error: site.setup_error.clone(),
            setup_waiting: site.setup_waiting_at.is_some(),
            environment_status: site.environment_status(),
            environment_claimed: site.environment_claimed,
            environment_restart: site.environment_restart,
            environment_error: site.environment_error.clone(),
            app_key_kept: site.app_key_kept_at.is_some(),
            removing: site.removing(),
            removal_error: site.removal_error.clone(),
            release_id: site.current_release_id,
            repeated_releases: Vec::new(),
            release_unknown: site.release_unknown(),
            running_sha: site
                .running_release
                .as_ref()
                .map(|folder| folder.chars().take(7).collect()),
            restored_at: site.restored_at.filter(|_| site.running_release.is_some()),
            release_sha: release_sha(site),
            built_with: site
                .current_release
                .as_ref()
                .and_then(|release| release.built_with.clone()),
            response_ms: site.latest_check.as_ref().and_then(|check| check.response_ms),
            aliases: site.aliases.0.clone(),
            redirects: site.redirects.0.clone(),
            www_redirect: site.www_redirect,
            www_redirect_from: site.www_redirect.then(|| sokmo_engine::www_counterpart(&site.domain)),
            workers: site.workers,
            queues: site.queues.0.clone(),
            protection: site_protection::shown_mode(site, &site.server),
            to_look_at: SiteToLookAt::default(),
            default_for: Vec::new(),
            builds_on: site.builds_on,
        }
    }
}

impl ServerCard {
    /// These servers of the team, as the overview and the servers page show them. Their sites are
    /// [`SiteCard`]s of their own, so that a page can ask for the sites that changed.
    pub async fn load(team_id: u64, servers: Builder<Server>) -> laravel::Result<Vec<ServerCard>> {
        Self::list(team_id, servers, false).await
    }

    /// The same, each with the marks that decide its state.
    pub async fn with_marks(team_id: u64, servers: Builder<Server>) -> laravel::Result<Vec<ServerCard>> {
        Self::list(team_id, servers, true).await
    }

    async fn list(team_id: u64, servers: Builder<Server>, marked: bool) -> laravel::Result<Vec<ServerCard>> {
        let mut servers = servers
            .with(Server::project)
            .order_by(Server::name)
            .order_by(Server::id)
            .with(Server::hosted_databases.query(|sites| sites.filter(Site::team_id.eq(team_id)).order_by(Site::name)))
            .get()
            .await?;
        Server::load_latest_metric(&mut servers).await?;

        let mut notes = Box::pin(updates::notes(&servers)).await?;
        let mut marks = if marked {
            Box::pin(ServerMarks::load(team_id, &servers)).await?
        } else {
            HashMap::new()
        };
        let mut expiries = HashMap::new();
        let mut droplets = HashMap::new();
        if servers.iter().any(|server| server.status == ServerStatus::Waiting) {
            for token in ConnectToken::unused_drafts()
                .filter(ConnectToken::team_id.eq(team_id))
                .get()
                .await?
            {
                expiries.insert(token.server_id, token.expires_at);
            }
            let waiting: Vec<_> = servers
                .iter()
                .filter(|server| server.status == ServerStatus::Waiting && server.host_key.is_none())
                .map(|server| server.id)
                .collect();
            for droplet in Droplet::query().filter(Droplet::server_id.is_in(waiting)).get().await? {
                droplets.insert(droplet.server_id, droplet.state);
            }
        }

        Ok(servers
            .into_iter()
            .map(|server| {
                let expires_at = expiries.remove(&server.id);
                let droplet_state = droplets.remove(&server.id);
                let updates = notes.remove(&server.id);
                let marks = marks.remove(&server.public_id);
                Self {
                    marks,
                    ..Self::new(server, expires_at, droplet_state, updates)
                }
            })
            .collect())
    }

    fn new(
        server: Server,
        command_expires_at: Option<Timestamp>,
        droplet_state: Option<DropletState>,
        updates: Option<UpdatesNote>,
    ) -> Self {
        let hosted: Option<Vec<_>> = (server.role == ServerRole::Database).then(|| {
            server
                .hosted_databases
                .iter()
                .map(|site| HostedSite {
                    site_id: site.public_id,
                    network: site.database_network.clone(),
                })
                .collect()
        });
        let now = laravel::now().timestamp();
        let fresh = server.latest_metric.as_ref().filter(|metric| {
            server.unreachable_since().is_none() && metric.captured_at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS
        });

        Self {
            project_id: server.project.public_id,
            open_alerts: server.metric_alerts.open(),
            unreachable_since: server.unreachable_since(),
            metrics_error: server.unreachable_since().and(server.metrics_error),
            id: server.public_id,
            name: server.name,
            ip_address: if server.ip_address.is_unspecified() {
                String::new()
            } else {
                server.ip_address.to_string()
            },
            size_label: server.size_label,
            provider: server.provider,
            region: server.region,
            role: server.role,
            database_count: hosted.as_ref().map(Vec::len),
            hosted,
            status: server.status,
            provision_step: server.provision_step,
            command_expires_at,
            marks: None,
            droplet_state,
            cpu_percent: fresh.and_then(ServerMetric::cpu_percent),
            disk_used_percent: fresh.and_then(ServerMetric::disk_used_percent),
            mem_used_percent: fresh.and_then(|metric| metric.mem_used_percent),
            disk_bytes: fresh.and_then(ServerMetric::disk_bytes),
            mem_bytes: fresh.and_then(|metric| metric.mem_used_bytes.zip(metric.mem_total_bytes)),
            cpus: fresh.and_then(|metric| metric.cpus),
            reboot_required: fresh.and_then(|metric| metric.reboot_required),
            metrics_at: fresh.map(|metric| metric.captured_at),
            agent_version: (server.ssh_user == sokmo_engine::agent::USER)
                .then(|| server.agent_version.clone())
                .flatten(),
            agent_needs_attention: server.ssh_user == sokmo_engine::agent::USER && server.agent_update_error.is_some(),
            updates,
        }
    }
}

impl SiteCard {
    pub async fn list(sites: db::Builder<Site>) -> laravel::Result<Vec<Self>> {
        let mut sites = sites
            .order_by(Site::domain)
            .with((Site::server, Site::favicon_version, Site::current_release))
            .get()
            .await?;
        Site::load_latest_check(&mut sites).await?;
        Site::load_latest_deployment(&mut sites).await?;
        show_unchecked(&mut sites).await?;
        Ok(sites.iter().map(Self::from).collect())
    }
}

impl SiteState {
    pub async fn list(sites: db::Builder<Site>) -> laravel::Result<Vec<Self>> {
        let mut sites = sites.order_by(Site::domain).get().await?;
        Site::load_latest_check(&mut sites).await?;
        Site::load_latest_deployment(&mut sites).await?;
        show_unchecked(&mut sites).await?;
        Ok(sites
            .iter()
            .map(|site| Self {
                id: site.public_id,
                name: site.name.clone(),
                domain: site.domain.clone(),
                runtime: site.runtime,
                status: status_now(site),
                response_ms: response_ms(site),
                deploy_failed: deploy_failed(site),
            })
            .collect())
    }
}

/// Gives sites of one team the status that people see. They are not saved after this.
pub(crate) async fn show_unchecked(sites: &mut [Site]) -> laravel::Result<()> {
    let Some(team_id) = sites.first().map(|site| site.team_id) else {
        return Ok(());
    };
    let unchecked = Unchecked::of_team(team_id).await?;
    for site in sites {
        site.status = unchecked.status(site.id, site.status);
    }
    Ok(())
}

/// How fast it answers, as long as it is checked.
pub(crate) fn response_ms(site: &Site) -> Option<i32> {
    let check = site.latest_check.as_ref()?;
    check.response_ms.filter(|_| site.status != SiteStatus::Unchecked)
}

/// Its status, or that a deploy waits or runs.
fn status_now(site: &Site) -> SiteStatus {
    site.status.with_deploy(
        site.latest_deployment.as_ref().is_some_and(|deployment| {
            matches!(deployment.status, DeploymentStatus::Queued | DeploymentStatus::Running)
        }),
    )
}

fn deploy_failed(site: &Site) -> bool {
    site.latest_deployment.as_ref().is_some_and(Deployment::went_wrong)
}

impl From<&Site> for SiteCard {
    fn from(site: &Site) -> Self {
        Self {
            favicon_url: site.favicon_url(),
            id: site.public_id,
            server_id: site.server.public_id,
            name: site.name.clone(),
            domain: site.domain.clone(),
            runtime: site.runtime,
            status: status_now(site),
            release_sha: release_sha(site),
            response_ms: response_ms(site),
            note: note(site),
            deployed_at: site
                .latest_deployment
                .as_ref()
                .filter(|deployment| deployment.has_worked())
                .map(|deployment| deployment.created_at),
            checked_at: site.latest_check.as_ref().map(|check| check.checked_at),
            deploy_failed: deploy_failed(site),
        }
    }
}

pub fn release_sha(site: &Site) -> Option<String> {
    site.current_release
        .as_ref()
        .map(|release| release.short_sha().to_owned())
}

/// One line about the site's last deploy...
fn note(site: &Site) -> String {
    if site.release_unknown() {
        return "Live release unknown. Check current on the server.".into();
    }
    let current = release_sha(site);

    let Some(deployment) = site.latest_deployment.as_ref() else {
        return match current {
            Some(sha) => format!("Serving {sha}"),
            None => "Waiting for its first deploy".to_owned(),
        };
    };

    let sha = deployment.release.short_sha();

    match deployment.status {
        DeploymentStatus::Queued | DeploymentStatus::Running => format!("Deploying {sha}"),
        _ if deployment.build_stopped => format!("The build of {sha} was stopped"),
        _ if deployment.restored_healthy == Some(false) => {
            "Rolled back, but the previous release is failing too".into()
        }
        DeploymentStatus::Failed
            if deployment.cause.as_deref() == Some("server")
                && site.current_release_id == Some(deployment.release_id) =>
        {
            "Not rolled back: the server has a problem".into()
        }
        DeploymentStatus::Failed if deployment.out_of_reach() => {
            format!("{sha} is live, but visitors did not reach it")
        }
        DeploymentStatus::RolledBack => match current {
            Some(current) => format!("{sha} failed its health check; rolled back to {current}"),
            None => format!("{sha} failed its health check and was rolled back"),
        },
        DeploymentStatus::Failed => format!("Deploy of {sha} failed"),
        DeploymentStatus::Succeeded => format!("Deployed {sha}"),
    }
}

/// A diary line for the overview: the audit entry, told as a sentence...
#[derive(Serialize)]
pub struct DiaryEntry {
    pub id: u64,
    pub actor_type: ActorType,
    pub actor_name: String,
    pub text: String,
    pub time: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(flatten)]
    pub target: AuditTarget,
}

impl DiaryEntry {
    /// The entries as diary lines, each with a link to what it is about.
    /// Only people who `may_manage` the team read the address of a visitor.
    pub async fn for_team(
        team_id: u64,
        mut entries: Vec<AuditLog>,
        may_manage: bool,
    ) -> laravel::Result<Vec<DiaryEntry>> {
        hide_secrets(team_id, &mut entries).await?;
        let targets = AuditTarget::resolve(team_id, &entries).await?;

        Ok(entries
            .into_iter()
            .zip(targets)
            .map(|(entry, target)| Self {
                id: entry.id,
                text: describe(&entry, may_manage),
                actor_type: entry.actor_type,
                actor_name: entry.actor_name,
                time: entry.created_at,
                // The sentence about an app says all there is to read. The rest of its data are ids.
                meta: entry
                    .meta
                    .filter(|_| !entry.action.starts_with("oauth."))
                    .map(without_people),
                target,
            })
            .collect())
    }
}

/// Every member sees the overview, but only owners and admins see whom an invitation is for, and the
/// addresses of visitors.
fn without_people(mut meta: Value) -> Value {
    if let Some(meta) = meta.as_object_mut() {
        meta.remove("email");
        meta.remove("values");
    }
    meta
}

/// What an audit entry is about. `target_type` is known from the action; `target_id` once the
/// record is found (or the entry names it); `target_url` only while it exists in the team.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct AuditTarget {
    /// `deployment`, `site`, `server`, `token`, `notification_channel`, `status_page`, `github_app`, `team` or `user`.
    pub target_type: Option<&'static str>,
    /// The target's public ID, for a site, server, deployment or token that still exists.
    pub target_id: Option<Uuid>,
    /// A path in the panel, such as `/deployments/0193f2a1-…`.
    pub target_url: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Deployment,
    Site,
    /// The site's environment page.
    Environment,
    Server,
    Token,
    Channel,
    Storage,
    StatusPage,
    GitHubApp,
    Team,
    User,
}

/// How an entry names its target: by id (in its meta) or by the name in `target`.
enum TargetKey {
    Id(u64),
    Name(String),
    Unnamed,
}

impl TargetKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Deployment => "deployment",
            Self::Site | Self::Environment => "site",
            Self::Server => "server",
            Self::Token => "token",
            Self::Channel => "notification_channel",
            Self::Storage => "storage_connection",
            Self::StatusPage => "status_page",
            Self::GitHubApp => "github_app",
            Self::Team => "team",
            Self::User => "user",
        }
    }
}

impl AuditTarget {
    /// Every entry's target, in order. The lookups are one query per kind of target, however many
    /// entries there are, and only within `team_id`.
    pub async fn resolve(team_id: u64, entries: &[AuditLog]) -> laravel::Result<Vec<AuditTarget>> {
        let wanted: Vec<Option<(TargetKind, TargetKey)>> = entries.iter().map(target_of).collect();
        let wants = |kinds: &[TargetKind]| {
            wanted
                .iter()
                .flatten()
                .any(|(kind, key)| kinds.contains(kind) && !matches!(key, TargetKey::Unnamed))
        };

        let deployment_ids: Vec<u64> = wanted
            .iter()
            .flatten()
            .filter_map(|(kind, key)| match (kind, key) {
                (TargetKind::Deployment, TargetKey::Id(id)) => Some(*id),
                _ => None,
            })
            .collect();
        let deployments: HashMap<u64, Uuid> = if deployment_ids.is_empty() {
            HashMap::new()
        } else {
            Deployment::query()
                .filter(Deployment::team_id.eq(team_id) & Deployment::id.is_in(deployment_ids))
                .get()
                .await?
                .into_iter()
                .map(|deployment| (deployment.id, deployment.public_id))
                .collect()
        };
        let sites = if wants(&[TargetKind::Site, TargetKind::Environment]) {
            Names::of_sites(team_id).await?
        } else {
            Names::default()
        };
        let servers = if wants(&[TargetKind::Server]) {
            Names::of("servers", "name", team_id, true).await?
        } else {
            Names::default()
        };
        let tokens = if wants(&[TargetKind::Token]) {
            Names::of("access_tokens", "name", team_id, true).await?
        } else {
            Names::default()
        };
        let channels = if wants(&[TargetKind::Channel]) {
            Names::of("notification_channels", "name", team_id, false).await?
        } else {
            Names::default()
        };
        let storage = if wants(&[TargetKind::Storage]) {
            Names::of("storage_connections", "name", team_id, false).await?
        } else {
            Names::default()
        };
        let status_pages = if wants(&[TargetKind::StatusPage]) {
            Names::of("status_pages", "name", team_id, true).await?
        } else {
            Names::default()
        };
        let github_app: Option<u64> = if wanted.iter().flatten().any(|(kind, _)| *kind == TargetKind::GitHubApp) {
            GitHubApp::query()
                .filter(GitHubApp::team_id.eq(team_id))
                .order_by(GitHubApp::id.desc())
                .value(GitHubApp::id)
                .await?
        } else {
            None
        };

        let mut resolved = Vec::with_capacity(wanted.len());
        for want in wanted {
            let Some((kind, key)) = want else {
                resolved.push(AuditTarget::default());
                continue;
            };
            // The target's public ID, or `None` for a kind without one: a notification channel
            // or the GitHub App has a page but no ID in its URL.
            let found: Option<Option<Uuid>> = match kind {
                TargetKind::Deployment => match key {
                    TargetKey::Id(id) => deployments.get(&id).copied().map(Some),
                    _ => None,
                },
                TargetKind::Site | TargetKind::Environment => sites.find(&key),
                TargetKind::Server => servers.find(&key),
                TargetKind::Token => tokens.find(&key),
                TargetKind::Channel => channels.find(&key),
                TargetKind::Storage => storage.find(&key),
                TargetKind::StatusPage => status_pages.find(&key),
                TargetKind::GitHubApp => github_app.map(|_| None),
                TargetKind::Team | TargetKind::User => None,
            };
            let target_id = found.flatten();
            let target_url = match found {
                Some(public_id) => url_for(kind, public_id)?,
                None => None,
            };

            resolved.push(AuditTarget {
                target_type: Some(kind.as_str()),
                target_id,
                target_url,
            });
        }
        Self::link_to_sites(team_id, entries, &mut resolved).await?;

        Ok(resolved)
    }

    /// An entry whose own record is gone, such as an old deploy, still leads to the site it names.
    async fn link_to_sites(team_id: u64, entries: &[AuditLog], resolved: &mut [Self]) -> laravel::Result<()> {
        let domains: Vec<&str> = entries
            .iter()
            .zip(&*resolved)
            .filter(|(_, target)| target.target_url.is_none())
            .map(|(entry, _)| entry.target.as_str())
            .collect();
        if domains.is_empty() {
            return Ok(());
        }
        // Only these columns: a site whose environment nobody can read any more still has a page.
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let sites: Vec<(String, Uuid)> = db::table("sites")
            .select(["domain", "public_id"])
            .filter(col("team_id").eq(team) & col("domain").is_in(domains))
            .get()
            .await?;
        let sites: HashMap<String, Uuid> = sites.into_iter().collect();
        for (entry, target) in entries.iter().zip(resolved) {
            if target.target_url.is_none() {
                target.target_url = match sites.get(&entry.target) {
                    Some(site) => url_for(TargetKind::Site, Some(*site))?,
                    None => None,
                };
            }
        }
        Ok(())
    }
}

/// A team's records of one table, by id and by name, from one query, with each one's public ID
/// when the table has them (notification channels do not).
#[derive(Default)]
struct Names {
    public_ids: HashMap<u64, Option<Uuid>>,
    by_name: HashMap<String, u64>,
}

impl Names {
    async fn of(
        table: &'static str,
        name_column: &'static str,
        team_id: u64,
        with_public_id: bool,
    ) -> laravel::Result<Self> {
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let mut names = Self::default();
        let mut add = |id: i64, name: String, public_id: Option<Uuid>| {
            if let Ok(id) = u64::try_from(id) {
                names.public_ids.insert(id, public_id);
                names.by_name.insert(name, id);
            }
        };

        // Oldest first, so a name used twice finds the newest record.
        if with_public_id {
            let rows: Vec<(i64, String, Uuid)> = db::table(table)
                .select(["id", name_column, "public_id"])
                .filter(col("team_id").eq(team))
                .order_by("id")
                .get()
                .await?;
            for (id, name, public_id) in rows {
                add(id, name, Some(public_id));
            }
        } else {
            let rows: Vec<(i64, String)> = db::table(table)
                .select(["id", name_column])
                .filter(col("team_id").eq(team))
                .order_by("id")
                .get()
                .await?;
            for (id, name) in rows {
                add(id, name, None);
            }
        }

        Ok(names)
    }

    /// Sites by their domain, and by the ones that were their main domain before.
    async fn of_sites(team_id: u64) -> laravel::Result<Self> {
        let mut names = Self::of("sites", "domain", team_id, true).await?;
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let earlier: Vec<(i64, String)> = db::query!(
            "SELECT DISTINCT ON (changes.from_domain) changes.site_id, changes.from_domain
             FROM site_domain_changes AS changes JOIN sites ON sites.id = changes.site_id
             WHERE sites.team_id = {team} AND changes.state = 'done'
             ORDER BY changes.from_domain, changes.id DESC"
        )
        .select_as()
        .await?;
        for (id, name) in earlier {
            names.by_name.entry(name).or_insert(id.cast_unsigned());
        }
        Ok(names)
    }

    /// The record's public ID (`Some(None)` when its table has none), or `None` when the team has
    /// no such record.
    fn find(&self, key: &TargetKey) -> Option<Option<Uuid>> {
        let id = match key {
            TargetKey::Id(id) => *id,
            TargetKey::Name(name) => *self.by_name.get(name)?,
            TargetKey::Unnamed => return None,
        };
        self.public_ids.get(&id).copied()
    }
}

/// What an entry is about, from its action and meta. Agents' entries name their site or server
/// as `site:<id>` in `meta.target`; deploys and rollbacks carry `meta.deployment_id`.
fn target_of(entry: &AuditLog) -> Option<(TargetKind, TargetKey)> {
    let meta = entry.meta.as_ref();
    let named = || TargetKey::Name(entry.target.clone());

    let tagged = meta
        .and_then(|meta| meta.get("target"))
        .and_then(Value::as_str)
        .and_then(|target| target.split_once(':'))
        .and_then(|(kind, id)| {
            let id = id.parse::<u64>().ok()?;
            match kind {
                "site" => Some((TargetKind::Site, TargetKey::Id(id))),
                "server" => Some((TargetKind::Server, TargetKey::Id(id))),
                _ => None,
            }
        });
    if tagged.is_some() {
        return tagged;
    }

    let action = entry.action.as_str();
    let kind = match action {
        "deploy" | "rollback" => {
            if let Some(id) = meta.and_then(|meta| meta.get("deployment_id")).and_then(Value::as_u64) {
                return Some((TargetKind::Deployment, TargetKey::Id(id)));
            }
            TargetKind::Site
        }
        "env.update" | "environment.update" | "environment.push" | "environment.reveal" | "environment.show" => {
            TargetKind::Environment
        }
        "daemon.restart" | "site_status" | "deploy_log" | "app_log" | "deploy_site" | "rollback_site"
        | "restart_daemon" | "queue_status" | "retry_failed_job" | "site.app_key" | "site.app_key.keep" => {
            TargetKind::Site
        }
        "token.create" | "token.revoke" => TargetKind::Token,
        "team.invite" | "team.invite.cancel" | "team.join" | "team.leave" | "team.role" | "team.remove" => {
            return Some((TargetKind::User, TargetKey::Unnamed));
        }
        "team.create" => return Some((TargetKind::Team, TargetKey::Unnamed)),
        // The actor is the member. Other members need not read an email address here.
        "two_factor.enable"
        | "two_factor.disable"
        | "login"
        | "sessions.revoke"
        | "account.rescue"
        | "account.rescue_link" => {
            return Some((TargetKind::User, TargetKey::Unnamed));
        }
        _ if action.starts_with("site.") => TargetKind::Site,
        "server.connect.expire" => return Some((TargetKind::Server, TargetKey::Unnamed)),
        _ if action.starts_with("server.") => TargetKind::Server,
        _ if action.starts_with("notification_channel.") => TargetKind::Channel,
        _ if action.starts_with("backup.") || action.starts_with("restore.") => TargetKind::Site,
        _ if action.starts_with("storage.") => TargetKind::Storage,
        _ if action.starts_with("status_page.") => TargetKind::StatusPage,
        _ if action.starts_with("incident.") => TargetKind::Site,
        _ if action.starts_with("github.") => return Some((TargetKind::GitHubApp, TargetKey::Unnamed)),
        _ => return None,
    };

    Some((kind, named()))
}

/// Whether the entry names a site, or a deployment of one.
pub(crate) fn is_about_a_site(entry: &AuditLog) -> bool {
    matches!(
        target_of(entry),
        Some((TargetKind::Site | TargetKind::Environment | TargetKind::Deployment, _))
    )
}

/// The panel page of a target that exists, as a path. `public_id` is the target's, for the
/// pages that have one in their URL.
fn url_for(kind: TargetKind, public_id: Option<Uuid>) -> laravel::Result<Option<String>> {
    let url = match (kind, public_id) {
        (TargetKind::Deployment, Some(id)) => route!(deployments::show, id)?,
        (TargetKind::Site, Some(id)) => route!(sites::show, id)?,
        (TargetKind::Environment, Some(id)) => route!(sites::show, id, "environment")?,
        (TargetKind::Server, Some(id)) => route!(servers::show, id)?,
        (TargetKind::Token, _) => route!(agents::index)?,
        (TargetKind::Channel, _) => route!(notification_settings::show)?,
        (TargetKind::Storage, _) => route!(storage_connections::index)?,
        (TargetKind::StatusPage, Some(id)) => route!(status_pages::show, id)?,
        (TargetKind::GitHubApp, _) => route!(github_settings::show)?,
        _ => return Ok(None),
    };

    Ok(Some(path_of(&url)))
}

/// `http://panel.test/sites/<id>` as `/sites/<id>`.
fn path_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) => match parsed.query() {
            Some(query) => format!("{}?{query}", parsed.path()),
            None => parsed.path().to_owned(),
        },
        Err(_) => url.to_owned(),
    }
}

/// What the audit page shows under a row to explain it. Never a secret: names, scopes, the IP, and
/// the reason a step or call failed (already redacted when it was written).
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct AuditDetail {
    /// Whom an invitation is for. Only for owners and admins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The role given to a member or in an invitation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_name: Option<String>,
    /// The main domain, branch, health path or PHP version of a site before and after a change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// PHP extensions that a site already had: tried again, on for longer, or ended by themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub again: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    /// The PHP settings that somebody changed, in words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// The domain a site got, lost or uses in another way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// Only the panel's records went, because the server did not answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_only: Option<bool>,
    /// The server had another site under the number of this one, and kept it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_taken: Option<bool>,
    /// Whether somebody looked at a database login or copied it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// Who or what a database login is for, and whether it can `read` or `write`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    /// How many sites went with a server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sites: Option<u64>,
    /// The PHP version that was removed from a server, or the version of `program`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The database program that was installed on a server, such as `MySQL`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// How often a backup plan runs, and how many days it keeps backups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u64>,
    /// What one change was about, when it was more than one: moved servers or sites, or sites with
    /// a new backup plan.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The site a storage connection was attached to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_name: Option<String>,
    /// The scope the MCP tool needs: `read`, `deploy` or `admin`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_scope: Option<String>,
    /// The scope the token had.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    /// What a server installed by itself, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
    /// How its sites took that, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered: Option<String>,
    /// The deploy step that failed, such as `health`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The whole sentence after the name, where the overview and the Diary say the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
}

impl AuditDetail {
    /// The details an entry has, or `None` when it has none. Only people who `may_manage` the team
    /// see email addresses and the addresses of visitors.
    pub fn of(entry: &AuditLog, may_manage: bool) -> Option<Self> {
        let meta = entry.meta.as_ref();
        let about_member = meta.filter(|_| entry.action.starts_with("team."));
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        let call = meta.and_then(|meta| meta.get("call"));
        let from_call = |key: &str| text(call.and_then(|call| call.get(key)));
        let over_mcp = entry.actor_type == ActorType::Agent;

        let environment = meta.filter(|_| entry.action == "env.update");
        let moved = meta.filter(|_| {
            matches!(
                entry.action.as_str(),
                "site.main_domain"
                    | "site.branch"
                    | "site.health_path"
                    | "site.php"
                    | "site.php_extensions"
                    | "server.address"
            )
        });
        let person = meta.filter(|_| entry.action.starts_with("site.database_login."));
        let words = matches!(
            entry.action.as_str(),
            "deploy"
                | "rollback"
                | "deploy_site"
                | "rollback_site"
                | "site.arrival"
                | "set_arrival"
                | "site.database_way"
                | "site.build"
                | "server.composer"
                | "site.protection"
                | "site.protection.allow"
                | "site.protection.undo"
                | "get_protection"
                | "set_protection"
                | "get_build"
                | "set_build"
        )
        .then(|| describe(entry, may_manage));
        let extended = |key: &str| {
            let meta = meta.filter(|_| entry.action == "site.php_extensions")?;
            text(meta.get(key))
        };
        let list = |key: &str| -> Vec<String> {
            let items = meta.and_then(|meta| meta[key].as_array()).into_iter().flatten();
            items.filter_map(|item| text(Some(item))).collect()
        };
        let detail = Self {
            email: about_member
                .filter(|_| may_manage)
                .and_then(|meta| text(meta.get("email"))),
            role: about_member.and_then(|meta| text(meta.get("role").or_else(|| meta.get("to")))),
            previous_role: about_member.and_then(|meta| text(meta.get("from"))),
            project: meta
                .filter(|_| matches!(entry.action.as_str(), "server.moved" | "site.moved"))
                .and_then(|m| text(m.get("project"))),
            previous_name: meta
                .filter(|_| entry.action == "project.renamed")
                .and_then(|m| text(m.get("from"))),
            from: moved.and_then(|m| text(m.get("from"))),
            to: moved.and_then(|m| text(m.get("to"))),
            again: extended("again"),
            longer: extended("longer"),
            ended: extended("ended"),
            domain: meta
                .filter(|_| entry.action.starts_with("site.domain."))
                .and_then(|m| text(m.get("domain"))),
            how: meta
                .filter(|_| entry.action == "site.database_login")
                .and_then(|m| text(m.get("how"))),
            login: person.and_then(|m| text(m.get("login"))),
            access: person.and_then(|m| text(m.get("access"))),
            restart: environment.and_then(|m| m["restart"].as_bool()),
            restarted: environment.and_then(|m| m["restarted"].as_bool()),
            database: meta
                .filter(|_| entry.action == "site.delete")
                .and_then(|meta| text(meta.get("database"))),
            panel_only: meta.and_then(|meta| meta["panel_only"].as_bool()),
            number_taken: meta.and_then(|meta| meta["number_taken"].as_bool()),
            sites: meta
                .filter(|_| matches!(entry.action.as_str(), "server.delete" | "server.moved"))
                .and_then(|meta| meta["sites"].as_u64())
                .filter(|sites| *sites > 0),
            version: meta
                .filter(|_| matches!(entry.action.as_str(), "server.php_remove" | "server.database_install"))
                .and_then(|meta| text(meta.get("version"))),
            program: meta
                .filter(|_| entry.action == "server.database_install")
                .and_then(|meta| text(meta.get("program"))),
            every: meta
                .filter(|_| entry.action == "backup.plan")
                .and_then(|meta| text(meta.get("every"))),
            keep_days: meta
                .filter(|_| entry.action == "backup.plan")
                .and_then(|meta| meta["keep_days"].as_u64()),
            // The sentence names them already.
            changed: if words.is_some() { Vec::new() } else { list("changed") },
            names: list("names"),
            server: meta
                .filter(|_| entry.action == "database.revoke")
                .and_then(|meta| text(meta.get("server"))),
            method: text(meta.and_then(|meta| meta.get("method"))),
            redirect_host: text(meta.and_then(|meta| meta.get("redirect_host"))),
            grant_scope: entry
                .action
                .starts_with("oauth.")
                .then(|| text(meta.and_then(|meta| meta.get("scope"))))
                .flatten(),
            key: text(meta.and_then(|meta| meta.get("key"))),
            site: meta
                .filter(|_| entry.action == "storage.attach")
                .and_then(|meta| text(meta.get("site"))),
            token_name: from_call("token_name").or_else(|| over_mcp.then(|| entry.actor_name.clone())),
            required_scope: from_call("required_scope").or_else(|| {
                over_mcp
                    .then(|| entry.action.parse::<ToolName>().ok())
                    .flatten()
                    .map(|tool| tool.required_scope().to_string())
            }),
            held_scope: from_call("held_scope"),
            ip: from_call("ip"),
            installed: text(meta.and_then(|meta| meta.get("installed"))),
            answered: text(meta.and_then(|meta| meta.get("answered"))),
            step: text(meta.and_then(|meta| meta.get("step"))),
            // Why a setup stopped can hold what the server printed.
            reason: text(meta.and_then(|meta| meta.get("reason")))
                .filter(|_| may_manage || entry.action != "server.provision"),
            words,
        };

        (detail != Self::default()).then_some(detail)
    }
}

/// What the actor did, as the words after their name: "Sokmo rolled shop.example.com back..."
fn describe(entry: &AuditLog, may_manage: bool) -> String {
    let sha = entry
        .meta
        .as_ref()
        .and_then(|meta| meta.get("sha"))
        .and_then(Value::as_str)
        .map(short_sha)
        .unwrap_or("a release");
    let target = entry.shown_target();
    let over_mcp = if entry.actor_type == ActorType::Agent {
        " over MCP"
    } else {
        ""
    };

    let panel_only = entry.meta.as_ref().is_some_and(|meta| meta["panel_only"] == true);
    let role = |key: &str| {
        entry
            .meta
            .as_ref()
            .and_then(|meta| TeamRole::deserialize(&meta[key]).ok())
    };
    let extended = |key: &str| {
        let meta = entry.meta.as_ref().filter(|_| entry.action == "site.php_extensions");
        meta.and_then(|meta| meta[key].as_str())
    };
    let unhealthy = entry
        .meta
        .as_ref()
        .is_some_and(|meta| meta["step"] == sokmo_engine::deploy::keys::HEALTH_CHECK);
    let as_role = role("role").map_or_else(String::new, |role| format!(" as {}", role.with_article()));

    match (entry.action.as_str(), entry.result.as_str()) {
        ("deploy", "waiting") => format!("is waiting to deploy {sha} to {target}."),
        ("deploy", "queued") => format!("started a deploy of {sha} to {target}{over_mcp}."),
        ("deploy", "succeeded") => format!("deployed {sha} to {target}."),
        ("deploy", "rolled_back") if unhealthy => {
            format!("saw {sha} fail its health check on {target} and rolled it back.")
        }
        ("deploy", "rolled_back") => format!("couldn't start {sha} on {target} and rolled it back."),
        ("deploy" | "rollback", "failed") if entry.meta.as_ref().is_some_and(|meta| meta["cause"] == OUT_OF_REACH) => {
            format!("put {sha} live on {target}, but visitors do not reach it. It stays live.")
        }
        ("deploy", _) => format!("couldn't deploy {sha} to {target}."),
        ("rollback", "queued") => format!("asked to roll {target} back to {sha}{over_mcp}."),
        ("rollback", "succeeded") => format!("rolled {target} back to {sha}."),
        ("rollback", "failed") if unhealthy => {
            format!("rolled {target} back to {sha}, but it did not pass its health check.")
        }
        ("rollback", _) => format!("couldn't roll {target} back to {sha}."),
        ("server.connect.expire", _) => format!("removed the unused draft {target}."),
        ("server.connect.create", _) => format!("created an install command for {target}."),
        ("server.connect.use", "pending") => format!("reported a different source address for {target}."),
        ("server.found.agree", _) => format!("agreed to the setup of {target}, with what runs there."),
        ("server.connect.confirm", _) => format!("confirmed the address of {target}."),
        ("ssh_key.delete", "failed") => format!("couldn’t remove an SSH key from {target}."),
        ("ssh_key.delete", _) if entry.meta.as_ref().is_some_and(|v| v.get("key").is_some()) => {
            format!("asked to take an SSH key off {target}.")
        }
        ("server.connect.use", "failed") => format!("reported failed setup checks for {target}."),
        ("server.connect.use", _) => format!("connected {target}."),
        ("create_connect_command", "succeeded") => "created a server install command over MCP.".to_owned(),
        ("create_connect_command", _) => "couldn’t create a server install command over MCP.".to_owned(),
        ("server.droplet.create", "queued") => format!("asked for a new droplet for {target}."),
        ("server.droplet.create", "succeeded") => format!("created the droplet for {target}."),
        ("server.droplet.create", _) => format!("couldn’t create the droplet for {target}."),
        ("server.pair.create", _) => format!("put an app server and {target} together."),
        ("server.pair.connect", "succeeded") => format!("connected an app server to {target}."),
        ("server.pair.connect", _) => format!("couldn’t connect an app server to {target}."),
        ("digitalocean.connect", _) => "connected a DigitalOcean account.".to_owned(),
        ("digitalocean.replace", _) => "replaced the DigitalOcean token.".to_owned(),
        ("digitalocean.remove", _) => "removed the DigitalOcean account.".to_owned(),
        ("server.create", _) => format!("added the server {target}."),
        ("server.packages" | "server.restarted", _) => {
            let said = |key: &str| {
                let meta = entry.meta.as_ref();
                meta.and_then(|m| m[key].as_str())
                    .map(|text| format!(" {text}."))
                    .unwrap_or_default()
            };
            let answered = said("answered");
            if entry.action == "server.restarted" {
                format!("saw that {target} was started again.{answered}")
            } else {
                format!("saw an update on {target}:{}{answered}", said("installed"))
            }
        }
        ("server.address", _) => {
            let address = |key: &str| {
                let meta = entry.meta.as_ref();
                meta.and_then(|m| m[key].as_str()).map(str::to_owned)
            };
            let from = address("from").unwrap_or_default();
            match address("to") {
                Some(to) => format!("saw the second address of {target} change from {from} to {to}."),
                None => format!("saw that {target} no longer has the address {from}."),
            }
        }
        ("project.created", _) => format!("created the project {target}."),
        ("project.renamed", _) => format!(
            "renamed the project {} to {target}.",
            entry.meta.as_ref().and_then(|m| m["from"].as_str()).unwrap_or("")
        ),
        ("project.deleted", _) => format!("deleted the project {target}."),
        ("server.moved" | "site.moved", _) => {
            let meta = entry.meta.as_ref();
            let project = meta.and_then(|m| m["project"].as_str()).unwrap_or("another project");
            let what = match (meta.is_some_and(|m| m["names"].is_array()), entry.action.as_str()) {
                (true, _) => target.to_owned(),
                (false, "server.moved") => format!("the server {target}"),
                (false, _) => format!("the site {target}"),
            };
            match meta.and_then(|m| m["sites"].as_u64()) {
                Some(sites) if sites > 0 => format!("moved {what} and {} to {project}.", counted(sites, "site")),
                _ => format!("moved {what} to {project}."),
            }
        }
        ("panel.restored", _) => format!("went back to {target}."),
        ("panel.update", "succeeded") => format!("updated Sokmo to {target}."),
        ("panel.update", "cancelled") => format!("cancelled the update of Sokmo to {target}."),
        ("panel.update", _) => format!("tried to update Sokmo to {target}."),
        ("panel.checks.on", _) => "turned on the check for new versions.".to_owned(),
        ("panel.checks.off", _) => "turned off the check for new versions.".to_owned(),
        ("team.invite", _) => format!("invited someone{as_role}."),
        ("team.invite.cancel", _) => "cancelled an invitation.".to_owned(),
        ("team.join", _) => format!("joined the team{as_role}."),
        ("team.role", _) => format!(
            "changed the role of {target} from {} to {}.",
            role("from").map_or("another role", TeamRole::as_str),
            role("to").map_or("another role", TeamRole::as_str),
        ),
        ("team.remove", _) => format!("removed {target} from the team."),
        ("team.leave", _) => "left the team.".to_owned(),
        ("team.create", _) => format!("created the team {target}."),
        ("server.agent", "succeeded") => format!("switched {target} to the Sokmo agent."),
        ("server.agent", "failed") => format!("couldn’t switch {target} to the Sokmo agent."),
        ("server.agent", _) => format!("requested the Sokmo agent on {target}."),
        ("server.database_install", result) => {
            let said = |key: &str| entry.meta.as_ref().and_then(|meta| meta[key].as_str());
            let what = match (said("program"), said("version")) {
                (Some(program), Some(version)) => format!("{program} {version} on {target}"),
                _ => format!("a database on {target}"),
            };
            match result {
                "started" => format!("asked for {what}."),
                "failed" => format!("couldn’t install {what}."),
                _ => format!("installed {what}."),
            }
        }
        ("server.php_remove", result) => {
            let version = entry.meta.as_ref().and_then(|meta| meta["version"].as_str());
            let what = format!("PHP {} from {target}", version.unwrap_or("version"));
            match result {
                "started" => format!("asked to remove {what}."),
                "failed" => format!("couldn’t remove {what}."),
                _ => format!("removed {what}."),
            }
        }
        ("server.provision", "succeeded") => format!("finished setting up {target}."),
        ("server.provision", "failed") => format!("couldn't finish setting up {target}."),
        ("server.provision", _) => format!("is setting up {target}."),
        (_, _) if let Some(names) = extended("ended") => {
            format!("turned off {names} on {target}, because the time was over.")
        }
        (_, "started") if let Some(names) = extended("again") => format!("asked to try {names} again on {target}."),
        (_, "failed") if let Some(names) = extended("again") => format!("couldn’t bring {names} back on {target}."),
        (_, _) if let Some(names) = extended("again") => format!("brought {names} back on {target}."),
        (_, "started") if let Some(names) = extended("longer") => format!("asked to keep {names} on {target}."),
        (_, "failed") if let Some(names) = extended("longer") => format!("couldn’t keep {names} on {target}."),
        (_, _) if let Some(names) = extended("longer") => format!("keeps {names} on {target}."),
        ("site.delete", "started") => format!("started removing the site {target}."),
        ("backup.delete", "started") => format!("asked to delete a backup of {target}."),
        ("site.delete", "failed") => format!("couldn't remove the site {target}."),
        ("site.delete", "succeeded") if panel_only => format!("removed the site {target} from the panel only."),
        ("site.delete", "succeeded") if entry.meta.as_ref().is_some_and(|meta| meta["number_taken"] == true) => {
            let left = entry.meta.as_ref().is_some_and(|meta| meta["database"] == "left");
            format!(
                "removed the site {target} from the panel. It was not on its server, so nothing was removed there.{}",
                if left {
                    " Its database on another server was not deleted."
                } else {
                    ""
                }
            )
        }
        ("site.delete", "succeeded") => format!("removed the site {target}."),
        ("server.delete", "succeeded") if panel_only => match entry.meta.as_ref().and_then(|m| m["sites"].as_u64()) {
            Some(1) | None => format!("removed the server {target} and its site from the panel only."),
            Some(sites) => format!("removed the server {target} and {sites} sites from the panel only."),
        },
        ("database.revoke", result) => {
            let server = entry
                .meta
                .as_ref()
                .and_then(|m| m["server"].as_str())
                .unwrap_or("its database server");
            if result == "failed" {
                format!(
                    "couldn’t close the database access of {target} on {server}. Its database user may still be there."
                )
            } else {
                format!("closed the database access of {target} on {server}.")
            }
        }
        ("site.rename", _) => format!("renamed the site {target}."),
        ("site.arrival", _) => {
            let how = entry.meta.as_ref().and_then(|meta| meta["to"].as_str());
            format!(
                "chose that visitors of {target} arrive {}.",
                how.unwrap_or("another way")
            )
        }
        ("site.protection", _) => protection_words(entry),
        ("site.build" | "server.composer", _) => build_words(entry),
        ("site.protection.allow" | "site.protection.undo", _) => {
            let values = entry.meta.as_ref().and_then(|meta| meta["values"].as_array());
            let values: Vec<&str> = values.into_iter().flatten().filter_map(Value::as_str).collect();
            let what = match values.as_slice() {
                ["wordpress"] => "WordPress pages".to_owned(),
                ["database_tools"] => "database tools".to_owned(),
                [_] if !may_manage && entry.meta.as_ref().is_some_and(|meta| meta["what"] == "address") => {
                    "a visitor's address".to_owned()
                }
                [one] => (*one).to_owned(),
                more => format!("{} addresses", more.len()),
            };
            let allows = entry.action == "site.protection.allow";
            if entry.meta.as_ref().is_some_and(|meta| meta["check"] == "uploads") {
                return if allows {
                    format!("let {what} of {target} take scripts.")
                } else {
                    format!("stopped {what} of {target} from taking scripts.")
                };
            }
            if allows {
                format!("let the protection of {target} allow {what}.")
            } else {
                format!("stopped the protection of {target} from allowing {what}.")
            }
        }
        ("site.main_domain" | "site.branch" | "site.health_path", result) => {
            let word = |key: &str| {
                let meta = entry.meta.as_ref();
                meta.and_then(|m| m[key].as_str()).unwrap_or("another one").to_owned()
            };
            let (from, to) = (word("from"), word("to"));
            match (entry.action.as_str(), result) {
                ("site.main_domain", "queued") => format!("asked to make {to} the main domain instead of {from}."),
                ("site.main_domain", "succeeded") => format!("changed the main domain from {from} to {to}."),
                ("site.main_domain", _) => format!("couldn’t make {to} the main domain instead of {from}."),
                ("site.branch", _) => format!("changed the branch of {target} from {from} to {to}."),
                _ => format!("changed the health path of {target} from {from} to {to}."),
            }
        }
        (action, _) if action.starts_with("site.domain.") => {
            let domain = entry
                .meta
                .as_ref()
                .and_then(|m| m["domain"].as_str())
                .unwrap_or("a domain");
            match action {
                "site.domain.add" => format!("added the domain {domain} to {target}."),
                "site.domain.remove" => format!("removed the domain {domain} from {target}."),
                _ => format!("changed what the domain {domain} of {target} does."),
            }
        }
        ("site.create", _) => format!("created the site {target}."),
        ("environment.reveal" | "get_env", "succeeded") => {
            let key = entry
                .meta
                .as_ref()
                .and_then(|meta| meta.get("key"))
                .and_then(Value::as_str)
                .unwrap_or("a Config value");
            format!("revealed {key} on {target}{over_mcp}.")
        }
        ("site.database_login", "succeeded") => {
            let copied = entry.meta.as_ref().is_some_and(|meta| meta["how"] == "copied");
            if copied {
                format!("copied the database login of {target}.")
            } else {
                format!("looked at the database password of {target}.")
            }
        }
        ("site.database_login.add" | "site.database_login.remove", result) => {
            let meta = entry.meta.as_ref();
            let who = meta
                .and_then(|meta| meta["login"].as_str())
                .unwrap_or("a person or tool");
            let may = match meta.and_then(|meta| meta["access"].as_str()) {
                Some("write") => "read and change",
                _ => "read",
            };
            match (entry.action.as_str(), result) {
                ("site.database_login.add", "succeeded") => {
                    format!("made a login for {who} to {may} the database of {target}.")
                }
                ("site.database_login.add", _) => format!("couldn’t make a database login for {who} on {target}."),
                (_, "succeeded") => format!("removed the database login of {who} from {target}."),
                _ => format!("couldn’t remove the database login of {who} from {target}."),
            }
        }
        ("site.database_password", result) => match result {
            "started" => format!("asked for a new database password for {target}."),
            "failed" => format!("couldn’t give the database of {target} a new password."),
            _ => format!("gave the database of {target} a new password."),
        },
        ("server.tuning", result) => {
            let meta = entry.meta.as_ref();
            let back = meta.is_some_and(|meta| meta["direction"] == "back");
            match (result, back) {
                ("started", false) => format!("asked to let the sites of {target} reach PostgreSQL directly."),
                ("started", true) => format!("asked for the old way to PostgreSQL on {target}."),
                ("succeeded", false) => format!("let the sites of {target} reach PostgreSQL directly."),
                ("succeeded", true) => format!("brought the old way to PostgreSQL back on {target}."),
                (_, false) => format!("stopped before all sites of {target} reached PostgreSQL directly."),
                (_, true) => format!("stopped before all sites of {target} had the old way to PostgreSQL."),
            }
        }
        ("site.database_way", result) => {
            let network = entry.meta.as_ref().is_some_and(|meta| meta["to"] == "network");
            let way = if network { "over the network" } else { "directly" };
            let back = entry.meta.as_ref().is_some_and(|meta| meta["back"] == true);
            let before = if back { "back" } else { "not in use again" };
            match result {
                "failed" => {
                    format!("tried to let {target} reach its database {way}. Its address from before is {before}.")
                }
                _ => format!("let {target} reach its database {way}."),
            }
        }
        ("environment.show", _) => {
            let key = entry.meta.as_ref().and_then(|meta| meta["key"].as_str());
            format!("made {} readable on {target}.", key.unwrap_or("a setting"))
        }
        ("set_env", "succeeded") => format!("changed the environment of {target}{over_mcp}."),
        ("list_env", "succeeded") => format!("listed the environment keys on {target}{over_mcp}."),
        ("storage.attach", "succeeded") => {
            let site = entry.meta.as_ref().and_then(|meta| meta["site"].as_str());
            format!(
                "attached the storage connection {target} to {}.",
                site.unwrap_or("a site")
            )
        }
        ("backup.plan", _) => {
            let every = entry
                .meta
                .as_ref()
                .and_then(|meta| BackupEvery::deserialize(&meta["every"]).ok())
                .unwrap_or_default();
            match every {
                BackupEvery::Off => format!("turned off the backups of {target}{over_mcp}."),
                _ => format!("set the backups of {target} to {}{over_mcp}.", every.words()),
            }
        }
        ("backup.expire", _) => format!("deleted {target}."),
        ("backup.check", _) => format!("couldn’t open {target}."),
        ("backup.finish", "stopped") => format!("stopped the backup of {target}."),
        ("restore.finish", "succeeded") => format!("restored a backup of {target} into a new database."),
        ("restore.finish", "stopped") => format!("stopped the restore of {target}."),
        ("restore.tested", "succeeded") => format!("tested the newest backup of {target}, and it restores."),
        ("restore.tested", "failed") => format!("tested the newest backup of {target}, and it does not restore."),
        ("restore.tested", _) => format!("did not finish the restore test of {target}."),
        ("site.app_key", _) => format!("saved the app key of {target} in Sokmo."),
        ("site.app_key.keep", _) => format!("kept the app key that the server of {target} has."),
        ("env.update", "queued") => format!("queued an environment update for {target}."),
        ("env.update", "failed") => format!("couldn’t apply the environment for {target}."),
        ("env.update", _) if entry.meta.as_ref().is_some_and(|m| m["restarted"] == true) => {
            format!("restarted {target} and verified its health.")
        }
        ("env.update", _) => format!("saved the environment of {target} without restarting."),
        ("environment.update", _) => format!("changed the environment of {target}."),
        ("oauth.grant", _) => {
            let said = |key: &str| entry.meta.as_ref().and_then(|meta| meta[key].as_str());
            match (said("scope"), said("redirect_host")) {
                (Some(scope), Some(host)) => format!("allowed {target} with {scope} access via {host}."),
                _ => format!("allowed {target}."),
            }
        }
        ("oauth.revoke", _) => format!("disconnected {target}."),
        ("oauth.refresh_reuse", _) => format!("blocked a reused refresh token for {target}."),
        ("token.create", _) => format!("created the access token {target}."),
        ("token.revoke", _) => format!("revoked the access token {target}."),
        ("profile.update", _) => "changed their name.".to_owned(),
        ("password.update", _) => "changed their password.".to_owned(),
        ("account.rescue_link", _) => {
            format!("made a link to open the account of {target} again, from the panel’s server.")
        }
        ("account.rescue", _) if entry.meta.as_ref().is_some_and(|meta| meta["second_factor"] == true) => {
            "set a new password with a link from the panel’s server. Their passkeys and authenticator app were removed."
                .to_owned()
        }
        ("account.rescue", _) => "set a new password with a link from the panel’s server.".to_owned(),
        ("passkey.add", _) => format!("added the passkey {target}."),
        ("passkey.remove", _) => format!("removed the passkey {target}."),
        ("login", _) if entry.meta.as_ref().is_some_and(|meta| meta["method"] == "passkey") => {
            "signed in with a passkey.".to_owned()
        }
        ("device.remember", _) => format!("chose to stay signed in on {target}."),
        ("device.forget", _) => format!("signed out {target}."),
        ("device.reuse", _) => format!("signed out {target}, because an old copy of its sign-in was used."),
        ("sessions.revoke", _) => "signed out everywhere.".to_owned(),
        ("two_factor.enable", _) => "turned on two-factor sign-in.".to_owned(),
        ("two_factor.disable", _) => "turned off two-factor sign-in.".to_owned(),
        ("github.register", "succeeded") => format!("registered the GitHub App {target}."),
        ("github.register", _) => "couldn't register the GitHub App.".to_owned(),
        ("github.install", _) => format!("installed the GitHub App {target}."),
        ("site.setup", "queued") => format!("asked to set up {target} again."),
        ("site.setup", "succeeded") => format!("set up {target} on its server."),
        ("site.setup", "failed") => format!("couldn't set up {target} on its server."),
        ("site.setup", _) => format!("is setting up {target} on its server."),
        ("environment.push", "succeeded") => format!("wrote the new .env of {target} to its server."),
        ("environment.push", _) => format!("couldn't write the .env of {target} to its server."),
        ("daemon.restart", "succeeded") => format!("restarted a process of {target}{over_mcp}."),
        ("daemon.restart", _) => format!("couldn't restart a process of {target}{over_mcp}."),
        // MCP tool calls are logged by tool name.
        ("list_members", _) => format!("listed the team members{over_mcp}."),
        ("list_servers", _) => format!("listed the servers{over_mcp}."),
        ("list_sites", _) => format!("listed the sites{over_mcp}."),
        ("site_status", "succeeded") => format!("checked {target}{over_mcp}."),
        ("deploy_log", "succeeded") => format!("read the deploy log of {target}{over_mcp}."),
        ("app_log", "succeeded") => format!("read the app log of {target}{over_mcp}."),
        ("deploy_site", "succeeded") => format!("started a deploy of {target}{over_mcp}."),
        ("rollback_site", "succeeded") => format!("asked to roll {target} back{over_mcp}."),
        ("run_command", "succeeded") => {
            let command = entry
                .meta
                .as_ref()
                .and_then(|meta| meta.get("command"))
                .and_then(Value::as_str)
                .unwrap_or("an app command");
            format!("ran {command} on {target}{over_mcp}.")
        }
        ("queue_status", "succeeded") => format!("checked the queue on {target}{over_mcp}."),
        ("retry_failed_job" | "site.queue.retry", "succeeded") => format!("retried failed jobs on {target}{over_mcp}."),
        ("site.queue.forget", "succeeded") => format!("deleted a failed job on {target}."),
        ("site.queue.flush", "succeeded") => format!("deleted all failed jobs on {target}."),
        ("restart_daemon", "succeeded") => format!("restarted a process of {target}{over_mcp}."),
        ("deploy_site" | "rollback_site" | "restart_daemon" | "retry_failed_job", "denied") => {
            format!("tried to change {target}{over_mcp}, but its token may only read.")
        }
        (action, result) => match phrase(action) {
            Some((done, tried)) => {
                let words = if matches!(result, "denied" | "failed") {
                    format!("tried to {tried}")
                } else {
                    done.to_owned()
                };
                let target = readable_target(target);
                let space = if target.is_empty() { "" } else { " " };
                format!("{words}{space}{target}{over_mcp}.")
            }
            None => format!("{action} {target} ({result})."),
        },
    }
}

/// An action as what was done and what was tried, both followed by its target.
fn phrase(action: &str) -> Option<(&'static str, &'static str)> {
    Some(match action {
        "agent.configure" => ("configured the agent on", "configure the agent on"),
        "agent.update" => ("updated the agent on", "update the agent on"),
        "app_log" => ("read the app log of", "read the app log of"),
        "create_database" => ("queued database setup for", "queue database setup for"),
        "create_site" => ("created the site", "create the site"),
        "deploy_log" => ("read the deploy log of", "read the deploy log of"),
        "deploy_site" => ("started a deploy of", "deploy"),
        "dns_status" => ("checked the DNS of", "check the DNS of"),
        "get_env" | "environment.reveal" => ("revealed a Config value on", "reveal a Config value on"),
        "inspect_repository" => ("looked into a repository", "look into a repository"),
        "list_branches" => ("listed the branches of", "list the branches of"),
        "list_env" => ("listed the environment keys on", "list the environment keys on"),
        "list_repositories" => ("listed the GitHub repositories", "list the GitHub repositories"),
        "notification_channel.create" => ("added the notification channel", "add the notification channel"),
        "notification_channel.delete" => ("removed the notification channel", "remove the notification channel"),
        "notification_channel.test" => ("asked for a test message to", "ask for a test message to"),
        "notification_channel.update" => ("changed the notification channel", "change the notification channel"),
        "outage.react" => (
            "said \u{201c}I am on it\u{201d} for",
            "say \u{201c}I am on it\u{201d} for",
        ),
        "outage.withdraw" => (
            "is no longer on the outage of",
            "take back \u{201c}I am on it\u{201d} for",
        ),
        "panel.heartbeat.remove" => ("turned off the sign of life to", "turn off the sign of life to"),
        "panel.heartbeat.set" => ("set the sign of life to", "set the sign of life to"),
        "queue_status" => ("checked the queue on", "check the queue on"),
        "restart_daemon" => ("restarted a process of", "restart a process of"),
        "retry_failed_job" | "site.queue.retry" => ("retried failed jobs on", "retry failed jobs on"),
        "rollback_site" => ("asked for a rollback of", "roll back"),
        "run_command" => ("ran an app command on", "run an app command on"),
        "server_metrics" => ("checked the metrics for", "check the metrics for"),
        "server.database_install" => ("installed a database on", "install a database on"),
        "server.database_restart" => ("restarted a database program on", "restart a database program on"),
        "server.database_start" => ("started a database program on", "start a database program on"),
        "server.delete" => ("removed the server", "remove the server"),
        "server.host_key.pin" => ("verified the host key of", "verify the host key of"),
        "server.host_key.reset" => ("removed the host key of", "remove the host key of"),
        "server.postgres_restart" => ("restarted PostgreSQL on", "restart PostgreSQL on"),
        "server.reboot_window" => ("changed the reboot window of", "change the reboot window of"),
        "server.root_key.add" => ("added an SSH key to root on", "add an SSH key to root on"),
        "server.root_key.claim" => (
            "picked their own SSH key on root of",
            "pick their own SSH key on root of",
        ),
        "server.update" => ("changed the settings of", "change the settings of"),
        "server.visitors" | "set_visitors" => (
            "changed what visitors without a site get on",
            "change what visitors without a site get on",
        ),
        "set_arrival" => ("changed how visitors arrive at", "change how visitors arrive at"),
        "get_build" => ("checked the build settings of", "check the build settings of"),
        "set_build" => ("changed the build settings of", "change the build settings of"),
        "get_protection" => ("checked the protection of", "check the protection of"),
        "set_protection" => ("changed the protection of", "change the protection of"),
        "server.risk_accept" => ("accepted a security risk on", "accept a security risk on"),
        "server.risk_change" => (
            "changed an accepted security risk on",
            "change an accepted security risk on",
        ),
        "server.risk_end" => (
            "took back an accepted security risk on",
            "take back an accepted security risk on",
        ),
        "server_security" => ("checked the security of", "check the security of"),
        "server_tuning" => ("checked the tuning of", "check the tuning of"),
        "apply_server_tuning" => ("changed the tuning of", "change the tuning of"),
        "set_env" => ("changed the environment of", "change the environment of"),
        "site.queue.flush" => ("deleted all failed jobs on", "delete all failed jobs on"),
        "site.queue.forget" => ("deleted a failed job on", "delete a failed job on"),
        "site.update" => ("changed the settings of", "change the settings of"),
        "backup.start" => ("asked for a backup of", "ask for a backup of"),
        "backup.finish" => ("backed up", "back up"),
        "backup.download" => ("downloaded a backup of", "download a backup of"),
        "backup.delete" => ("deleted a backup of", "delete a backup of"),
        "restore.start" => ("asked to restore a backup of", "ask to restore a backup of"),
        "restore.finish" => ("restored a backup of", "restore a backup of"),
        "restore.test" => ("asked for a restore test of", "ask for a restore test of"),
        "restore.stop" => ("stopped the restore of a backup of", "stop the restore of a backup of"),
        "restore.switch" => (
            "asked to switch to the restored database of",
            "switch to the restored database of",
        ),
        "restore.switched" => (
            "switched to the restored database of",
            "switch to the restored database of",
        ),
        "restore.back" => (
            "asked to go back to the database from before on",
            "go back to the database from before on",
        ),
        "restore.returned" => (
            "went back to the database from before on",
            "go back to the database from before on",
        ),
        "restore.remove" => ("removed the second database of", "remove the second database of"),
        "restore.removed" => ("removed the second database of", "remove the second database of"),
        "site.app_key.download" => ("downloaded the app key of", "download the app key of"),
        "backup_key.download" => ("downloaded the backup key of", "download the backup key of"),
        "panel_copy.plan" => ("set up the nightly copy of", "set up the nightly copy of"),
        "panel_copy.start" => ("asked for a copy of", "ask for a copy of"),
        "panel_copy.finish" => ("copied", "copy"),
        "recovery_file.download" => ("downloaded the recovery file of", "download the recovery file of"),
        "site_status" => ("checked", "check"),
        "incident.close" => ("resolved an incident on", "resolve an incident on"),
        "incident.delete" => ("deleted an incident on", "delete an incident on"),
        "incident.edit" => ("renamed an incident on", "rename an incident on"),
        "incident.note" => ("added a note to an incident on", "add a note to an incident on"),
        "incident.note.edit" => ("changed a note on an incident on", "change a note on an incident on"),
        "incident.open" => ("opened an incident on", "open an incident on"),
        "site.php" => ("changed the PHP version of", "change the PHP version of"),
        "site.php_extensions" => ("changed the PHP extensions of", "change the PHP extensions of"),
        "site.php_settings" => ("changed the PHP settings of", "change the PHP settings of"),
        "status_page.create" => ("created the status page", "create the status page"),
        "status_page.delete" => ("deleted the status page", "delete the status page"),
        "status_page.domain.remove" => (
            "removed the domain of the status page",
            "remove the domain of the status page",
        ),
        "status_page.domain.set" => ("set the domain of the status page", "set the domain of the status page"),
        "status_page.publish" => ("published the status page", "publish the status page"),
        "status_page.unpublish" => ("unpublished the status page", "unpublish the status page"),
        "status_page.update" => ("changed the status page", "change the status page"),
        "storage.create" => ("added the storage connection", "add the storage connection"),
        "storage.delete" => ("removed the storage connection", "remove the storage connection"),
        "storage.test" => ("tested the storage connection", "use the storage connection"),
        "storage.update" => ("changed the storage connection", "change the storage connection"),
        "ssh_access.grant" => ("granted SSH access to", "grant SSH access to"),
        "ssh_access.revoke" => ("asked to revoke SSH access to", "revoke SSH access to"),
        "ssh_key.claim" => ("saved an SSH key found on", "save an SSH key found on"),
        "ssh_key.create" => ("added the SSH key", "add the SSH key"),
        "ssh_key.delete" => ("removed the SSH key", "remove the SSH key"),
        _ => return None,
    })
}

/// A call can name a site the team does not have. The log then keeps its raw id, such as `site:4`.
fn readable_target(target: &str) -> String {
    match target.split_once(':') {
        Some((kind @ ("site" | "server"), id)) => format!("an unknown {kind} (#{id})"),
        _ => target.to_owned(),
    }
}
