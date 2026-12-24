//! One alert when Sokmo cannot reach a server over SSH, and one message when it can again.
//!
//! Sites are checked every minute and servers every five, so a dead server first shows as failing
//! sites. The first failure asks for a server check, and the site's own alert waits for the answer:
//! the team hears about the server once instead of about each site on it.

use laravel::model::update;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::{Server, ServerStatus, Site, SiteStatus};
use crate::notifications::{
    SiteMonitor, Subject, notify, notify_with, outage_ended, outage_failed, outage_lasted, server_down,
    server_recovered,
};

/// How many SSH checks in a row must fail. The retries make this about three minutes.
const DOWN_AFTER_POLLS: i32 = 3;
/// A server check this late means nobody is checking, so site alerts stop waiting for it.
const POLL_OVERDUE_MINUTES: i64 = 5;

/// Opens or closes the server's incident after a check. `since` is when the checks began to fail.
/// Call it inside the transaction that locked and updated `server`, so the message and the state
/// are saved together.
pub async fn observe(server: &mut Server, since: Timestamp) -> laravel::Result<()> {
    if server.down_alerted_at.is_none() && server.metrics_failures >= DOWN_AFTER_POLLS {
        let sites = Site::query()
            .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
            .filter(Site::status.eq(SiteStatus::Down))
            .order_by(Site::domain)
            .pluck(Site::domain)
            .await?;
        update!(server {
            down_alerted_at: laravel::now(),
            down_with_sites: !sites.is_empty(),
        })
        .await?;
        outage_failed(Subject::Server(server), since).await?;
        Box::pin(notify(server_down(server, since, &sites))).await?;
    } else if server.down_alerted_at.is_some() && server.metrics_failures > 0 {
        outage_failed(Subject::Server(server), since).await?;
    } else if server.down_alerted_at.is_some() && server.metrics_failures == 0 {
        let with_sites = server.down_with_sites;
        // Sites start after SSH does. Those still failing get a fresh run of checks, then their own alert.
        let sites = Site::query()
            .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
            .select_column(Site::id);
        update!(SiteMonitor::query()
            .filter(SiteMonitor::site_id.is_in(sites) & SiteMonitor::down_since.is_null()) {
            consecutive_failures: 0,
            failing_since: None::<Timestamp>,
        })
        .await?;
        update!(server {
            down_alerted_at: None::<Timestamp>,
            down_with_sites: false,
        })
        .await?;
        let lasted = outage_lasted(Subject::Server(server)).await?;
        let told = outage_ended(Subject::Server(server)).await?;
        let notice = server_recovered(server, lasted.as_deref(), with_sites);
        Box::pin(notify_with(notice, &told)).await?;
    }
    Ok(())
}

/// Asks for a check of the servers `site` runs on within a minute, unless one is failing already.
pub async fn check_soon(site: &Site) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    update!(Server::query()
        .filter(Server::id.is_in(servers_of(site)) & Server::status.eq(ServerStatus::Ready))
        .filter(Server::metrics_failures.eq(0))
        .filter(Server::next_metrics_at.is_null() | Server::next_metrics_at.gt(now)) {
        next_metrics_at: now,
    })
    .await?;
    Ok(())
}

/// Whether a site that began to fail at `failing_since` should stay quiet, because its server or its
/// database server is down too or is being checked.
pub async fn explains(site: &Site, failing_since: Timestamp) -> laravel::Result<bool> {
    let overdue = laravel::now().minus(POLL_OVERDUE_MINUTES.minutes()).timestamp();
    let servers = Server::query()
        .filter(Server::id.is_in(servers_of(site)) & Server::status.eq(ServerStatus::Ready))
        .get()
        .await?;
    Ok(servers.iter().any(|server| {
        if let Some(alerted_at) = server.down_alerted_at {
            // A site that fails later was up without SSH, so the server's alert did not cover it.
            return failing_since <= alerted_at;
        }
        server.next_metrics_at.is_some_and(|due| due >= overdue)
            && (server.metrics_failures > 0 || server.reached_at.is_some_and(|at| at < failing_since))
    }))
}

/// The server that runs the site and the one that holds its database.
fn servers_of(site: &Site) -> Vec<u64> {
    [Some(site.server_id), site.database_server_id]
        .into_iter()
        .flatten()
        .collect()
}
