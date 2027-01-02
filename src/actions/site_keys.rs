//! Send only this site's grants. The agent combines each site's independently versioned
//! list under its lock, so a delayed sync cannot undo a sibling site's revocation.
//!
//! The panel's grants are the truth. Every grant or revoke raises `sites.ssh_keys_version`; a
//! sync sends the whole current list and records the version it read once the server accepted
//! it. A sync that fails, or one that lost a race with a newer change, leaves the versions apart,
//! and [`reconcile`] (run after a metrics poll) tries again until they match. So
//! a revoke always reaches the server in the end, even if it could not right away.
//!
//! So a change of the grants and the new version of its site are saved together.

use std::net::IpAddr;

use laravel::db;
use laravel::model::update;
use serde_json::json;
use sokmo_engine::agent;

use super::agent_updates;
use crate::jobs::SyncSiteKeys;
use crate::models::{AuditLog, Server, SetupStatus, Site, SiteSshKey, SshKey, User};
use crate::services::commands::require;
use crate::services::remote::{Connection, Remote};

/// Deadlocks with writers that hold a grant first are rare and safe to run again.
const ATTEMPTS: u32 = 3;

/// Deletes a key of `user` and takes it off its sites. A job for each site tells its server. Returns
/// how many sites had it.
pub async fn delete_key(user: &User, key: &SshKey) -> laravel::Result<usize> {
    let sites = db::transaction_with_attempts(ATTEMPTS, async |_| take_off(user, key.id).await).await?;
    for site in &sites {
        send_later(site).await;
    }
    Ok(sites.len())
}

/// The part of [`delete_key`] for a transaction that changes more. Afterwards every returned site needs
/// [`send_later`].
pub(crate) async fn take_off(user: &User, key_id: u64) -> laravel::Result<Vec<Site>> {
    let mut sites = lock_granted(key_id, &[]).await?;
    let key = SshKey::query().lock_for_update().find_or_fail(key_id).await?;
    // One that was granted before the key was locked. No other can come now.
    let known: Vec<_> = sites.iter().map(|site| site.id).collect();
    sites.extend(lock_granted(key.id, &known).await?);
    for site in &mut sites {
        changed(site).await?;
        let meta = json!({ "key": key.name, "fingerprint": key.fingerprint });
        AuditLog::for_team(
            user,
            site.team_id,
            "ssh_key.delete",
            &site.domain,
            "succeeded",
            Some(meta),
        )
        .await?;
    }
    key.delete().await?;
    Ok(sites)
}

async fn lock_granted(key_id: u64, known: &[u64]) -> laravel::Result<Vec<Site>> {
    let granted = SiteSshKey::query()
        .filter(SiteSshKey::ssh_key_id.eq(key_id) & SiteSshKey::site_id.is_not_in(known.to_vec()))
        .pluck(SiteSshKey::site_id)
        .await?;
    Site::query()
        .filter(Site::id.is_in(granted))
        .order_by(Site::id)
        .lock_for_update()
        .get()
        .await
}

/// Takes a key off one site, and a job tells its server. Returns whether the site had it.
pub async fn revoke(user: &User, site: &Site, key: &SshKey) -> laravel::Result<bool> {
    let had = db::transaction_with_attempts(ATTEMPTS, async |_| {
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        let removed = SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.eq(key.id))
            .delete()
            .await?;
        if removed == 0 {
            return Ok(false);
        }
        changed(&mut site).await?;
        let meta = json!({ "key": key.name, "fingerprint": key.fingerprint });
        AuditLog::for_team(
            user,
            site.team_id,
            "ssh_access.revoke",
            &site.domain,
            "succeeded",
            Some(meta),
        )
        .await?;
        Ok(true)
    })
    .await?;
    if had {
        send_later(site).await;
    }
    Ok(had)
}

/// The version says that the server has to hear of it, so [`reconcile`] does what this job cannot.
pub(crate) async fn send_later(site: &Site) {
    if let Err(error) = (SyncSiteKeys { site_id: site.id }).dispatch().await {
        tracing::warn!(site_id = site.id, %error, "could not send the SSH keys now");
    }
}

/// The public key lines granted to `site`, oldest grant first.
pub async fn granted_lines(site: &Site) -> laravel::Result<Vec<String>> {
    let grants = SiteSshKey::query()
        .filter(SiteSshKey::site_id.eq(site.id))
        .order_by(SiteSshKey::id)
        .get()
        .await?;
    let ids: Vec<u64> = grants.iter().map(|grant| grant.ssh_key_id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let keys = SshKey::query().filter(SshKey::id.is_in(ids.clone())).get().await?;
    let mut seen = std::collections::HashSet::new();
    let mut lines = Vec::with_capacity(ids.len());
    for key in ids.iter().filter_map(|id| keys.iter().find(|key| key.id == *id)) {
        if seen.insert(&key.fingerprint) {
            lines.push(key.public_key.clone());
        }
    }
    Ok(lines)
}

/// Records that the site's grants changed. Atomic, so two changes at once never share a version.
pub async fn changed(site: &mut Site) -> laravel::Result<()> {
    update!(site { ssh_keys_version += 1 }).await?;
    Ok(())
}

/// Advance the same version as grants so a delayed sync cannot restore the old endpoint.
pub async fn placement_changed(site: &mut Site) -> laravel::Result<()> {
    if site.ssh_keys_synced_version < site.ssh_keys_version
        || SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id))
            .exists()
            .await?
    {
        changed(site).await?;
    }
    Ok(())
}

/// After a change of the environment. `before` is where the tunnel ended until now.
pub(super) async fn tunnel_may_change(site: &mut Site, before: Option<IpAddr>) -> laravel::Result<()> {
    if super::databases::tunnel_address(site).await? != before {
        placement_changed(site).await?;
    }
    Ok(())
}

/// Brings one site's server in step with its grants over `connection`. `now` also updates an old agent when
/// a try failed a moment ago.
async fn sync_over(connection: &Connection, server: &mut Server, site: &Site, now: bool) -> laravel::Result<usize> {
    may_take_keys(server)?;
    // The agent first: an update can take minutes, and the list must be read after it.
    let needs = agent_for(site);
    if let Some(version) = agent_updates::keys_during_move(connection, server, needs).await? {
        return send_keys(connection, Some(version), site).await;
    }
    let version = if now {
        agent_updates::keep_current_now(connection, server, needs).await?
    } else {
        agent_updates::keep_current_for_keys(connection, server, needs).await?
    };
    new_enough(server, version)?;
    send_keys(connection, version, site).await
}

/// A setup that worked compared the owner of the site's number. Before that it can be the number of another site.
fn agent_for(site: &Site) -> (u64, u64, u64) {
    match site.setup_status {
        SetupStatus::Ok => agent::REQUIRED_AGENT,
        _ => agent::OWNER_AGENT,
    }
}

fn may_take_keys(server: &Server) -> laravel::Result<()> {
    if server.ssh_user != agent::USER {
        return Err(laravel::Error::msg(
            "Switch this server to the Sokmo agent first (server page), then grant SSH access.",
        ));
    }
    Ok(())
}

fn new_enough(server: &Server, version: Option<(u64, u64, u64)>) -> laravel::Result<()> {
    if version.is_none_or(|found| found < agent::REQUIRED_AGENT) || server.agent_update_error.is_some() {
        return Err(laravel::Error::msg(server.agent_update_error.clone().unwrap_or_else(
            || "This server's sokmo-agent is too old for SSH access. Sokmo updates it within the hour.".to_owned(),
        )));
    }
    Ok(())
}

fn on_server(site: &Site) -> db::Builder<Site> {
    Site::query().filter(Site::id.eq(site.id) & Site::server_id.eq(site.server_id))
}

/// `agent` is the version that the server just said.
async fn send_keys(connection: &Connection, agent: Option<(u64, u64, u64)>, target: &Site) -> laravel::Result<usize> {
    // The version is read before the list. The agent refuses a version older than the last it
    // applied, so if a later change was applied meanwhile this list is ignored, never applied
    // over it.
    let site = Site::find_or_fail(target.id).await?;
    if site.server_id != target.server_id {
        return Ok(0);
    }
    if agent.is_none_or(|agent| agent < agent_for(&site)) {
        return Err(laravel::Error::msg(
            "The setup of this site did not finish, so no SSH key was changed. Finish the setup first.",
        ));
    }
    let version = site.ssh_keys_version;
    let lines = granted_lines(&site).await?;
    let count = lines.len();
    let version_sent = u64::try_from(version).unwrap_or_default();
    let request = agent::SiteKeys {
        version: version_sent,
        keys: lines,
        database_address: super::databases::tunnel_address(&site).await?,
        database_kind: site.database_program(),
    };
    let connection = connection.of_site(agent, &site);
    require(&connection, &agent::site_keys(site.id, request)?).await?;
    on_server(target)
        .filter(Site::ssh_keys_synced_version.lt(version))
        .update()
        .ssh_keys_synced_version(version)
        .ssh_keys_error(None::<String>)
        .await?;
    Ok(count)
}

/// Connects to the site's server and brings it in step. On failure the reason is kept on the
/// site, and [`reconcile`] retries.
pub async fn sync(remote: &dyn Remote, site: &Site) -> laravel::Result<usize> {
    connect_and_sync(remote, site, true).await
}

/// [`sync`], but an update of the agent that failed within the last two minutes is not tried again.
pub async fn sync_again(remote: &dyn Remote, site: &Site) -> laravel::Result<usize> {
    connect_and_sync(remote, site, false).await
}

async fn connect_and_sync(remote: &dyn Remote, site: &Site, now: bool) -> laravel::Result<usize> {
    let mut server = Server::find_or_fail(site.server_id).await?;
    let result = match remote.connect(&server).await {
        Ok(connection) => sync_over(&connection, &mut server, site, now).await,
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        on_server(site).update().ssh_keys_error(Some(error.to_string())).await?;
    }
    result
}

/// Retries pending grants, oldest first. `version` is what the regular look at the agent just found. Nobody
/// waits here, so an update that failed keeps its hour until the next try.
pub async fn reconcile(
    connection: &Connection,
    server: &mut Server,
    version: Option<(u64, u64, u64)>,
) -> laravel::Result<()> {
    let behind = Site::query()
        .filter(Site::server_id.eq(server.id))
        .filter(Site::ssh_keys_synced_version.lt(Site::ssh_keys_version))
        .order_by(Site::updated_at)
        .order_by(Site::id)
        .get()
        .await?;
    if behind.is_empty() {
        return Ok(());
    }

    let agent = upkeep_agent(connection, server, version).await;
    let started = std::time::Instant::now();
    for site in behind {
        // Leave two minutes for the last write. Outstanding grants stay pending for the next poll.
        if started.elapsed().as_secs() >= 13 * 60 {
            break;
        }
        let result = match &agent {
            Ok(version) => send_keys(connection, *version, &site).await,
            Err(error) => Err(error.clone()),
        };
        if let Err(error) = result {
            tracing::warn!(site_id = site.id, %error, "could not sync SSH keys");
            on_server(&site)
                .update()
                .ssh_keys_error(Some(error.to_string()))
                .await?;
        }
    }
    Ok(())
}

async fn upkeep_agent(
    connection: &Connection,
    server: &mut Server,
    version: Option<(u64, u64, u64)>,
) -> laravel::Result<Option<(u64, u64, u64)>> {
    may_take_keys(server)?;
    // A grant can come after the look at the agent, and need a newer one.
    let needs = server.required_agent().await?;
    let version = match version {
        Some(found) if found >= needs => version,
        _ => {
            if let Some(found) = agent_updates::keys_during_move(connection, server, agent::REQUIRED_AGENT).await? {
                return Ok(Some(found));
            }
            agent_updates::keep_current(connection, server).await?
        }
    };
    new_enough(server, version)?;
    Ok(version)
}
