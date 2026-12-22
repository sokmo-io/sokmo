//! The health scripts in `ops/provision/health` normally run every five minutes and report disk,
//! memory and load, and pending reboots and updates. Each run is one `server_metrics` row, kept
//! for [`METRICS_KEPT_DAYS`] days, and a disk that is filling up alerts the team.

use laravel::model::{create, update};
use laravel::time::{Dates, ToSpan};

use crate::actions;
use crate::config::sokmo::Sokmo;
use crate::jobs::{CollectServerMetrics, ServerUpkeep};
use crate::models::{METRICS_KEPT_DAYS, Server, ServerMetric, ServerStatus, Site};
use crate::notifications;
use crate::services::health_report::{self, Disk, FileSystem, Memory, Reboot, ReportError};
use crate::services::remote::Remote;

/// Less free space than this alerts whatever the percent: a deploy unpacks a release and keeps
/// five.
pub const LOW_FREE_BYTES: i64 = 2_000_000_000;

/// Deletes snapshots older than [`METRICS_KEPT_DAYS`] and queues a collection for each ready
/// server.
pub async fn collect_all() -> laravel::Result<()> {
    let cutoff = laravel::now().minus(METRICS_KEPT_DAYS.days());
    ServerMetric::query()
        .filter(ServerMetric::captured_at.lt(cutoff))
        .delete()
        .await?;

    let servers = Server::query()
        .filter(Server::status.eq(ServerStatus::Ready))
        .filter(Server::next_metrics_at.is_null() | Server::next_metrics_at.le(laravel::now().timestamp()))
        .order_by(Server::id)
        .get()
        .await?;
    for server in servers {
        CollectServerMetrics { server }.dispatch().await?;
    }

    Ok(())
}

/// Runs the three scripts on `server` and stores what they reported. Returns `None` when nothing
/// came back: the server could not be reached, or every script failed. A script that failed or
/// printed something other than the contract leaves its columns empty and its reason in `errors`.
pub async fn collect(server: &Server, remote: &dyn Remote, config: &Sokmo) -> laravel::Result<Option<ServerMetric>> {
    let connection = match remote.connect_for_poll(server).await {
        Ok(connection) => connection,
        Err(error) => {
            record_connection(server, Some(error.to_string())).await?;
            return Ok(None);
        }
    };

    let dir = laravel::config().app.base_path.join("ops/provision/health");
    let mut outputs = Vec::with_capacity(health_report::SCRIPTS.len());
    for (key, file, timeout) in health_report::SCRIPTS {
        let script = health_report::read_script(&dir, file).await?;
        let command = health_report::command(key, file, script, timeout);
        // The first script makes the first SSH connection. Don't retry a dead host
        // for every script, agent operation and site on the server.
        let output = health_report::run(&*connection.runner, &command).await;
        if let Err(ReportError::Connection(reason)) = output {
            record_connection(server, Some(reason)).await?;
            return Ok(None);
        }
        outputs.push((file, output));
    }
    if outputs
        .iter()
        .all(|(_, output)| matches!(output, Err(ReportError::NoExit(_))))
    {
        record_connection(server, Some("SSH returned no exit status for any health check.".into())).await?;
        return Ok(None);
    }
    record_connection(server, None).await?;

    // The same connection reads each site's units, so the site pages show what is running.
    let sites = Site::query()
        .filter(Site::server_id.eq(server.id))
        .order_by(Site::id)
        .get()
        .await?;
    for site in &sites {
        if let Err(error) = Box::pin(actions::releases::poll(&connection, site)).await {
            tracing::warn!(site_id = site.id, %error, "could not read kept releases");
        }
        if let Err(error) = Box::pin(actions::sites::refresh_units(&connection, site)).await {
            tracing::warn!(site_id = site.id, %error, "could not read unit states");
        }
    }
    if let Err(error) = Box::pin(actions::schedulers::check(&connection, &sites)).await {
        tracing::warn!(server_id = server.id, %error, "could not check site schedulers");
    }
    drop(connection);

    let mut errors = Vec::new();
    let mut outputs = outputs.into_iter();
    let disk = parsed(outputs.next(), Disk::parse, &mut errors);
    let memory = parsed(outputs.next(), Memory::parse, &mut errors);
    let reboot = parsed(outputs.next(), Reboot::parse, &mut errors);

    let metric = if disk.is_none() && memory.is_none() && reboot.is_none() {
        tracing::warn!(server_id = server.id, errors = %errors.join("; "), "no health script reported");
        None
    } else {
        Some(store(server, disk.as_ref(), memory.as_ref(), reboot.as_ref(), &errors).await?)
    };

    if let Some(disk) = &disk {
        Box::pin(alert_if_disk_low(server, disk, config.disk_alert_percent)).await;
    }

    let upkeep = ServerUpkeep { server_id: server.id };
    if let Err(error) = upkeep.dispatch().await {
        tracing::warn!(server_id = server.id, %error, "could not queue server upkeep");
    }

    Ok(metric)
}

fn poll_minutes(failures: i32) -> i64 {
    match failures {
        0 => 5,
        1 => 1,
        2 => 2,
        3 => 5,
        4 => 15,
        _ => 30,
    }
}

async fn record_connection(server: &Server, error: Option<String>) -> laravel::Result<()> {
    let now = laravel::now();
    let (failures, since) = if let Some(reason) = &error {
        let failures = server.metrics_failures.saturating_add(1);
        tracing::warn!(server_id = server.id, %reason, failures, "could not connect to collect metrics");
        (failures, Some(server.metrics_failed_at.unwrap_or(now.timestamp())))
    } else {
        (0, None)
    };
    // Match the scheduler's minute boundaries even when the SSH handshake took a few seconds.
    let minute = now.with().second(0).subsec_nanosecond(0).build()?;
    update!(Server::query().filter(Server::id.eq(server.id) & Server::status.eq(ServerStatus::Ready)) {
        metrics_failures: failures,
        metrics_failed_at: since,
        metrics_error: error,
        next_metrics_at: Some(minute.plus(poll_minutes(failures).minutes()).timestamp()),
    })
    .await?;
    Ok(())
}

/// What one script reported, or `None` with its reason added to `errors`.
fn parsed<T>(
    output: Option<(&str, Result<String, ReportError>)>,
    parse: fn(&str) -> Result<T, ReportError>,
    errors: &mut Vec<String>,
) -> Option<T> {
    let (file, result) = output?;
    match result.and_then(|stdout| parse(&stdout)) {
        Ok(report) => Some(report),
        Err(error) => {
            errors.push(format!("{file}: {error}"));
            None
        }
    }
}

async fn store(
    server: &Server,
    disk: Option<&Disk>,
    memory: Option<&Memory>,
    reboot: Option<&Reboot>,
    errors: &[String],
) -> laravel::Result<ServerMetric> {
    let root = disk.map(|disk| &disk.root);
    let home = disk.map(|disk| &disk.home);

    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        root_total_bytes: root.map(|fs| fs.total_bytes),
        root_used_bytes: root.map(|fs| fs.used_bytes),
        root_free_bytes: root.map(|fs| fs.free_bytes),
        root_used_percent: root.map(|fs| fs.used_percent),
        root_inodes_used_percent: root.map(|fs| fs.inodes_used_percent),
        home_total_bytes: home.map(|fs| fs.total_bytes),
        home_used_bytes: home.map(|fs| fs.used_bytes),
        home_free_bytes: home.map(|fs| fs.free_bytes),
        home_used_percent: home.map(|fs| fs.used_percent),
        home_inodes_used_percent: home.map(|fs| fs.inodes_used_percent),
        home_same_fs: disk.map(|disk| disk.home_same_fs),
        mem_total_bytes: memory.map(|m| m.mem_total_bytes),
        mem_used_bytes: memory.map(|m| m.mem_used_bytes),
        mem_available_bytes: memory.map(|m| m.mem_available_bytes),
        mem_used_percent: memory.map(|m| m.mem_used_percent),
        swap_total_bytes: memory.map(|m| m.swap_total_bytes),
        swap_used_bytes: memory.map(|m| m.swap_used_bytes),
        swap_used_percent: memory.map(|m| m.swap_used_percent),
        load_1m: memory.map(|m| m.load_1m),
        load_5m: memory.map(|m| m.load_5m),
        load_15m: memory.map(|m| m.load_15m),
        cpus: memory.map(|m| m.cpus),
        reboot_required: reboot.map(|r| r.reboot_required),
        reboot_required_packages: reboot.map(|r| r.reboot_required_packages.clone()),
        kernel_running: reboot.map(|r| r.kernel_running.clone()),
        updates_pending: reboot.and_then(|r| r.updates_pending),
        security_updates_pending: reboot.and_then(|r| r.security_updates_pending),
        services_need_restart: reboot.and_then(|r| r.services_need_restart),
        uptime_seconds: reboot.map(|r| r.uptime_seconds),
        errors: (!errors.is_empty()).then(|| errors.join("\n")),
    })
    .await
}

/// Alerts when `/` (or `/home`, on a file system of its own) is at least `threshold` percent full
/// or has less than [`LOW_FREE_BYTES`] free. The alert names the fuller of the two. A failed alert
/// is logged; the snapshot is already stored.
async fn alert_if_disk_low(server: &Server, disk: &Disk, threshold: u8) {
    let threshold = i16::from(threshold.clamp(1, 100));
    let mut file_systems: Vec<&FileSystem> = vec![&disk.root];
    if !disk.home_same_fs {
        file_systems.push(&disk.home);
    }

    let low = file_systems
        .into_iter()
        .filter(|fs| fs.used_percent >= threshold || fs.free_bytes < LOW_FREE_BYTES)
        .max_by_key(|fs| (fs.used_percent, -fs.free_bytes));
    let Some(fs) = low else {
        return;
    };

    let used_percent = u8::try_from(fs.used_percent).unwrap_or(100);
    let free_bytes = u64::try_from(fs.free_bytes).unwrap_or_default();
    if let Err(error) = notifications::server_disk_low(server, used_percent, free_bytes).await {
        tracing::error!(server_id = server.id, %error, "could not queue the disk alert");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn retries_level_off_at_half_an_hour() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6, i32::MAX].map(super::poll_minutes),
            [5, 1, 2, 5, 15, 30, 30, 30]
        );
    }
}
