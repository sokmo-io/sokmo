use std::collections::HashMap;

use laravel::db;
use laravel::model::update;
use laravel::time::Timestamp;

use crate::models::{Daemon, DaemonKind, SetupStatus, Site};
use crate::notifications;
use crate::services::remote::Connection;
use crate::services::scheduler_report::{self, Heartbeat};

pub async fn check(connection: &Connection, sites: &[Site]) -> laravel::Result<()> {
    let deployed = sites
        .iter()
        .filter(|site| site.current_release_id.is_some() && site.setup_status == SetupStatus::Ok && !site.removing());
    let (mut sites, mut targets) = (Vec::new(), Vec::new());
    for site in deployed {
        match site.target() {
            Ok(target) => {
                sites.push(site);
                targets.push(target);
            }
            Err(error) => tracing::warn!(site_id = site.id, %error, "could not name the scheduler"),
        }
    }
    if sites.is_empty() {
        return Ok(());
    }
    let now = laravel::now().timestamp();
    let reports = scheduler_report::read(&*connection.runner, &targets, now).await?;
    let daemons: HashMap<_, _> = Daemon::query()
        .filter(Daemon::kind.eq(DaemonKind::Scheduler))
        .filter(Daemon::site_id.is_in(sites.iter().map(|site| site.id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|daemon| (daemon.site_id, daemon))
        .collect();

    for (site, report) in sites.into_iter().zip(reports) {
        if let Some(daemon) = daemons.get(&site.id)
            && let Err(error) = record(site, daemon, report, now).await
        {
            tracing::warn!(site_id = site.id, %error, "could not record scheduler check");
        }
    }
    Ok(())
}

async fn record(site: &Site, daemon: &Daemon, report: Heartbeat, now: Timestamp) -> laravel::Result<()> {
    let last_run_at = report.last_run_at.or(daemon.last_run_at);
    // A restarted timer is a fresh start, but only a run ends an incident.
    let silent_checks = if report.silent || (daemon.stopped_at.is_some() && !report.ran) {
        daemon.silent_checks.saturating_add(1)
    } else {
        0
    };
    let stopped_at = (silent_checks >= 2).then_some(daemon.stopped_at.unwrap_or(now));

    let row = Daemon::query()
        .filter(Daemon::id.eq(daemon.id) & Daemon::silent_checks.eq(daemon.silent_checks))
        .filter(Daemon::checked_at.is_null() | Daemon::checked_at.le(now));
    let row = match daemon.stopped_at {
        Some(at) => row.filter(Daemon::stopped_at.eq(at)),
        None => row.filter(Daemon::stopped_at.is_null()),
    };
    db::transaction(async |_| {
        let changed = update!(row {
            last_run_at,
            last_run_failed: report.failed.or(daemon.last_run_failed),
            checked_at: now,
            silent_checks,
            stopped_at,
        })
        .await?;

        if changed == 1 && stopped_at.is_some() != daemon.stopped_at.is_some() {
            notifications::notify(notifications::scheduler_status(site, stopped_at.is_some(), last_run_at)).await?;
        }
        Ok(())
    })
    .await
}
