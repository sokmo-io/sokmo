//! Takes servers off the panel. Only the panel's records go; nothing connects to the machine.

use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;

use super::{database_programs, kept_databases, server_pairs};
use crate::jobs::RevokeDatabaseAccess;
use crate::models::{AuditLog, Droplet, ProvisionStep, Server, ServerStatus, Site, StepStatus, User};

const NAMED: usize = 3;

/// For a request that does not say what its dialog said. Its page shows only errors about the name.
pub const OLD_PAGE: &str = "Sokmo was updated since this page was opened. Reload it and look at the dialog once more.";

/// Removes a server without sites. One that stopped answering goes with its sites, because
/// nothing can remove them there any more. `logins` are those that the dialog named, if it could.
/// Returns how many sites went with it.
pub async fn remove(
    user: &User,
    server: &Server,
    confirmation: Option<&str>,
    logins: Option<&[LoginElsewhere]>,
) -> laravel::Result<usize> {
    let (count, revokes) = db::transaction(async |_| {
        let mut ids: Vec<_> = Site::query()
            .filter(Site::server_id.eq(server.id))
            .get()
            .await?
            .iter()
            .filter_map(|site| site.database_server_id)
            .collect();
        ids.push(server.id);
        let servers = Server::query()
            .filter(Server::id.is_in(ids))
            .order_by(Server::id)
            .lock_for_update()
            .get()
            .await?;
        let server = servers
            .iter()
            .find(|locked| locked.id == server.id)
            .or_abort(404)?
            .clone();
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
        let revokes = Box::pin(forget(user, &servers, sites, logins)).await?;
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

/// The login of a site on its database server.
#[laravel::input]
#[derive(Serialize)]
pub struct LoginElsewhere {
    /// Another site can have the same domain later.
    site: Uuid,
    domain: String,
    server: String,
}

/// What [`forget`] closes on other servers when this one is removed with its sites. A site that still
/// runs stops then. Nothing for a server that answers, because its sites have to go first.
pub async fn logins_elsewhere(server: &Server) -> laravel::Result<Vec<LoginElsewhere>> {
    if server.unreachable_since().is_none() {
        return Ok(Vec::new());
    }
    let sites = Site::query()
        .filter(Site::server_id.eq(server.id) & Site::database_server_id.is_not_null())
        .order_by(Site::domain)
        .get()
        .await?;
    let hosts = answering_hosts(&sites).await?;
    Ok(sites
        .into_iter()
        .filter_map(|site| {
            let host = hosts.get(&site.database_server_id?)?;
            Some(LoginElsewhere {
                site: site.public_id,
                domain: site.domain,
                server: host.name.clone(),
            })
        })
        .collect())
}

/// The database servers of these sites that Sokmo reaches.
async fn answering_hosts(sites: &[Site]) -> laravel::Result<HashMap<u64, Server>> {
    let ids: Vec<_> = sites.iter().filter_map(|site| site.database_server_id).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let hosts = Server::query().filter(Server::id.is_in(ids)).get().await?;
    Ok(hosts
        .into_iter()
        .filter(|host| host.unreachable_since().is_none())
        .map(|host| (host.id, host))
        .collect())
}

/// Deletes sites whose app server is gone. `servers` are theirs and those of their databases, locked.
/// Returns the database access to close on servers that still answer: pass it to [`queue`] after the
/// transaction.
pub(super) async fn forget(
    user: &User,
    servers: &[Server],
    sites: Vec<Site>,
    logins: Option<&[LoginElsewhere]>,
) -> laravel::Result<Vec<RevokeDatabaseAccess>> {
    let revokes = closes(servers, &sites, logins)?;
    for site in sites {
        if site.uses_program() && site.databases().exists().await? {
            let keeper = site.database_server_id.unwrap_or(site.server_id);
            kept_databases::remember(keeper, &site).await?;
        }
        let meta = json!({"panel_only": true});
        AuditLog::for_team(user, site.team_id, "site.delete", &site.domain, "succeeded", Some(meta)).await?;
        site.delete().await?;
    }
    Ok(revokes)
}

/// The logins that go with these sites on database servers that answer. The dialog must have named each.
pub(super) fn closes(
    servers: &[Server],
    sites: &[Site],
    logins: Option<&[LoginElsewhere]>,
) -> laravel::Result<Vec<RevokeDatabaseAccess>> {
    let mut revokes = Vec::new();
    for site in sites {
        let Some(id) = site.database_server_id else {
            continue;
        };
        let Some(host) = servers.iter().find(|server| server.id == id) else {
            invalid!(confirmation => format!("The database of {} moved just now. Try again.", site.domain));
        };
        if host.unreachable_since().is_none() {
            revokes.push(RevokeDatabaseAccess {
                team_id: site.team_id,
                server_id: host.id,
                server: host.name.clone(),
                domain: site.domain.clone(),
                database: site.database_identity(),
            });
        }
    }
    check_logins(&revokes, logins)?;
    Ok(revokes)
}

/// A site that still runs stops when its login is closed, so the dialog must have named it.
fn check_logins(revokes: &[RevokeDatabaseAccess], named: Option<&[LoginElsewhere]>) -> laravel::Result<()> {
    let mut unnamed = revokes.iter().filter(|job| {
        !named.unwrap_or_default().iter().any(|login| {
            login.site.to_string() == job.database.owner && login.domain == job.domain && login.server == job.server
        })
    });
    let Some(first) = unnamed.next() else {
        return Ok(());
    };
    if named.is_none() {
        invalid!(confirmation => OLD_PAGE);
    }
    let others = match unnamed.filter(|job| job.server_id == first.server_id).count() {
        0 => String::new(),
        1 => " and 1 other site".to_owned(),
        count => format!(" and {count} other sites"),
    };
    invalid!(logins => format!(
        "{} answers, so this would close the database login of {}{others} there. Look at the dialog once more.",
        first.server, first.domain
    ));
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
