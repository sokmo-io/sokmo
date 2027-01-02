use laravel::db;
use laravel::model::update;

use super::{End, busy, busy_for_a_person, forget};
use crate::actions::{
    backup_plans, backups, claims, database_programs, deployments, restore_tests, site_changes, tuning,
};
use crate::models::{BackupRestore, RestorePurpose, RestoreStatus, Server, ServerStatus, Site};
use crate::services::remote::Remote;

/// The server, the site and the restore, locked in the order that deploys and backups use.
pub(super) async fn locked(id: u64) -> laravel::Result<Option<(Server, Site, BackupRestore)>> {
    let Some(known) = BackupRestore::known().find(id).await? else {
        return Ok(None);
    };
    let Some(site_id) = known.site_id else { return Ok(None) };
    let server_id = if waiting(&known) {
        backups::database_server(&Site::find_or_fail(site_id).await?)
    } else if let Some(id) = known.server_id {
        id
    } else {
        return Ok(None);
    };
    let server = Server::query()
        .filter(Server::id.eq(server_id))
        .lock_for_update()
        .first()
        .await?;
    let site = Site::for_work()
        .filter(Site::id.eq(site_id))
        .lock_for_update()
        .first()
        .await?;
    let restore = BackupRestore::known()
        .filter(BackupRestore::id.eq(id))
        .lock_for_update()
        .first()
        .await?;
    let (Some(server), Some(site), Some(mut restore)) = (server, site, restore) else {
        return Ok(None);
    };
    if waiting(&restore) {
        if backups::database_server(&site) != server.id {
            return Ok(None);
        }
        // A recovery was confirmed for a missing database on one particular server.
        let follows = site.uses_program() && restore.status != RestoreStatus::RecoveryQueued;
        if follows && restore.server_id != Some(server.id) {
            update!(restore {
                server_id: Some(server.id)
            })
            .await?;
        }
    } else if restore.server_id != Some(server.id) {
        return Ok(None);
    }
    Ok(Some((server, site, restore)))
}

// Once a copy might exist, only its original server can answer for it.
fn waiting(row: &BackupRestore) -> bool {
    row.status.phase() == RestoreStatus::Queued
        && row.job_id.is_none()
        && row.claimed_at.is_none()
        && row.sent_at.is_none()
}

pub(super) enum Claim {
    Taken(Box<BackupRestore>),
    Waits,
    /// It ended here, because it is not wanted any more.
    Over,
    /// A person pressed a button for now, not for some time later.
    Refused(&'static str),
}

pub(super) async fn claim(remote: &dyn Remote, id: u64) -> laravel::Result<Claim> {
    let mut stop_on = None;
    let result = try_claim(id, &mut stop_on).await?;
    let Some(server_id) = stop_on else { return Ok(result) };
    if let Err(error) = Box::pin(restore_tests::make_way(remote, &[server_id])).await {
        tracing::warn!(restore_id = id, %error, "could not stop a test for a restore");
    }
    try_claim(id, &mut None).await
}

async fn try_claim(id: u64, stop_on: &mut Option<u64>) -> laravel::Result<Claim> {
    db::transaction(async |_| {
        let Some((server, site, mut restore)) = Box::pin(locked(id)).await? else {
            return Ok(Claim::Waits);
        };
        let taken = restore.claimed_at.is_some_and(|at| at > claims::lost());
        if taken || restore.job_id.is_some() || !RestoreStatus::MOVING.contains(&restore.status) {
            return Ok(Claim::Waits);
        }
        if restore.status.phase() == RestoreStatus::Queued
            && (!site.uses_program() || restore.server_id != Some(backups::database_server(&site)))
        {
            forget(restore).await?;
            return Ok(Claim::Over);
        }
        if restore.purpose == RestorePurpose::WeeklyTest
            && backup_plans::called_off(site.id, restore.created_at, restore_tests::of_first(&restore).await?).await?
        {
            let end = End::Stopped(backup_plans::TURNED_OFF.to_owned());
            Box::pin(restore_tests::ended(restore, &end)).await?;
            return Ok(Claim::Over);
        }
        let switches = RestoreStatus::SWITCHES.contains(&restore.status);
        let in_the_way = server.known_status() != ServerStatus::Ready
            || server.switch_holds_work()
            || site.removing()
            || site.setup_status.is_busy()
            || site_changes::running(site.id).await?
            || database_programs::installing(server.id).await?
            || (switches && (site.environment_pending_at.is_some() || deployments::active(&site).await?))
            || (switches && tuning::address_waits(site.id).await?.is_some())
            || backups::busy(server.id).await?
            || BackupRestore::unknown_on(&site).exists().await?
            || (restore.purpose.is_test() && restore_tests::in_the_way(server.id, &restore).await?);
        if in_the_way || busy(server.id, Some(id)).await? {
            // A cleanup can wait for its server for days, so a test can finish first.
            let cleanup = restore.status.phase() == RestoreStatus::Removing && restore.compares_job();
            if !in_the_way && !restore.purpose.is_test() && !cleanup && !busy_for_a_person(server.id, Some(id)).await? {
                *stop_on = Some(server.id);
            }
            return Ok(if switches {
                Claim::Refused("The server or a deploy was in the way, so nothing was changed. Try again.")
            } else {
                Claim::Waits
            });
        }
        update!(restore {
            claimed_at: Some(claims::time())
        })
        .await?;
        Ok(Claim::Taken(Box::new(restore)))
    })
    .await
}
