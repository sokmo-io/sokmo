//! Deletes history nobody needs any more, once a day. The files on the servers are not touched.

use laravel::db;
use laravel::model::{Column, Model};
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::actions::incidents::INCIDENT_DAYS;
use crate::actions::protection_sums;
use crate::actions::push_history::KEPT_DAYS as PUSHES_KEPT_DAYS;
use crate::actions::server_changes::KEPT_YEARS as SERVER_CHANGES_KEPT_YEARS;
use crate::models::{
    AccountRescue, Backup, BackupStatus, GitHubDelivery, PanelCopy, RememberedDevice, ServerChange, SiteIncident,
    SiteProtectionDay, SitePush,
};

/// A year of the Diary answers who changed what, and when.
pub const AUDIT_LOGS_KEPT_YEARS: i64 = 1;

/// The same year as the Diary, whose entries link to their deployment.
pub const DEPLOYMENTS_KEPT_YEARS: i64 = 1;

/// A site that is rarely deployed still shows its last deployments, whatever their age.
pub const DEPLOYMENTS_KEPT_PER_SITE: i64 = 50;

/// A release without its files and without a deployment tells nobody anything. No build is that old.
pub const RELEASES_KEPT_YEARS: i64 = 1;

/// A failed backup has no file. Good ones go when their schedule says so.
pub const FAILED_BACKUPS_KEPT_YEARS: i64 = 1;

/// The page shows the last weeks. As long as a backup can be kept, its test says how many tables it has.
pub const RESTORE_TESTS_KEPT_DAYS: i64 = 90;

/// Deliveries are recorded to ignore repeats, and GitHub can repeat one for just a few days.
pub const GITHUB_DELIVERIES_KEPT_DAYS: i64 = 30;

/// Each batch is its own statement, so a large first run does not hold its locks for long.
///
/// The statements collect their rows with `= ANY(ARRAY(…))`, which runs the search once. With `IN (…)` and
/// statistics from a nearly empty table, PostgreSQL read all rows found so far again for each row of the table: 3
/// seconds instead of 20 milliseconds for 2,050 deployments.
const BATCH: u64 = 1_000;

/// Each table is on its own: one that fails is logged, and the others are still cleaned up.
pub async fn delete_old_history() -> laravel::Result<()> {
    let now = laravel::now();
    let year_old_logs = now.minus(AUDIT_LOGS_KEPT_YEARS.years()).timestamp();
    let year_old_deployments = now.minus(DEPLOYMENTS_KEPT_YEARS.years()).timestamp();
    let old_deliveries = now.minus(GITHUB_DELIVERIES_KEPT_DAYS.days()).timestamp();

    log("audit_logs", delete_audit_logs(year_old_logs).await);
    log("deployments", delete_deployments(year_old_deployments).await);
    let year_old_releases = now.minus(RELEASES_KEPT_YEARS.years()).timestamp();
    log("releases", delete_releases(year_old_releases).await);
    let year_old_backups = now.minus(FAILED_BACKUPS_KEPT_YEARS.years()).timestamp();
    log("backups", delete_failed_backups(year_old_backups).await);
    log("panel_copies", delete_failed_panel_copies(year_old_backups).await);
    let old_tests = now.minus(RESTORE_TESTS_KEPT_DAYS.days()).timestamp();
    log("backup_restores", delete_restore_tests(old_tests).await);
    log("github_deliveries", delete_github_deliveries(old_deliveries).await);
    let old_pushes = now.minus(PUSHES_KEPT_DAYS.days()).timestamp();
    log("site_pushes", delete_site_pushes(old_pushes).await);
    let old_changes = now.minus(SERVER_CHANGES_KEPT_YEARS.years()).timestamp();
    log("server_changes", delete_server_changes(old_changes).await);
    log("remembered_devices", delete_expired_devices(now.timestamp()).await);
    let ended = AccountRescue::expires_at.lt(now.timestamp());
    log("account_rescues", AccountRescue::query().filter(ended).delete().await);
    let old_incidents = now.minus(INCIDENT_DAYS.days()).timestamp();
    log("site_incidents", delete_old_incidents(old_incidents).await);
    log("site_protection_days", delete_protection_days().await);
    Ok(())
}

fn log(table: &str, deleted: laravel::Result<u64>) {
    match deleted {
        Ok(0) => {}
        Ok(rows) => tracing::info!(table, rows, "deleted old history"),
        Err(error) => tracing::error!(table, %error, "could not delete old history"),
    }
}

/// Finds the rows first and deletes them by their IDs. A delete with a limit would put both in one statement with
/// `IN (…)`. See [`BATCH`].
async fn delete_in_batches<M: Model>(rows: db::Builder<M>, id: Column<M, u64>) -> laravel::Result<u64> {
    let mut total = 0;
    loop {
        // A read replica that is behind would give the same rows for ever.
        let ids = rows.clone().use_write_connection().limit(BATCH).pluck(id).await?;
        let last = u64::try_from(ids.len())? < BATCH;
        // The conditions again: a row can change in between.
        total += rows.clone().filter(id.is_in(ids)).delete().await?;
        if last {
            return Ok(total);
        }
    }
}

/// Goes team by team, because every index on the table starts with the team.
async fn delete_audit_logs(before: Timestamp) -> laravel::Result<u64> {
    let batch = i64::try_from(BATCH)?;
    let mut total = 0;
    loop {
        let deleted = db::query!(
            "DELETE FROM audit_logs WHERE id = ANY(ARRAY(
                SELECT old.id FROM teams
                CROSS JOIN LATERAL (
                    SELECT id FROM audit_logs
                    WHERE team_id = teams.id AND created_at < {before}
                    ORDER BY created_at
                    LIMIT {batch}
                ) AS old
                LIMIT {batch}
            ))"
        )
        .delete()
        .await?;
        total += deleted;
        if deleted < BATCH {
            return Ok(total);
        }
    }
}

/// Steps go with their deployment. The last attempt of each release a site can still go back to
/// stays: without it a failed release looks untried and a healthy one cannot be rolled back to. So does
/// the last one that did something on the server (`began` in `deployments.rs`), which decides that.
async fn delete_deployments(before: Timestamp) -> laravel::Result<u64> {
    let batch = i64::try_from(BATCH)?;
    let last_kept = DEPLOYMENTS_KEPT_PER_SITE - 1;
    let mut total = 0;
    loop {
        let deleted = db::query!(
            "DELETE FROM deployments WHERE id = ANY(ARRAY(
                SELECT old.id FROM sites
                CROSS JOIN LATERAL (
                    SELECT created_at, id FROM deployments
                    WHERE site_id = sites.id
                    ORDER BY created_at DESC, id DESC
                    OFFSET {last_kept} LIMIT 1
                ) AS last_kept
                CROSS JOIN LATERAL (
                    SELECT ARRAY(
                        SELECT unnest(ARRAY[MAX(id), COALESCE(MAX(id) FILTER (WHERE NOT (status = 'failed' AND (
                            SELECT bool_and(step.started_at IS NULL AND (step.status = 'skipped'
                                       OR step.status = 'failed' AND step.duration_ms IS NOT DISTINCT FROM 0))
                                   AND (deployments.started_at IS NULL OR bool_or(step.status = 'failed'))
                            FROM deployment_steps AS step WHERE step.deployment_id = deployments.id
                        ) IS TRUE)), MAX(id))]) FROM deployments
                        WHERE status IN ('succeeded', 'failed', 'rolled_back') AND release_id = ANY(ARRAY(
                            SELECT id FROM releases
                            WHERE site_id = sites.id
                              AND (kept_position IS NOT NULL OR id = sites.current_release_id
                                   OR EXISTS (
                                       SELECT 1 FROM deployments active
                                       WHERE active.site_id = sites.id AND active.status NOT IN ('succeeded', 'failed', 'rolled_back')
                                         AND (active.finished_at IS NULL OR active.status IN ('queued', 'running'))
                                         AND releases.id IN (active.release_id, active.previous_release_id)
                                   ))
                        ))
                        GROUP BY release_id
                    ) AS ids
                ) AS last_attempts
                CROSS JOIN LATERAL (
                    SELECT id FROM deployments
                    WHERE site_id = sites.id
                        AND created_at < {before}
                        AND (created_at, id) < (last_kept.created_at, last_kept.id)
                        AND status IN ('succeeded', 'failed', 'rolled_back')
                        AND id <> ALL (last_attempts.ids)
                    LIMIT {batch}
                ) AS old
                LIMIT {batch}
            ))"
        )
        .delete()
        .await?;
        total += deleted;
        if deleted < BATCH {
            return Ok(total);
        }
    }
}

/// After the deployments, so a release goes on the same day as its last one.
async fn delete_releases(before: Timestamp) -> laravel::Result<u64> {
    let batch = i64::try_from(BATCH)?;
    let mut total = 0;
    loop {
        let deleted = db::query!(
            "DELETE FROM releases WHERE id = ANY(ARRAY(
                SELECT old.id FROM sites
                CROSS JOIN LATERAL (
                    SELECT id FROM releases
                    WHERE site_id = sites.id AND created_at < {before} AND kept_position IS NULL
                        AND id IS DISTINCT FROM sites.current_release_id
                        AND NOT EXISTS (SELECT 1 FROM deployments WHERE release_id = releases.id)
                        AND NOT EXISTS (SELECT 1 FROM deployments WHERE previous_release_id = releases.id)
                    LIMIT {batch}
                ) AS old
                LIMIT {batch}
            ))"
        )
        .delete()
        .await?;
        total += deleted;
        if deleted < BATCH {
            return Ok(total);
        }
    }
}

/// One whose upload may still be open in storage stays until that is cleaned up.
async fn delete_failed_backups(before: Timestamp) -> laravel::Result<u64> {
    delete_in_batches(
        Backup::known()
            .filter(Backup::status.is_in([BackupStatus::Failed, BackupStatus::Stopped]))
            .filter(Backup::upload_open.eq(false) & Backup::created_at.lt(before)),
        Backup::id,
    )
    .await
}

async fn delete_failed_panel_copies(before: Timestamp) -> laravel::Result<u64> {
    PanelCopy::query()
        .filter(PanelCopy::status.eq(BackupStatus::Failed))
        .filter(PanelCopy::upload_open.eq(false) & PanelCopy::created_at.lt(before))
        .delete()
        .await
}

/// The last one of a site that passed stays, whatever its age. So does the last one that did not restore,
/// until one passes: the page warns of it. The restores of people stay too.
async fn delete_restore_tests(before: Timestamp) -> laravel::Result<u64> {
    let batch = i64::try_from(BATCH)?;
    let mut total = 0;
    loop {
        let deleted = db::query!(
            "DELETE FROM backup_restores WHERE id = ANY(ARRAY(
                SELECT id FROM backup_restores old
                WHERE purpose <> 'keep' AND finished_at < {before}
                    AND (ready_at IS NULL OR site_id IS NULL OR EXISTS (
                        SELECT 1 FROM backup_restores newer
                        WHERE newer.site_id = old.site_id AND newer.ready_at IS NOT NULL AND newer.id > old.id
                    ))
                    AND (status <> 'failed' OR site_id IS NULL OR EXISTS (
                        SELECT 1 FROM backup_restores newer
                        WHERE newer.site_id = old.site_id AND newer.purpose <> 'keep' AND newer.id > old.id
                            AND (newer.status = 'failed' OR newer.ready_at IS NOT NULL)
                    ))
                LIMIT {batch}
            ))"
        )
        .delete()
        .await?;
        total += deleted;
        if deleted < BATCH {
            return Ok(total);
        }
    }
}

async fn delete_github_deliveries(before: Timestamp) -> laravel::Result<u64> {
    delete_in_batches(
        GitHubDelivery::query().filter(GitHubDelivery::created_at.lt(before) & GitHubDelivery::pending_build.is_null()),
        GitHubDelivery::id,
    )
    .await
}

async fn delete_site_pushes(before: Timestamp) -> laravel::Result<u64> {
    delete_in_batches(SitePush::query().filter(SitePush::received_at.lt(before)), SitePush::id).await
}

async fn delete_server_changes(before: Timestamp) -> laravel::Result<u64> {
    delete_in_batches(
        ServerChange::query().filter(ServerChange::happened_at.lt(before)),
        ServerChange::id,
    )
    .await
}

/// An expired device can no longer sign in, so nothing is lost with its row.
async fn delete_expired_devices(now: Timestamp) -> laravel::Result<u64> {
    delete_in_batches(
        RememberedDevice::query().filter(RememberedDevice::expires_at.le(now)),
        RememberedDevice::id,
    )
    .await
}

async fn delete_protection_days() -> laravel::Result<u64> {
    let first = protection_sums::first_day(protection_sums::DAYS_KEPT)?;
    delete_in_batches(
        SiteProtectionDay::query().filter(SiteProtectionDay::day.lt(first)),
        SiteProtectionDay::id,
    )
    .await
}

/// No status page shows them any more. Their notes go with them.
async fn delete_old_incidents(before: Timestamp) -> laravel::Result<u64> {
    delete_in_batches(
        SiteIncident::query().filter(SiteIncident::ended_at.lt(before)),
        SiteIncident::id,
    )
    .await
}
