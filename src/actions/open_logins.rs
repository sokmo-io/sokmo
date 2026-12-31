//! The logins of removed sites on their database servers. Each is saved in the transaction that deletes
//! the site, and goes when the server says that it is closed. The database itself stays.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::ToSpan;

use crate::jobs::RevokeDatabaseAccess;
use crate::models::{OpenDatabaseLogin, Server, Site};

/// The Diary says after so many tries that it could not be closed.
pub(crate) const TOLD_AFTER: i32 = 3;

/// How many the minute's check takes. The next minute goes on with the others.
const AT_A_TIME: u64 = 50;

/// For the transaction that deletes the site. [`close`] comes after it, with the ID this returns.
pub(crate) async fn remember(server_id: u64, site: &Site) -> laravel::Result<u64> {
    let login = create!(OpenDatabaseLogin {
        team_id: site.team_id,
        server_id,
        domain: &site.domain,
        database: Json(site.database_identity()),
        next_try_at: laravel::now(),
    })
    .await?;
    Ok(login.id)
}

/// A job of an older version has no row and gave up. From here on the minute's check has its login.
/// False when it is already there, or when the server is gone.
pub(crate) async fn take_over(job: &RevokeDatabaseAccess) -> laravel::Result<bool> {
    // The lock keeps two copies of the job apart.
    let server = Server::query()
        .filter(Server::id.eq(job.server_id) & Server::team_id.eq(job.team_id))
        .lock_for_update()
        .first()
        .await?;
    if server.is_none() {
        return Ok(false);
    }
    let open = OpenDatabaseLogin::query()
        .filter(OpenDatabaseLogin::server_id.eq(job.server_id) & OpenDatabaseLogin::domain.eq(&job.domain))
        .get()
        .await?;
    if open.iter().any(|login| login.database.0 == job.database) {
        return Ok(false);
    }
    create!(OpenDatabaseLogin {
        team_id: job.team_id,
        server_id: job.server_id,
        domain: &job.domain,
        database: Json(job.database.clone()),
        // The Diary says it now.
        tries: TOLD_AFTER,
        next_try_at: laravel::now(),
    })
    .await?;
    Ok(true)
}

/// Sends a job for each login whose time has come, the longest wait first. Every try moves its login
/// back, so none waits forever.
pub(crate) async fn close_due() {
    let due = OpenDatabaseLogin::query()
        .filter(OpenDatabaseLogin::next_try_at.le(laravel::now()))
        .filter(OpenDatabaseLogin::server_id.is_in(Server::known_ids()))
        .filter(OpenDatabaseLogin::server_id.is_not_in(Server::unreachable_ids()))
        .order_by(OpenDatabaseLogin::next_try_at)
        .order_by(OpenDatabaseLogin::id)
        .limit(AT_A_TIME)
        .pluck(OpenDatabaseLogin::id)
        .await;
    let due = due.unwrap_or_else(|error| {
        tracing::error!(%error, "could not read which database logins are still open");
        Vec::new()
    });
    close(due).await;
}

/// Sends a job for each of these, each by itself. Trouble with one is for the next minute's check.
pub(crate) async fn close(logins: Vec<u64>) {
    for id in logins {
        if let Err(error) = Box::pin(send(id)).await {
            tracing::error!(id, %error, "could not queue closing a database login");
        }
    }
}

async fn send(id: u64) -> laravel::Result<()> {
    let job = db::transaction(async |_| {
        let Some(mut login) = OpenDatabaseLogin::query().lock_for_update().find(id).await? else {
            return Ok(None);
        };
        let server = Server::find_or_fail(login.server_id).await?;
        // A silent server is no try: it is asked in the minute in which it answers again.
        if !server.known() || login.next_try_at > laravel::now().timestamp() || server.unreachable_since().is_some() {
            return Ok(None);
        }
        let tries = login.tries + 1;
        update!(login {
            tries,
            next_try_at: laravel::now().plus(pause(tries).minutes()),
        })
        .await?;
        Ok(Some(RevokeDatabaseAccess {
            team_id: login.team_id,
            server_id: login.server_id,
            server: server.name,
            domain: login.domain.clone(),
            database: login.database.0.clone(),
            login: Some(id),
            attempt: tries,
        }))
    })
    .await?;
    let Some(job) = job else {
        return Ok(());
    };
    let tries = job.attempt;
    if let Err(error) = job.dispatch().await {
        // Nobody asked the server. Sent twice, this changes nothing the second time.
        let sent = OpenDatabaseLogin::id.eq(id) & OpenDatabaseLogin::tries.eq(tries);
        update!(OpenDatabaseLogin::query().filter(sent) {
            tries: tries - 1,
            next_try_at: laravel::now(),
        })
        .await?;
        return Err(error);
    }
    Ok(())
}

/// Minutes until the next try. The first is longer than the job may run.
fn pause(tries: i32) -> i64 {
    match tries {
        1 => 5,
        2 => 10,
        3 => 30,
        _ => 60,
    }
}
