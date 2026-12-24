//! Databases that stayed on a server without their site. The server refuses their names to a new site,
//! and that is right, so the panel gives it another one.

use laravel::db;
use laravel::model::{create, update};
use sokmo_engine::agent::DATABASE_NAME_AGENT;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::target::suggest_name;

use super::agent_updates::keep_current_now;
use super::{database_people, sites};
use crate::models::{KeptDatabase, Server, Site};
use crate::services::remote::Remote;

/// How many names a setup tries.
pub const TRIES: usize = 5;

/// What the server says about a name that is in use, in PostgreSQL and in MySQL.
const REFUSALS: [&str; 6] = [
    "Sokmo did not make it for this site",
    "A PostgreSQL role already exists for another site",
    "The PostgreSQL database has another owner",
    "already has a database or a user",
    "already has a user",
    // A database server still has the grant of a site that is gone.
    "Revoke the previous database grant first",
];

pub fn refused(reason: &str) -> bool {
    REFUSALS.iter().any(|words| reason.contains(words))
}

/// Holds the server of the site's database until the transaction ends. Take it before the site.
pub async fn lock_server(site: &Site) -> laravel::Result<u64> {
    let id = site.database_server_id.unwrap_or(site.server_id);
    Server::query()
        .filter(Server::id.eq(id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    Ok(id)
}

/// Its site is leaving. Call it in the transaction that says so, with the server locked.
pub async fn remember(server_id: u64, site: &Site) -> laravel::Result<()> {
    if of_site(server_id, site).exists().await? {
        return Ok(());
    }
    create!(KeptDatabase {
        server_id,
        name: site.database_name(),
        kind: site.database_program().key(),
        domain: &site.domain,
    })
    .await?;
    Ok(())
}

/// It is gone, or its site uses it again.
pub async fn forget(server_id: u64, site: &Site) -> laravel::Result<()> {
    of_site(server_id, site).delete().await?;
    Ok(())
}

fn of_site(server_id: u64, site: &Site) -> laravel::db::Builder<KeptDatabase> {
    KeptDatabase::query().filter(
        KeptDatabase::server_id.eq(server_id)
            & KeptDatabase::name.eq(site.database_name())
            & KeptDatabase::kind.eq(site.database_program().key()),
    )
}

/// The names that a new site or login on this server cannot have, whichever program they are in.
pub async fn names_on(server_id: u64) -> laravel::Result<Vec<String>> {
    KeptDatabase::query()
        .filter(KeptDatabase::server_id.eq(server_id))
        .pluck(KeptDatabase::name)
        .await
}

/// The names in use on the app server, for databases and Linux users.
pub async fn taken_on(server_id: u64, sites: &[Site]) -> laravel::Result<Vec<String>> {
    let mut taken = sites::reserved_on_server(sites);
    taken.extend(database_people::names_of(sites).await?);
    taken.extend(names_on(server_id).await?);
    Ok(taken)
}

/// Those in use on a server that keeps databases for others.
pub async fn taken_on_host(server_id: u64) -> laravel::Result<Vec<String>> {
    let guests = Site::query()
        .filter(Site::database_server_id.eq(server_id))
        .get()
        .await?;
    let mut taken: Vec<_> = guests.iter().filter_map(|site| site.database_role.clone()).collect();
    taken.extend(database_people::names_of(&guests).await?);
    taken.extend(names_on(server_id).await?);
    Ok(taken)
}

/// Gives a site without a database the next free name, after the server refused the one it has: a database
/// was kept there that the panel does not remember. Returns whether the setup can run again.
/// `tried` are the names that it had before.
pub async fn take_next_name(
    remote: &dyn Remote,
    site: &mut Site,
    error: &laravel::Error,
    tried: &mut Vec<String>,
) -> laravel::Result<bool> {
    if !refused(&error.to_string()) || site.current_release_id.is_some() || site.databases().exists().await? {
        return Ok(false);
    }
    tried.push(site.database_name());
    // PostgreSQL on the same server refuses before anything of the site is there. Elsewhere the server
    // knows the site by then.
    let registered = site.database_server_id.is_some() || site.database_program() != DatabaseKind::Postgresql;
    if registered {
        let mut server = Server::find_or_fail(site.server_id).await?;
        let connection = remote.connect(&server).await?;
        let agent = Box::pin(keep_current_now(&connection, &mut server, DATABASE_NAME_AGENT)).await?;
        if agent.is_none_or(|agent| agent < DATABASE_NAME_AGENT) {
            return Ok(false);
        }
    }
    *site = db::transaction(async |_| {
        let ids = [Some(site.server_id), site.database_server_id];
        Server::query()
            .filter(Server::id.is_in(ids.into_iter().flatten()))
            .order_by(Server::id)
            .lock_for_update()
            .get()
            .await?;
        let mut latest = Site::query()
            .filter(Site::id.eq(site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let here = Site::query().filter(Site::server_id.eq(latest.server_id)).get().await?;
        let mut taken = taken_on(latest.server_id, &here).await?;
        taken.extend(tried.iter().cloned());
        // The Linux user has the name of the database, so it would be let in there.
        if !registered && latest.shared_with.is_none() && latest.unix_user() == latest.database_name() {
            let user_name = suggest_name(&latest.domain, &taken, "");
            update!(latest { user_name }).await?;
        }
        if let Some(id) = latest.database_server_id {
            taken.extend(taken_on_host(id).await?);
        }
        let database_role = suggest_name(&latest.domain, &taken, "_");
        update!(latest { database_role }).await?;
        Ok(latest)
    })
    .await?;
    Ok(true)
}
