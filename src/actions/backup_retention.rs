//! Deletes scheduled backups that are past their time. A backup is first marked, by rules that look
//! only at the panel's own table, and then deleted by its exact name.
//! See `docs/decisions/0025-backups.md`.

use std::time::{Duration, Instant};

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use super::{backup_plans::MISSING_AFTER_DAYS, storage};
use crate::jobs::DeleteOldBackups;
use crate::models::{ActorType, AuditLog, Backup, BackupEvery, BackupPlan, BackupStatus, StorageConnection};
use crate::services::object_storage::{Bucket, StorageError};
use crate::services::public_http::Resolver;
use crate::support::counted;
use crate::support::writes::once;

/// The good backups of a site that always stay, however old they are.
const ALWAYS_KEPT: i64 = 3;

/// How long one worker has a file for itself. Deleting one takes seconds.
const CLAIM_MINUTES: i64 = 15;

/// A file that storage did not delete is tried again after so long.
const RETRY_HOURS: i64 = 6;

/// After so many failures in a row, storage has a problem and the rest waits.
const FAILURES: usize = 3;

const BATCH: u64 = 100;
const TIME_LIMIT: Duration = Duration::from_secs(20 * 60);

/// Every hour: marks what is past its time and starts deleting it, one job for each bucket.
pub async fn delete_old() -> laravel::Result<()> {
    let marked = mark().await?;
    if marked > 0 {
        tracing::info!(marked, "backups are past their time");
    }
    let due = expired().pluck(Backup::storage_connection_id).await?;
    let mut connections: Vec<u64> = due.into_iter().flatten().collect();
    connections.sort_unstable();
    connections.dedup();
    for storage_connection_id in connections {
        DeleteOldBackups { storage_connection_id }.dispatch().await?;
    }
    Ok(())
}

/// Marks the backups to delete. The first statement has all rules but the last one, and locks what it
/// finds. A restore locks its backup too, so the second statement sees every restore that began.
///
/// - Only backups that the schedule made, of a site that still exists and has its schedule on.
/// - Older than the plan keeps them.
/// - Never the last three good ones, nor the last one that passed a restore test.
/// - Nothing at all while backups or their restore tests fail, or when the newest good one is older
///   than two days: then the old ones may soon be all there is.
/// - Never one that a restore is reading.
async fn mark() -> laravel::Result<u64> {
    let now = laravel::now();
    let recent = now.minus(MISSING_AFTER_DAYS.days()).timestamp();
    let now = now.timestamp();
    let kept = ALWAYS_KEPT;
    db::transaction(async |_| {
        let past: Vec<(i64,)> = db::query!(
            "WITH live AS (
            SELECT plans.site_id, plans.keep_days FROM backup_plans plans
            JOIN sites ON sites.id = plans.site_id
            WHERE plans.every <> 'off' AND plans.failing_since IS NULL AND plans.test_failing_since IS NULL
                AND sites.removing_at IS NULL
            ORDER BY plans.id
            FOR SHARE OF plans
         ), good AS (
            SELECT backups.id, live.keep_days,
                row_number() OVER (PARTITION BY backups.site_id ORDER BY finished_at DESC, id DESC) AS place,
                row_number() OVER (PARTITION BY backups.site_id ORDER BY restore_tested_at DESC NULLS LAST, id DESC)
                    AS tested_place,
                max(finished_at) OVER (PARTITION BY backups.site_id) AS newest
            FROM backups JOIN live ON live.site_id = backups.site_id
            WHERE backups.status = 'succeeded'
         )
         SELECT backups.id FROM backups JOIN good ON good.id = backups.id
         WHERE backups.trigger = 'schedule'
            AND backups.finished_at < {now}::timestamptz - good.keep_days * interval '1 day'
            AND good.place > {kept}
            AND NOT (backups.restore_tested_at IS NOT NULL AND good.tested_place = 1)
            AND good.newest > {recent}
            AND backups.status = 'succeeded'
         ORDER BY backups.id
         FOR UPDATE OF backups"
        )
        .select_as()
        .await?;
        let ids = past.iter().map(|(id,)| id.to_string()).collect::<Vec<_>>().join(",");
        let ids = format!("{{{ids}}}");
        db::query!(
            "UPDATE backups SET status = 'expired', clean_up_at = {now}, updated_at = {now}
             WHERE id = ANY({ids}::bigint[]) AND NOT EXISTS (
                SELECT FROM backup_restores WHERE backup_id = backups.id AND status IN ('queued', 'restoring')
             )"
        )
        .update()
        .await
    })
    .await
}

fn expired() -> db::Builder<Backup> {
    Backup::query()
        .filter(Backup::status.eq(BackupStatus::Expired))
        .filter(Backup::clean_up_at.le(laravel::now().timestamp()))
}

/// Deletes the marked files of one bucket. A row goes only after storage said that its file is gone.
pub async fn delete_from(resolver: &Resolver, connection_id: u64) -> laravel::Result<()> {
    let Some(connection) = StorageConnection::query().find(connection_id).await? else {
        return Ok(());
    };
    let started = Instant::now();
    let mut deleted = Vec::new();
    let mut failures = 0;
    'batches: loop {
        let batch = expired()
            .filter(Backup::storage_connection_id.eq(connection.id))
            .order_by(Backup::clean_up_at)
            .order_by(Backup::id)
            .limit(BATCH)
            .get()
            .await?;
        if batch.is_empty() {
            break;
        }
        for backup in batch {
            if failures == FAILURES || started.elapsed() > TIME_LIMIT {
                break 'batches;
            }
            if !claim(&backup).await? {
                continue;
            }
            match Box::pin(delete_file(&connection, resolver, &backup)).await {
                Ok(()) => {
                    failures = 0;
                    this(&backup).delete().await?;
                    deleted.push(backup.domain);
                }
                Err(error) => {
                    tracing::warn!(backup_id = backup.id, %error, "could not delete an old backup");
                    failures += 1;
                    update!(this(&backup) {
                        error: Some(error.to_string()),
                        clean_up_at: Some(laravel::now().plus(RETRY_HOURS.hours()).timestamp()),
                    })
                    .await?;
                }
            }
        }
    }
    record(connection.team_id, deleted).await
}

fn this(backup: &Backup) -> db::Builder<Backup> {
    Backup::query().filter(Backup::id.eq(backup.id) & Backup::status.eq(BackupStatus::Expired))
}

/// Takes one file for this worker. The time in the condition is what a second worker loses on.
async fn claim(backup: &Backup) -> laravel::Result<bool> {
    let now = laravel::now();
    let taken = update!(this(backup).filter(Backup::clean_up_at.le(now.timestamp())) {
        clean_up_at: Some(now.plus(CLAIM_MINUTES.minutes()).timestamp())
    })
    .await?;
    Ok(taken == 1)
}

async fn delete_file(connection: &StorageConnection, resolver: &Resolver, backup: &Backup) -> Result<(), StorageError> {
    let Some(key) = &backup.object_key else {
        return Ok(());
    };
    let bucket: Bucket<'_> = storage::open(connection, resolver).await?;
    bucket.delete(key).await
}

/// One line in the Diary for one round, with the sites it was about.
async fn record(team_id: u64, mut domains: Vec<String>) -> laravel::Result<()> {
    if domains.is_empty() {
        return Ok(());
    }
    let count = domains.len() as u64;
    domains.sort_unstable();
    domains.dedup();
    once(create!(AuditLog {
        team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "backup.expire",
        target: counted(count, "old backup"),
        result: "succeeded",
        meta: Some(json!({ "names": domains })),
    }))
    .await?;
    Ok(())
}

/// What has to work again before old backups of a site are deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    Backup,
    RestoreTest,
}

/// Why nothing is deleted for a site, as the page shows it.
pub fn paused(plan: &BackupPlan, last_good_at: Option<Timestamp>) -> Option<WaitsFor> {
    let recent = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
    if plan.every == BackupEvery::Off {
        None
    } else if plan.failing_since.is_some() || last_good_at.is_some_and(|at| at <= recent) {
        Some(WaitsFor::Backup)
    } else {
        plan.test_failing_since.map(|_| WaitsFor::RestoreTest)
    }
}
