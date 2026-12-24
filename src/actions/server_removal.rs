//! Takes servers off the panel. Only the panel's records go; nothing connects to the machine.

use laravel::db;
use laravel::validation::invalid;
use serde_json::json;

use super::{database_programs, server_pairs};
use crate::jobs::RevokeDatabaseAccess;
use crate::models::{AuditLog, Droplet, ProvisionStep, Server, ServerStatus, Site, StepStatus, User};

const NAMED: usize = 3;

/// Removes a server without sites. One that stopped answering goes with its sites, because
/// nothing can remove them there any more. Returns how many sites went with it.
pub async fn remove(user: &User, server: &Server, confirmation: Option<&str>) -> laravel::Result<usize> {
    let (count, revokes) = db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let sites = Site::query()
            .filter(Site::server_id.eq(server.id) | Site::database_server_id.eq(server.id))
            .order_by(Site::id)
            .lock_for_update()
            .get()
            .await?;
        if server.unreachable_since().is_some() {
            check_unreachable(&server, &sites, confirmation).await?;
        } else if !sites.is_empty() {
            invalid!(server => format!(
                "{} still runs {}. Move or remove its sites first.",
                server.name,
                domains(sites.iter(), sites.len())
            ));
        }
        if Droplet::for_server(server.id)
            .await?
            .is_some_and(|droplet| droplet.is_unsettled())
        {
            invalid!(server => "Sokmo is asking DigitalOcean for this droplet right now. Wait until the page shows how that ended, then remove it.");
        }
        // No step runs before the first one, between two of them, and while an old server moves to the agent.
        let setting_up = server.maintenance_claimed
            || ProvisionStep::query()
                .filter(ProvisionStep::server_id.eq(server.id) & ProvisionStep::status.eq(StepStatus::Running))
                .exists()
                .await?;
        if setting_up {
            invalid!(server => "Sokmo is setting this server up right now. Wait for the step to finish, then remove it.");
        }
        if server.unreachable_since().is_none() && database_programs::installing(server.id).await? {
            invalid!(server => "Sokmo is installing a database on this server right now. Wait for that to finish, then remove it.");
        }
        if let Some(reason) = server_pairs::keeps(&server).await? {
            invalid!(server => reason);
        }
        // Nothing is connected to a draft yet.
        if server.status != ServerStatus::Waiting {
            check_name(&server, confirmation)?;
        }

        let count = sites.len();
        let revokes = Box::pin(forget(user, sites)).await?;
        let meta = (count > 0).then(|| json!({"panel_only": true, "sites": count}));
        AuditLog::for_team(user, server.team_id, "server.delete", &server.name, "succeeded", meta).await?;
        server.delete().await?;
        Ok((count, revokes))
    })
    .await?;
    queue(revokes).await?;
    Ok(count)
}

async fn check_unreachable(server: &Server, sites: &[Site], confirmation: Option<&str>) -> laravel::Result<()> {
    let hosted: Vec<_> = sites.iter().filter(|site| site.server_id != server.id).collect();
    if !hosted.is_empty() {
        invalid!(server => format!(
            "{} holds the database of {}. Remove those sites first.",
            server.name,
            domains(hosted.iter().copied(), NAMED)
        ));
    }
    check_name(server, confirmation)?;
    if server.switching_agent || super::sites::busy(sites).await? {
        invalid!(server => "Sokmo is still working on this server or its sites. Wait for that to finish, then remove it.");
    }
    Ok(())
}

fn check_name(server: &Server, confirmation: Option<&str>) -> laravel::Result<()> {
    if confirmation != Some(server.name.as_str()) {
        invalid!(confirmation => "Enter the server name to confirm.");
    }
    Ok(())
}

fn domains<'a>(sites: impl Iterator<Item = &'a Site>, limit: usize) -> String {
    let mut domains: Vec<_> = sites.map(|site| site.domain.as_str()).collect();
    domains.sort_unstable();
    let others = domains.len().saturating_sub(limit);
    domains.truncate(limit);
    match others {
        0 => domains.join(", "),
        1 => format!("{} and 1 other", domains.join(", ")),
        _ => format!("{} and {others} others", domains.join(", ")),
    }
}

/// Deletes sites whose app server is gone. Returns the database access to close on servers that
/// still answer: pass it to [`queue`] after the transaction.
pub(super) async fn forget(user: &User, sites: Vec<Site>) -> laravel::Result<Vec<RevokeDatabaseAccess>> {
    let mut revokes = Vec::new();
    for site in sites {
        let host = match site.database_server_id {
            Some(id) => Server::find(id).await?,
            None => None,
        };
        if let Some(host) = host.filter(|host| host.unreachable_since().is_none()) {
            revokes.push(RevokeDatabaseAccess {
                team_id: site.team_id,
                server_id: host.id,
                server: host.name,
                domain: site.domain.clone(),
                database: site.database_identity(),
            });
        }
        let meta = json!({"panel_only": true});
        AuditLog::for_team(user, site.team_id, "site.delete", &site.domain, "succeeded", Some(meta)).await?;
        site.delete().await?;
    }
    Ok(revokes)
}

/// The sites are gone, so a job that cannot be queued is recorded and never blocks the removal.
pub(super) async fn queue(revokes: Vec<RevokeDatabaseAccess>) -> laravel::Result<()> {
    for job in revokes {
        if let Err(error) = job.clone().dispatch().await {
            tracing::error!(server_id = job.server_id, %error, "could not queue closing the database access");
            job.record("failed").await?;
        }
    }
    Ok(())
}
