//! One alert when Sokmo cannot reach a server over SSH, and one message when it can again and that stayed so.
//!
//! Sites are checked every minute and servers every five, so a dead server first shows as failing
//! sites. The first failure asks for a server check, and the site's own alert waits for the answer:
//! the team hears about the server once instead of about each site on it.

use laravel::db;
use laravel::model::update;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::{Server, ServerStatus, Site, SiteStatus};
use crate::notifications::{
    Answered, EventType, NotificationSettings, SiteMonitor, Subject, notify, notify_others, notify_with,
    outage_answered, outage_failed, server_down, server_recovered,
};

/// How many SSH checks in a row must fail. The retries make this about three minutes.
const DOWN_AFTER_POLLS: i32 = 3;
/// A server check this late means nobody is checking, so site alerts stop waiting for it.
const POLL_OVERDUE_MINUTES: i64 = 5;

/// Opens or closes the server's incident after a check. `since` is when the checks began to fail.
/// Call it inside the transaction that locked and updated `server`, so the message and the state
/// are saved together.
pub async fn observe(server: &mut Server, since: Timestamp) -> laravel::Result<()> {
    let checked_at = laravel::now().timestamp();
    if server.down_alerted_at.is_none() && server.metrics_failures >= DOWN_AFTER_POLLS {
        let sites = down_with(server).await?;
        update!(server {
            down_alerted_at: laravel::now(),
            down_with_sites: !sites.is_empty(),
        })
        .await?;
        outage_failed(Subject::Server(server), since, checked_at).await?;
        Box::pin(notify(server_down(server, since, &sites))).await?;
    } else if server.down_alerted_at.is_some() && server.metrics_failures > 0 {
        outage_failed(Subject::Server(server), since, checked_at).await?;
        // It answered in between and went away again. The sites that go down with it now wait for it too.
        if server.metrics_failures <= DOWN_AFTER_POLLS {
            update!(server {
                down_alerted_at: laravel::now()
            })
            .await?;
        }
        name_sites(server).await?;
    } else if server.down_alerted_at.is_some() && server.metrics_failures == 0 {
        let ended = match outage_answered(Subject::Server(server), checked_at).await? {
            // Its sites wait with it: what fails now most likely still starts.
            Answered::NotYet => return Ok(()),
            Answered::Over(ended) => Some(ended),
            Answered::Nothing => None,
        };
        let with_sites = server.down_with_sites;
        // Sites start after SSH does. Those still failing get a fresh run of checks, then their own alert. What began to
        // fail while the server answered has another reason, and keeps its count.
        let answers_since = ended
            .as_ref()
            .map_or_else(|| laravel::now().timestamp(), |ended| ended.at);
        let sites = Site::query()
            .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
            .select_column(Site::id);
        update!(SiteMonitor::query()
            .filter(SiteMonitor::site_id.is_in(sites) & SiteMonitor::down_since.is_null())
            .filter(SiteMonitor::failing_since.lt(answers_since)) {
            consecutive_failures: 0,
            failing_since: None::<Timestamp>,
        })
        .await?;
        update!(server {
            down_alerted_at: None::<Timestamp>,
            down_with_sites: false,
            metrics_failed_at: None::<Timestamp>,
        })
        .await?;
        let notice = server_recovered(server, ended.as_deref(), with_sites);
        let told = ended.map(|ended| ended.told).unwrap_or_default();
        Box::pin(notify_with(notice, &told)).await?;
    }
    Ok(())
}

/// The first alert named no site, so who follows only sites did not hear it. They hear it once, when a site has failed
/// often enough. Call it in a transaction, with `server` locked.
async fn name_sites(server: &mut Server) -> laravel::Result<()> {
    if server.down_with_sites {
        return Ok(());
    }
    let sites = quiet_for(server).await?;
    if sites.is_empty() {
        return Ok(());
    }
    update!(server { down_with_sites: true }).await?;
    let since = server.metrics_failed_at.unwrap_or_else(|| laravel::now().timestamp());
    let mut notice = server_down(server, since, &sites);
    notice.event = EventType::SiteDown;
    notice.also = None;
    Box::pin(notify_others(notice, EventType::ServerDown)).await
}

/// `site` failed often enough for an alert, and stays quiet because of its server. That one is asked only every five
/// minutes while it is away, and the site can be back before then.
pub async fn site_stays_quiet(site: &Site) -> laravel::Result<()> {
    let unheard = Server::query()
        .filter(Server::known_names())
        .filter(Server::id.is_in(servers_of(site)) & Server::down_with_sites.eq(false))
        .filter(Server::down_alerted_at.is_not_null() & Server::metrics_failures.gt(0));
    for id in unheard.order_by(Server::id).pluck(Server::id).await? {
        db::transaction(async |_| match Server::query().lock_for_update().find(id).await? {
            Some(mut server) if server.down_alerted_at.is_some() && server.metrics_failures > 0 => {
                name_sites(&mut server).await
            }
            _ => Ok(()),
        })
        .await?;
    }
    Ok(())
}

/// The domains of the sites on it, or with their database on it, that are down too.
async fn down_with(server: &Server) -> laravel::Result<Vec<String>> {
    Site::query()
        .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
        .filter(Site::status.eq(SiteStatus::Down))
        .order_by(Site::domain)
        .pluck(Site::domain)
        .await
}

/// The domains of the sites that failed enough checks for an alert of their own, and have none because this server
/// explains them.
async fn quiet_for(server: &Server) -> laravel::Result<Vec<String>> {
    let threshold = NotificationSettings::current().down_after_checks.max(1);
    let waiting = SiteMonitor::query()
        .filter(SiteMonitor::down_since.is_null() & SiteMonitor::failing_since.le(server.down_alerted_at))
        .filter(SiteMonitor::consecutive_failures.ge(i32::try_from(threshold).unwrap_or(i32::MAX)))
        .select_column(SiteMonitor::site_id);
    Site::query()
        .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
        .filter(Site::status.eq(SiteStatus::Down) & Site::id.is_in(waiting))
        .order_by(Site::domain)
        .pluck(Site::domain)
        .await
}

/// Asks for a check of the servers `site` runs on within a minute, unless one is failing already.
pub async fn check_soon(site: &Site) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    update!(Server::query()
        .filter(Server::id.is_in(servers_of(site)) & Server::with_status(ServerStatus::Ready))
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
        .filter(Server::id.is_in(servers_of(site)) & Server::with_status(ServerStatus::Ready))
        .get()
        .await?;
    Ok(servers.iter().any(|server| {
        if let Some(alerted_at) = server.down_alerted_at {
            if failing_since <= alerted_at {
                return true;
            }
            // A site that fails later was up without SSH, so the server's alert did not cover it.
            if server.metrics_failures > 0 {
                return false;
            }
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
