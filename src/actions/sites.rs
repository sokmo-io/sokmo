//! A site's units on its server: restarts and journals.

use laravel::model::update;

use crate::models::{Daemon, DaemonKind, DaemonStatus, Server, Site};
use crate::services::commands;
use crate::services::remote::Connection;
use crate::services::remote::Remote;
use crate::support::redact::Redactor;

/// Restarts one of the site's systemd units and returns its state afterwards, as `systemctl
/// is-active` prints it. The unit's daemon row keeps that state.
pub async fn restart(remote: &dyn Remote, site: &Site, kind: DaemonKind) -> laravel::Result<String> {
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;

    let command = commands::restart_unit(&target, kind, connection.agent())?;
    let restarted = commands::capture(&*connection.runner, &command).await?;
    let state = restarted.last_line().trim().to_owned();
    if !restarted.succeeded {
        return Err(laravel::Error::msg(format!(
            "systemctl restart failed with {}: {}",
            restarted.exit,
            Redactor::for_site(site).redact(&state)
        )));
    }

    if let Some(mut daemon) = Daemon::query()
        .filter(Daemon::site_id.eq(site.id) & Daemon::kind.eq(kind))
        .first()
        .await?
    {
        update!(daemon {
            status: match state.as_str() {
                "active" => DaemonStatus::Active,
                "failed" => DaemonStatus::Failed,
                _ => DaemonStatus::Inactive,
            }
        })
        .await?;
    }

    Ok(state)
}

/// Reads the state of the site's web unit, worker instances and scheduler cron entry over an open
/// connection, and stores it on the site's daemon rows. Workers are `active` only when every
/// instance is, and `failed` when any instance failed.
pub async fn refresh_units(connection: &Connection, site: &Site) -> laravel::Result<()> {
    let target = site.target()?;
    let workers = target.app_units().len().saturating_sub(1);
    let read = commands::capture(&*connection.runner, &commands::unit_states(&target, connection.agent())).await?;
    let lines: Vec<&str> = read.lines.iter().map(|line| line.trim()).collect();
    if !read.succeeded || lines.len() != workers + 2 {
        return Err(laravel::Error::msg(format!(
            "expected {} unit states, got {}",
            workers + 2,
            lines.len()
        )));
    }

    let (web, rest) = lines.split_at(1);
    let (worker_lines, scheduler) = rest.split_at(workers);
    let states = [
        (DaemonKind::Web, status_of(web)),
        (DaemonKind::Worker, status_of(worker_lines)),
        (DaemonKind::Scheduler, status_of(scheduler)),
    ];

    for (kind, status) in states {
        update!(Daemon::query().filter(Daemon::site_id.eq(site.id) & Daemon::kind.eq(kind)) { status }).await?;
    }

    Ok(())
}

/// `Active` when every line is `active`, `Failed` when any is `failed`, otherwise `Inactive`.
/// No lines at all (a site without workers) is `Inactive`.
fn status_of(lines: &[&str]) -> DaemonStatus {
    if lines.contains(&"failed") {
        DaemonStatus::Failed
    } else if !lines.is_empty() && lines.iter().all(|line| *line == "active") {
        DaemonStatus::Active
    } else {
        DaemonStatus::Inactive
    }
}

/// The last `lines` lines of a unit's journal, oldest first, with the site's secrets redacted.
pub async fn journal(remote: &dyn Remote, site: &Site, kind: DaemonKind, lines: u32) -> laravel::Result<Vec<String>> {
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;

    let read = commands::capture(
        &*connection.runner,
        &commands::journal(&target, kind, lines, connection.agent()),
    )
    .await?;
    if !read.succeeded {
        return Err(laravel::Error::msg(format!(
            "journalctl failed with {}: {}",
            read.exit,
            read.last_line()
        )));
    }

    let redactor = Redactor::for_site(site);
    Ok(read
        .lines
        .iter()
        .filter(|line| line.as_str() != "-- No entries --")
        .map(|line| redactor.redact(line))
        .collect())
}
