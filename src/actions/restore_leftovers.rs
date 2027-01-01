//! What a restore or a test may have left on its server after it ended without a word: a database and a login
//! with temporary names. The panel keeps the number of the job until the server says that both are gone. The
//! server compares the site and the job itself, and never touches a finished copy.

use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use sokmo_engine::copies::{Cleared, JobCleared, NO_SUCH_DATABASE};

use super::database_copies;
use crate::jobs::ClearLeftovers;
use crate::models::{BackupRestore, LeftoverReason, RestoreLeftover, Server, ServerStatus, Site};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};

/// So long the panel asks every minute. After that every hour, because something is in the way.
const OFTEN_FOR_MINUTES: i64 = 60;

/// Remembers the job of this restore, which is over and has no record, or which nobody could stop. Call it before
/// the job or its site is forgotten.
pub(super) async fn note(restore: &BackupRestore) -> laravel::Result<()> {
    let (Some(server_id), Some(site_id), Some(job_id)) = (restore.server_id, restore.site_id, restore.job_id) else {
        return Ok(());
    };
    let Some(site) = Site::query().find(site_id).await? else {
        return Ok(());
    };
    let (database, owner) = (&restore.database_name, site.public_id.to_string());
    let (kind, now) = (site.database_program().key(), laravel::now().timestamp());
    // Two workers can see at once that the job has no record.
    db::query!(
        "INSERT INTO restore_leftovers
            (server_id, site_id, job_id, database_name, owner, kind, next_try_at, created_at, updated_at)
         VALUES ({server_id}, {site_id}, {job_id}, {database}, {owner}, {kind}, {now}, {now}, {now})
         ON CONFLICT (job_id) DO NOTHING"
    )
    .statement()
    .await?;
    Ok(())
}

/// What the panel still asks about, for the page of the site. One that it did not ask about yet is most likely
/// gone in a minute.
pub async fn of_site(site: &Site) -> laravel::Result<Vec<RestoreLeftover>> {
    RestoreLeftover::query()
        .filter(RestoreLeftover::site_id.eq(site.id) & RestoreLeftover::reason.is_not_null())
        .order_by(RestoreLeftover::id)
        .get()
        .await
}

/// Leave an unfamiliar reason or site for the newer panel.
fn readable() -> db::Condition {
    let reasons = LeftoverReason::VARIANTS
        .iter()
        .copied()
        .filter(|reason| *reason != LeftoverReason::Unknown);
    (RestoreLeftover::reason.is_null() | RestoreLeftover::reason.is_in(reasons))
        & (RestoreLeftover::site_id.is_null() | RestoreLeftover::site_id.is_in(Site::work_ids()))
}

/// Every minute: sends the servers what is due.
pub async fn move_along() -> laravel::Result<()> {
    let mut servers = RestoreLeftover::query()
        .filter(RestoreLeftover::server_id.is_in(Server::known_ids()) & readable())
        .filter(RestoreLeftover::next_try_at.le(laravel::now().timestamp()))
        .pluck(RestoreLeftover::server_id)
        .await?;
    servers.sort_unstable();
    servers.dedup();
    for server_id in servers {
        ClearLeftovers { server_id }.dispatch().await?;
    }
    Ok(())
}

/// Asks one server about what is due there.
pub async fn clear(remote: &dyn Remote, server_id: u64) -> laravel::Result<()> {
    let due = RestoreLeftover::query()
        .filter(RestoreLeftover::server_id.eq(server_id) & readable())
        .filter(RestoreLeftover::next_try_at.le(laravel::now().timestamp()))
        .order_by(RestoreLeftover::id)
        .get()
        .await?;
    let Some(server) = Server::query().find(server_id).await? else {
        return Ok(());
    };
    if !server.known() {
        return Ok(());
    }
    let answers = server.known_status() == ServerStatus::Ready && server.unreachable_since().is_none();
    let known = database_copies::known_to(&server);
    let ssh = if answers && known && !due.is_empty() {
        remote.connect_for_poll(&server).await.ok()
    } else {
        None
    };
    for mut left in due {
        let reason = match &ssh {
            Some(ssh) => ask(ssh, &left).await,
            None if !known => Some(LeftoverReason::OldAgent),
            None => Some(LeftoverReason::Silent),
        };
        let Some(reason) = reason else {
            left.delete().await?;
            continue;
        };
        let now = laravel::now();
        let often = left.created_at > now.minus(OFTEN_FOR_MINUTES.minutes()).timestamp();
        let next = if often {
            now
        } else {
            now.plus(OFTEN_FOR_MINUTES.minutes())
        };
        update!(left {
            reason: Some(reason),
            next_try_at: next.timestamp(),
        })
        .await?;
    }
    Ok(())
}

/// Returns why it is still there, or `None` when it is gone.
async fn ask(ssh: &Connection, left: &RestoreLeftover) -> Option<LeftoverReason> {
    let said = send(ssh, &left.request()).await;
    match said {
        Ok(Cleared::Gone) => None,
        Ok(Cleared::Working) => Some(LeftoverReason::Working),
        Ok(Cleared::Unproven | Cleared::Unknown) => Some(LeftoverReason::Unproven),
        // The site went with its databases, and the login of a restore can own nothing any more.
        Err(error) if left.site_id.is_none() && error.to_string().contains(NO_SUCH_DATABASE) => None,
        Err(error) => {
            tracing::warn!(job = %left.job_id, %error, "could not clean up after a restore");
            Some(LeftoverReason::Silent)
        }
    }
}

/// Removes what one job left. Its answer says whether anything is still there.
pub async fn send(ssh: &Connection, request: &sokmo_engine::copies::ClearJob) -> laravel::Result<Cleared> {
    let answer = commands::capture_data(&*ssh.runner, &request.command()?).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(answer.last_line().to_owned()));
    }
    let cleared = JobCleared::parse(&answer.lines.join("\n"));
    cleared
        .map(|cleared| cleared.state)
        .ok_or_else(|| laravel::Error::msg("The server gave no answer that Sokmo can read."))
}
