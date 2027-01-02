//! Which databases stand beside a site's own, as its server says it. See [`sokmo_engine::copies`].

use sokmo_engine::copies::{AskCopies, COPIES_AGENT, DatabaseCopies, DatabaseCopy, MOST_COPIES};
use sokmo_engine::database::DatabaseKind;

use super::log_sources::has_agent;
use super::{backups, restores};
use crate::models::{BackupRestore, RestoreStatus, Server, Site};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};

/// Lets personal logins read the copies that it makes, not the ones from before.
pub(crate) const PREVIEW_AGENT: (u64, u64, u64) = (0, 24, 0);

/// PostgreSQL 15 cannot let a login from another server into the copies only.
const PREVIEW_ELSEWHERE: i16 = 16;

/// Whether personal logins can open the restored database. `server` is the one it is on.
pub(crate) fn can_preview(site: &Site, server: &Server, restore: &BackupRestore) -> bool {
    restore.status == RestoreStatus::Ready
        && !restore.unsure()
        && restore.server_id == Some(server.id)
        && match site.database_server_id {
            // Without its network the site has no way there any more.
            Some(id) => id == server.id && site.on_database_server() && server.postgres_version >= PREVIEW_ELSEWHERE,
            None => site.database == "local",
        }
        // Sokmo closes its way to this database, or could not.
        && site.database_revoking_at.is_none()
        && !site.database_login_open
        && !site.login_missing()
        && site.database_kind == DatabaseKind::Postgresql.key()
        && restore.opens_to_people
}

/// Whether this server can say it, as far as the panel remembers. A removal asks for the version of now.
pub fn known_to(server: &Server) -> bool {
    has_agent(server, COPIES_AGENT)
}

/// Asks for the copies of this site's database. `job` is one that may still work.
pub async fn ask(ssh: &Connection, site: &Site, job: Option<String>) -> laravel::Result<DatabaseCopies> {
    let database = site.database_identity();
    let command = AskCopies { database, job }.command()?;
    let answer = commands::capture_data(&*ssh.runner, &command).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(answer.last_line().to_owned()));
    }
    DatabaseCopies::parse(&answer.lines.join("\n"))
        .ok_or_else(|| laravel::Error::msg("The server gave no list of copies that Sokmo can read."))
}

/// What the server says for the dialog that deletes a site.
pub enum Others {
    /// The server cannot say it, or there can be none.
    NotAsked,
    /// It should, and did not.
    Silent,
    /// More than one removal takes.
    TooMany,
    Known {
        /// Those that the page does not describe already.
        copies: Vec<DatabaseCopy>,
        /// The one that the page describes. `None`: it is not there. What has its name now is in `copies`.
        known: Option<DatabaseCopy>,
        /// Nobody knows how a switch ended, and both databases that the page names as one are there.
        both: bool,
    },
}

/// Why a site does not go with so many.
pub const TOO_MANY: &str = "This database has more than 1,000 copies, and Sokmo deletes at most that many at once. Delete some of them on the server first.";

/// Asks the server which copies there are, and which of them the page describes already.
pub async fn others(remote: &dyn Remote, site: &Site) -> laravel::Result<Others> {
    if site.database_program() != DatabaseKind::Postgresql || !site.uses_program() {
        return Ok(Others::NotAsked);
    }
    let server = Box::pin(Server::find_or_fail(backups::database_server(site))).await?;
    if !known_to(&server) || server.unreachable_since().is_some() {
        return Ok(Others::NotAsked);
    }
    let found = match remote.connect_for_poll(&server).await {
        Ok(ssh) => ask(&ssh, site, None).await,
        Err(error) => Err(error),
    };
    let Some(mut copies) = found
        .inspect_err(|error| tracing::warn!(site_id = site.id, %error, "could not ask for copies of the database"))
        .ok()
        .and_then(|found| found.copies)
    else {
        return Ok(Others::Silent);
    };
    if copies.len() > MOST_COPIES {
        return Ok(Others::TooMany);
    }
    let restore = restores::with_copy(site).await?;
    let named = restore.as_ref().map(BackupRestore::copies).unwrap_or_default();
    // Each database needs its own yes.
    let both = named.len() > 1 && named.iter().all(|name| copies.iter().any(|copy| copy.name == *name));
    // Another database can have the name by now, and the page says nothing true about that one.
    let made = restore.as_ref().map(BackupRestore::made).unwrap_or_default();
    let known = copies.iter().position(|copy| !both && copy.is_among(&made));
    let known = known.map(|at| copies.remove(at));
    Ok(Others::Known { copies, known, both })
}
