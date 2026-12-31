//! The health scripts in `ops/provision/health` normally run every five minutes and report disk,
//! memory and load, and pending reboots and updates. Each run is one `server_metrics` row, kept
//! for [`METRICS_KEPT_DAYS`] days, and can start or settle a resource alert.

use std::time::{Duration, Instant};

use laravel::cache;
use laravel::db;
use laravel::model::{create, update};
use laravel::time::{Dates, ToSpan};

use crate::actions;
use crate::config::sokmo::Sokmo;
use crate::jobs::{CollectServerMetrics, ServerUpkeep};
use crate::models::{CheckState, METRICS_KEPT_DAYS, Server, ServerMetric, ServerStatus, Site};
use crate::services::health_report::{self, Disk, Memory, Reboot, ReportError};
use crate::services::remote::{Connection, Remote};

/// How long one run asks the sites of a server for their releases. The job may take twice as long.
const RELEASES_TIME: Duration = Duration::from_secs(120);

/// How many sites one command asks for.
const RELEASES_OF_SITES: usize = 50;

/// Deletes snapshots older than [`METRICS_KEPT_DAYS`] and queues a collection for each ready
/// server.
pub async fn collect_all() -> laravel::Result<()> {
    let cutoff = laravel::now().minus(METRICS_KEPT_DAYS.days());
    ServerMetric::query()
        .filter(ServerMetric::captured_at.lt(cutoff))
        .delete()
        .await?;

    let servers = Server::query()
        .filter(Server::with_status(ServerStatus::Ready))
        .filter(Server::next_metrics_at.is_null() | Server::next_metrics_at.le(laravel::now().timestamp()))
        .order_by(Server::id)
        .get()
        .await?;
    for server in servers {
        CollectServerMetrics { server }.dispatch().await?;
    }

    Ok(())
}

/// Checks one server now, because a person repaired it. It is the check of the schedule, only sooner. One that is due
/// already is the answer to this too: it runs, or the schedule starts it as soon as the queue takes another.
pub async fn check_now(server: &Server) -> laravel::Result<()> {
    db::transaction(async |_| {
        let mut server = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if !server.known() || server.status != ServerStatus::Ready || server.check_state() != CheckState::Planned {
            return Ok(());
        }
        update!(server {
            next_metrics_at: Some(laravel::now().timestamp())
        })
        .await?;
        CollectServerMetrics { server }.dispatch().await?;
        Ok(())
    })
    .await
}

/// Runs the three scripts on `server` and stores what they reported. Returns `None` when nothing
/// came back: the server could not be reached, or every script failed. A script that failed or
/// printed something other than the contract leaves its columns empty and its reason in `errors`.
pub async fn collect(server: &Server, remote: &dyn Remote, config: &Sokmo) -> laravel::Result<Option<ServerMetric>> {
    let connection = match remote.connect_for_poll(server).await {
        Ok(connection) => connection,
        Err(error) => {
            record_connection(server, remote, Some(error.to_string())).await?;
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
            record_connection(server, remote, Some(reason)).await?;
            return Ok(None);
        }
        outputs.push((file, output));
    }
    if outputs
        .iter()
        .all(|(_, output)| matches!(output, Err(ReportError::NoExit(_))))
    {
        record_connection(
            server,
            remote,
            Some("SSH returned no exit status for any health check.".into()),
        )
        .await?;
        return Ok(None);
    }
    if !record_connection(server, remote, None).await? {
        return Ok(None);
    }
    // Before the sites: with hundreds of them this job can end at its time limit.
    let upkeep = ServerUpkeep { server_id: server.id };
    if let Err(error) = upkeep.dispatch().await {
        tracing::warn!(server_id = server.id, %error, "could not queue server upkeep");
    }

    let mut errors = Vec::new();
    let mut outputs = outputs.into_iter();
    let disk = parsed(outputs.next(), Disk::parse, &mut errors);
    let memory = parsed(outputs.next(), Memory::parse, &mut errors);
    let reboot = parsed(outputs.next(), Reboot::parse, &mut errors);

    if let Some(report) = &reboot {
        keep_system(server, report).await?;
    }
    let metric = if disk.is_none() && memory.is_none() && reboot.is_none() {
        tracing::warn!(server_id = server.id, errors = %errors.join("; "), "no health script reported");
        None
    } else {
        Some(store(server, disk.as_ref(), memory.as_ref(), reboot.as_ref(), &errors).await?)
    };

    if let Some(reading) = &metric
        && let Err(error) = Box::pin(actions::metric_alerts::observe(reading, config.disk_alert_percent)).await
    {
        tracing::error!(server_id = server.id, %error, "could not record metric alerts");
    }

    if let Err(error) = Box::pin(ask_what_changed(&connection, server)).await {
        tracing::warn!(server_id = server.id, %error, "could not read what changed on the server");
    }

    // The same connection reads the sites' units, so the site pages show what is running.
    let sites = Site::query()
        .filter(Site::server_id.eq(server.id))
        .order_by(Site::id)
        .get()
        .await?;
    Box::pin(actions::sites::refresh_all_units(&connection, sites.clone())).await;
    if let Err(error) = Box::pin(actions::schedulers::check(&connection, &sites)).await {
        tracing::warn!(server_id = server.id, %error, "could not check site schedulers");
    }

    Box::pin(actions::site_redis::watch(&connection, server, &sites)).await;
    // An address that does not answer takes a few seconds.
    if let Some(report) = &reboot
        && let Err(error) = Box::pin(actions::server_addresses::follow(server, report, remote)).await
    {
        tracing::warn!(server_id = server.id, %error, "could not check the second address");
    }
    Box::pin(read_releases(&connection, server, sites)).await;

    Ok(metric)
}

/// Each site once an hour, last and for a limited time: a deploy reads its own list, so this only finds what
/// somebody removed by hand. The next run goes on after the sites that this one reached, also when the job
/// was stopped there.
async fn read_releases(connection: &Connection, server: &Server, sites: Vec<Site>) {
    let until = Instant::now() + RELEASES_TIME;
    let key = format!("server:{}:releases-of-site", server.id);
    let mut sites = actions::releases::not_read_lately(sites).await;
    begin_after_last(&key, &mut sites).await;
    for sites in sites.chunks(RELEASES_OF_SITES) {
        if Instant::now() >= until {
            break;
        }
        if let Some(last) = sites.last() {
            reached(&key, last).await;
        }
        if let Err(error) = Box::pin(actions::releases::poll(connection, sites)).await {
            tracing::warn!(server_id = server.id, %error, "could not read kept releases");
        }
    }
}

/// Puts the sites that follow the last one of [`reached`] first. They come in the order of their ids.
pub(super) async fn begin_after_last(key: &str, sites: &mut [Site]) {
    let last = cache::get::<u64>(key).await.ok().flatten().unwrap_or_default();
    let next = sites.partition_point(|site| site.id <= last);
    sites.rotate_left(next);
}

/// Call it before the site is asked. When the cache does not work, each run begins with the first site.
pub(super) async fn reached(key: &str, site: &Site) {
    let _ = cache::put(key, site.id, 1.day()).await;
}

/// A site that just began to fail waits for this answer, and the upkeep that also reads it can be busy
/// with another server for a long time.
async fn ask_what_changed(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !actions::server_changes::wanted(server).await? {
        return Ok(());
    }
    actions::updates::refresh(connection, server).await?;
    if actions::server_changes::at_work(server).await? {
        actions::server_changes::ask_again(server).await?;
    }
    Ok(())
}

/// Quick retries tell a short break from a dead server, and one that is back from one that comes and goes. A dead one
/// costs a few seconds per check, so it keeps the normal pace and its return shows within five minutes.
fn poll_minutes(failures: i32, told_down: bool) -> i64 {
    match failures {
        0 if told_down => 1,
        1 => 1,
        2 => 2,
        _ => 5,
    }
}

/// Returns `false` when the host key changed since `server` was read. The result is about the key before, so it counts
/// for nothing, and the check stays due for the new key. It counts for nothing too on a server that this version does
/// not know.
async fn record_connection(server: &Server, remote: &dyn Remote, error: Option<String>) -> laravel::Result<bool> {
    if !server.known() {
        return Ok(false);
    }
    let used = server.host_key_fingerprint.as_ref();
    // One failure is noise, unless the server just came back. From the second on, make sure the panel itself is online
    // before blaming the server.
    let told_down = server.down_alerted_at.is_some();
    let offline = error.is_some() && told_down == (server.metrics_failures == 0) && !remote.panel_online().await;
    let now = laravel::now();
    // Match the scheduler's minute boundaries even when the SSH handshake took a few seconds.
    let minute = now.with().second(0).subsec_nanosecond(0).build()?;

    db::transaction(async |_| {
        let Some(mut server) = Server::query()
            .filter(Server::with_status(ServerStatus::Ready))
            .lock_for_update()
            .find(server.id)
            .await?
        else {
            return Ok(true);
        };
        if server.host_key_fingerprint.as_ref() != used {
            update!(server {
                next_metrics_at: Some(now.timestamp())
            })
            .await?;
            return Ok(false);
        }
        // After good checks that were not enough, this is still the start of the run before them.
        let since = server.metrics_failed_at.unwrap_or(now.timestamp());
        let failures = match &error {
            None => 0,
            Some(_) if offline => server.metrics_failures,
            Some(_) => server.metrics_failures.saturating_add(1),
        };
        if let Some(reason) = &error {
            tracing::warn!(server_id = server.id, %reason, failures, offline, "could not connect to collect metrics");
        }
        update!(server {
            metrics_failures: failures,
            // For the pages, the run of now. The outage that the team was told about keeps its own start.
            metrics_failed_at: if failures > 0 && server.metrics_failures == 0 {
                Some(now.timestamp())
            } else if error.is_some() || server.down_alerted_at.is_some() {
                Some(since)
            } else {
                None
            },
            reached_at: if error.is_none() {
                Some(now.timestamp())
            } else {
                server.reached_at
            },
            metrics_error: error.clone(),
            next_metrics_at: Some(
                minute
                    .plus(poll_minutes(failures, server.down_alerted_at.is_some()).minutes())
                    .timestamp()
            ),
        })
        .await?;
        // This says nothing about the server.
        if !offline {
            Box::pin(actions::server_alerts::observe(&mut server, since)).await?;
        }
        Ok(true)
    })
    .await
}

/// An older agent does not say these, and that does not make them unknown again.
async fn keep_system(server: &Server, report: &Reboot) -> laravel::Result<()> {
    let os_version = report.os_version.as_ref().or(server.os_version.as_ref());
    let region = report.region.as_ref().or(server.region.as_ref());
    if os_version != server.os_version.as_ref() || region != server.region.as_ref() {
        Server::query()
            .filter(Server::id.eq(server.id))
            .update()
            .os_version(os_version)
            .region(region)
            .await?;
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn retries_are_quick_then_keep_the_normal_pace() {
        let of = |told_down| move |failures| super::poll_minutes(failures, told_down);
        assert_eq!([0, 1, 2, 3, 4, i32::MAX].map(of(false)), [5, 1, 2, 5, 5, 5]);
        assert_eq!([0, 1, 2, 3, 4, i32::MAX].map(of(true)), [1, 1, 2, 5, 5, 5]);
    }
}
