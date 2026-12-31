//! The list of Cloudflare's networks: read once a day, checked, and given to the servers that need it. A
//! server has it in one file, so a new list changes no site. See
//! `docs/decisions/0032-visitors-behind-a-proxy.md`.

use std::time::Duration;

use laravel::cache;
use laravel::db::Json;
use laravel::http::client;
use laravel::model::update;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use sha2::{Digest, Sha256};
use sokmo_engine::agent;
use sokmo_engine::arrival::{ARRIVAL_AGENT, Arrival, CLOUDFLARE_LIMIT, CLOUDFLARE_URL, CloudflareNetworks};
use tokio::time::timeout;

use super::log_sources::has_agent;
use crate::models::{CloudflareList, Server, ServerStatus, Site};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};

const TIMEOUT: Duration = Duration::from_secs(15);
/// Every hour. The list is a day old at most, and a server that did not answer is asked again.
pub async fn keep_current(remote: &dyn Remote) -> laravel::Result<()> {
    let servers = Site::query()
        .filter(Site::arrival.eq(Json(Arrival::Cloudflare)) & Site::removing_at.is_null())
        .distinct()
        .pluck(Site::server_id)
        .await?;
    if servers.is_empty() {
        return Ok(());
    }
    let mut list = CloudflareList::current().await?;
    if list.checked_at.is_none_or(|at| at.plus(23.hours()).is_past()) {
        refresh(&mut list).await?;
    }
    let servers = Server::query()
        .filter(Server::id.is_in(servers) & Server::with_status(ServerStatus::Ready))
        .get()
        .await?;
    for server in servers {
        if !due(&list, &server) {
            continue;
        }
        let given = async {
            let connection = remote.connect(&server).await?;
            give(&connection, server.id).await
        };
        if let Err(error) = Box::pin(given).await {
            tracing::warn!(server_id = server.id, %error, "could not give the server Cloudflare's networks");
        }
    }
    Ok(())
}

/// Reads the newest list. A bad one is remembered as a problem, and the one before stays.
async fn refresh(list: &mut CloudflareList) -> laravel::Result<()> {
    let before = list.list();
    let found = match published(CLOUDFLARE_URL).await {
        Ok(found) => found
            .follows(&before)
            .map(|()| found)
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    match found {
        Ok(found) => {
            update!(list {
                networks: Some(Json(found)),
                checked_at: laravel::now(),
                problem: None::<String>,
            })
            .await?;
        }
        Err(problem) => {
            tracing::warn!(%problem, "kept the old list of Cloudflare's networks");
            update!(list { problem: Some(problem) }).await?;
        }
    }
    Ok(())
}

pub async fn published(url: &str) -> laravel::Result<CloudflareNetworks> {
    // The streaming client's own timeout resets for each chunk.
    timeout(TIMEOUT, async {
        let answer = client::get(url).header("User-Agent", "sokmo").stream().await?;
        if !answer.successful() {
            return Err(laravel::Error::msg(format!(
                "the list answered HTTP {}",
                answer.status().as_u16()
            )));
        }
        let mut chunks = answer.chunks();
        let mut body = Vec::new();
        while let Some(chunk) = chunks.try_next().await? {
            body.extend_from_slice(&chunk);
            if body.len() > CLOUDFLARE_LIMIT {
                return Err(laravel::Error::msg("the list is too long"));
            }
        }
        Ok(CloudflareNetworks::published(&body)?)
    })
    .await
    .map_err(|_| laravel::Error::msg("the list did not come in time"))?
}

fn version(networks: &CloudflareNetworks) -> String {
    let mut hash = Sha256::new();
    for network in networks.all() {
        hash.update(format!("{network}\n"));
    }
    hex::encode(hash.finalize())[..16].to_owned()
}

/// Until a newer list came, the agent's own is as good.
fn due(list: &CloudflareList, server: &Server) -> bool {
    has_agent(server, ARRIVAL_AGENT)
        && list
            .networks
            .as_ref()
            .is_some_and(|networks| server.cloudflare_list.as_deref() != Some(version(&networks.0).as_str()))
}

/// Gives a server the newest list when it does not have it. One at a time, so that an older list never
/// lands after a newer one.
async fn give(connection: &Connection, server_id: u64) -> laravel::Result<()> {
    cache::lock(&format!("server:cloudflare:{server_id}"), 4.minutes())?
        .block(2.minutes())
        .get(async || {
            let mut server = Server::find_or_fail(server_id).await?;
            let list = CloudflareList::current().await?;
            if !due(&list, &server) {
                return Ok(());
            }
            // Until the server says that it has this one, nobody knows which one is there.
            update!(server {
                cloudflare_list: None::<String>
            })
            .await?;
            let networks = list.list();
            commands::require(connection, &agent::cloudflare(&networks)).await?;
            update!(server {
                cloudflare_list: Some(version(&networks))
            })
            .await?;
            Ok::<_, laravel::Error>(())
        })
        .await
}

/// Before the server gets the file of a site behind Cloudflare. Without the newest list the site works with
/// the one that is there.
pub async fn before_site(connection: &Connection, server_id: u64, site: &Site) -> laravel::Result<()> {
    if site.arrival.0 != Arrival::Cloudflare {
        return Ok(());
    }
    if let Err(error) = Box::pin(give(connection, server_id)).await {
        tracing::warn!(server_id, %error, "could not give the server Cloudflare's networks");
    }
    Ok(())
}
