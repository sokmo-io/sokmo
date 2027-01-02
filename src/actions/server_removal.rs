//! Takes servers off the panel. Only other servers can be asked about their databases.

use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::database::DatabaseKind;

use super::{database_programs, kept_databases, open_logins, restores, server_pairs};
use crate::models::{
    AuditLog, Droplet, ProvisionStep, Server, ServerRole, ServerStatus, Site, SiteBuild, SiteMove, StepStatus, User,
};
use crate::services::remote::Remote;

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
    remove_confirmed(user, server, confirmation, logins, &[]).await
}

pub async fn remove_confirmed(
    user: &User,
    server: &Server,
    confirmation: Option<&str>,
    logins: Option<&[LoginElsewhere]>,
    seen: &[String],
) -> laravel::Result<usize> {
    server.ensure_removable()?;
    let missing = if server.unreachable_since().is_some() && confirmation == Some(&server.name) {
        // Before any other server is asked about the databases of its sites.
        if server.sites().filter(!Site::known_runtime()).exists().await? {
            invalid!(server => "Sokmo cannot read the language of a site on this server. Update Sokmo before removing the server.");
        }
        Box::pin(missing_elsewhere(server)).await?
    } else {
        HashMap::new()
    };
    let (count, open) = db::transaction(async |_| {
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
        server.ensure_removable()?;
        super::site_move::check_server(server.id, "server").await?;
        if !server.known() { invalid!(server => Server::UNKNOWN); }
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
        let setting_up = server.maintenance_claimed && (!server.switching_agent || server.switch_holds_work())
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
        let left = installations(server.id).await?;
        if left != seen {
            invalid!(installations => "The site installations left on this server changed. Reload the page and check the list again.");
        }
        if !left.is_empty() || server.known_status() != ServerStatus::Waiting {
            check_name(&server, confirmation)?;
        }

        check_builds(&server).await?;
        let count = sites.len();
        let open = Box::pin(forget_except(user, &servers, sites, logins, &missing)).await?;
        let mut meta = (count > 0).then(|| json!({"panel_only": true, "sites": count}));
        // The key stays on the server. By its fingerprint Sokmo knows the server when it comes back.
        if let Some(key) = server.agent_key() {
            meta.get_or_insert_default()["agent_key"] = key.into();
        }
        AuditLog::on_server(user, &server, "server.delete", "succeeded", meta).await?;
        server.delete().await?;
        Ok((count, open))
    })
    .await?;
    Box::pin(open_logins::close(open)).await;
    Ok(count)
}

/// The names that a database server does not have, by what the site was when it said so. A setup in between can have made
/// the database, and it changes the site. Under the lock, remember_except compares the names again.
type Missing = HashMap<(u64, u64, DatabaseKind, Timestamp), kept_databases::Missing>;

fn asked(site: &Site, host: u64) -> (u64, u64, DatabaseKind, Timestamp) {
    (site.id, host, site.database_program(), site.updated_at)
}

async fn missing_elsewhere(server: &Server) -> laravel::Result<Missing> {
    let mut missing = HashMap::new();
    let mut sites = Vec::new();
    let elsewhere = Site::query()
        .filter(Site::server_id.eq(server.id) & Site::team_id.eq(server.team_id))
        .filter(Site::database.eq("server") & Site::database_server_id.is_not_null())
        .order_by(Site::id)
        .get()
        .await?;
    for site in elsewhere {
        if let Some(host) = site.database_server_id
            && kept_databases::can_have(host, &site).await?
        {
            sites.push(site);
        }
    }
    if sites.is_empty() {
        return Ok(missing);
    }
    let ids = sites.iter().filter_map(|site| site.database_server_id);
    let hosts = Server::query()
        .filter(Server::id.is_in(ids) & Server::id.ne(server.id))
        .filter(Server::team_id.eq(server.team_id) & Server::role.eq(ServerRole::Database))
        .get()
        .await?;
    let remote = laravel::resolve::<dyn Remote>().await?;
    let questions = async {
        for host in hosts.iter().filter(|host| kept_databases::can_ask(host)) {
            let Ok(connection) = remote.connect_for_poll(host).await else {
                continue;
            };
            for site in sites.iter().filter(|site| site.database_server_id == Some(host.id)) {
                let answer = kept_databases::missing(host, &*connection.runner, site).await;
                let silent = answer.silent;
                missing.insert(asked(site, host.id), answer);
                if silent {
                    break;
                }
            }
        }
    };
    if tokio::time::timeout(kept_databases::QUESTIONS, questions)
        .await
        .is_err()
    {
        tracing::warn!(server = server.id, "not every database server answered in time");
    }
    Ok(missing)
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
    if server.switch_holds_work() || super::sites::busy(sites).await? {
        invalid!(server => "Sokmo is still working on this server or its sites. Wait for that to finish, then remove it.");
    }
    Ok(())
}

pub(crate) async fn installations(server_id: u64) -> laravel::Result<Vec<String>> {
    let mut folders: Vec<_> = SiteMove::left_on(server_id)
        .await?
        .into_iter()
        .map(|copy| format!("/home/{}/{}", copy.user, copy.slug))
        .collect();
    folders.sort_unstable();
    folders.dedup();
    Ok(folders)
}

async fn check_builds(server: &Server) -> laravel::Result<()> {
    // Also one that only a newer panel knows: without its server nobody could say that it ended.
    let builds = SiteBuild::open().filter(SiteBuild::server_id.eq(server.id));
    let moved = Site::query()
        .filter(Site::server_id.ne(server.id))
        .filter(Site::id.is_in(builds.select_column(SiteBuild::site_id)));
    if let Some(domain) = moved.value(Site::domain).await? {
        invalid!(server => format!("{} still builds {domain}. Wait for it to end, then remove the server.", server.name));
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
    let ids: Vec<_> = sites.iter().filter_map(|site| site.database_server_id).collect();
    let hosts = Server::query().filter(Server::id.is_in(ids)).get().await?;
    Ok(sites
        .into_iter()
        .filter_map(|site| {
            let host = hosts.iter().find(|host| Some(host.id) == site.database_server_id)?;
            Some(LoginElsewhere {
                site: site.public_id,
                domain: site.domain,
                server: host.name.clone(),
            })
        })
        .collect())
}

/// Deletes sites whose app server is gone. `servers` are theirs and those of their databases, locked.
/// Their logins there stay saved until they are closed: `open_logins::close` comes after the
/// transaction, with the IDs this returns.
pub(super) async fn forget(
    user: &User,
    servers: &[Server],
    sites: Vec<Site>,
    logins: Option<&[LoginElsewhere]>,
) -> laravel::Result<Vec<u64>> {
    forget_except(user, servers, sites, logins, &Missing::new()).await
}

async fn forget_except(
    user: &User,
    servers: &[Server],
    sites: Vec<Site>,
    logins: Option<&[LoginElsewhere]>,
    missing: &Missing,
) -> laravel::Result<Vec<u64>> {
    check_logins(servers, &sites, logins)?;
    let mut open = Vec::new();
    for site in sites {
        // Its database server answers, so the list of databases that stay there can be whole.
        if let Some(restore) = restores::before_removal(&site, false).await? {
            invalid!(confirmation => format!("{}: {}", site.domain, restores::removal_waits(&restore)));
        }
        if let Some(host) = site.database_server_id {
            open.push(open_logins::remember(host, &site).await?);
        }
        let keeper = site.database_server_id.unwrap_or(site.server_id);
        if site.uses_program() {
            let unknown = kept_databases::Missing::default();
            let names = missing.get(&asked(&site, keeper)).unwrap_or(&unknown);
            if site.database_login_unsure || site.databases().exists().await? {
                kept_databases::remember_except(keeper, &site, names).await?;
            } else {
                // An earlier try closed the login and reserved what can be there, so silence adds no name.
                kept_databases::revisit(keeper, &site, names).await?;
            }
        }
        let meta = json!({"panel_only": true});
        AuditLog::for_team(user, site.team_id, "site.delete", &site.domain, "succeeded", Some(meta)).await?;
        restores::note_open(&site).await?;
        site.delete().await?;
    }
    Ok(open)
}

/// The logins of these sites on other servers go too, at once or when that server answers again. A site
/// that still runs stops then, so the dialog must have named each.
pub(super) fn check_logins(
    servers: &[Server],
    sites: &[Site],
    named: Option<&[LoginElsewhere]>,
) -> laravel::Result<()> {
    let mut unnamed = Vec::new();
    for site in sites {
        let Some(id) = site.database_server_id else {
            continue;
        };
        let Some(host) = servers.iter().find(|server| server.id == id) else {
            invalid!(confirmation => format!("The database of {} moved just now. Try again.", site.domain));
        };
        let known = named
            .unwrap_or_default()
            .iter()
            .any(|login| login.site == site.public_id && login.domain == site.domain && login.server == host.name);
        if !known {
            unnamed.push((host, site));
        }
    }
    let Some((host, site)) = unnamed.first() else {
        return Ok(());
    };
    if named.is_none() {
        invalid!(confirmation => OLD_PAGE);
    }
    let others = match unnamed.iter().filter(|(other, _)| other.id == host.id).count() - 1 {
        0 => String::new(),
        1 => " and 1 other site".to_owned(),
        count => format!(" and {count} other sites"),
    };
    invalid!(logins => format!(
        "This would also close the database login of {}{others} on {}. Look at the dialog once more.",
        site.domain, host.name
    ));
}
