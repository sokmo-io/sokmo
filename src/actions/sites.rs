//! A site's units on its server: restarts and journals.

use laravel::model::update;

use crate::models::{Daemon, DaemonKind, DaemonStatus, Server, Site};
use crate::services::commands;
use crate::services::remote::Remote;
use crate::support::redact::Redactor;

/// Restarts one of the site's systemd units and returns its state afterwards, as `systemctl
/// is-active` prints it. The unit's daemon row keeps that state.
pub async fn restart(remote: &dyn Remote, site: &Site, kind: DaemonKind) -> laravel::Result<String> {
    let target = site.target()?;
    let command = commands::restart_unit(&target, kind)?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;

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

/// The last `lines` lines of a unit's journal, oldest first, with the site's secrets redacted.
pub async fn journal(remote: &dyn Remote, site: &Site, kind: DaemonKind, lines: u32) -> laravel::Result<Vec<String>> {
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;

    let read = commands::capture(&*connection.runner, &commands::journal(&target, kind, lines)).await?;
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
