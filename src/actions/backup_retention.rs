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
use crate::models::{
    ActorType, AuditLog, Backup, BackupEvery, BackupPlan, BackupRestore, BackupStatus, Runtime, StorageConnection,
};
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
/// - Nothing at all while backups or their restore tests fail, or when the newest good one where the
///   schedule sends them is older than two days: then the old ones may soon be all there is.
/// - Never one that a restore is reading.
///
/// [`claim`] asks the first statement again before a file goes.
async fn mark() -> laravel::Result<u64> {
    let now = laravel::now().timestamp();
    db::transaction(async |_| {
        let past = past(None).await?;
        let ids = past.iter().map(|(id,)| id.to_string()).collect::<Vec<_>>().join(",");
        let ids = format!("{{{ids}}}");
        let old = Backup::query()
            .filter(db::raw!("backups.id = ANY({ids}::bigint[])"))
            .filter(!has_reader());
        update!(old {
            status: BackupStatus::Expired,
            clean_up_at: Some(now),
            updated_at: now,
        })
        .await
    })
    .await
}

/// The backups that are past their time by the rules of [`mark`], or only this one if it is.
async fn past(only: Option<i64>) -> laravel::Result<Vec<(i64,)>> {
    let now = laravel::now();
    let recent = now.minus(MISSING_AFTER_DAYS.days()).timestamp();
    let now = now.timestamp();
    let kept = ALWAYS_KEPT;
    let runtimes = serde_json::to_value(Runtime::KNOWN)?;
    db::query!(
        "WITH live AS (
            SELECT plans.site_id, plans.keep_days, plans.storage_connection_id, sites.database_kind
            FROM backup_plans plans
            JOIN sites ON sites.id = plans.site_id
            WHERE plans.every <> 'off' AND plans.failing_since IS NULL AND plans.test_failing_since IS NULL
                AND sites.removing_at IS NULL AND jsonb_exists({runtimes}::jsonb, sites.runtime)
                AND ({only}::bigint IS NULL OR plans.site_id = (SELECT site_id FROM backups WHERE id = {only}))
            ORDER BY plans.id
            FOR SHARE OF plans
         ), good AS (
            SELECT backups.id, live.keep_days,
                row_number() OVER (PARTITION BY backups.site_id ORDER BY started_at DESC, id DESC) AS place,
                row_number() OVER (PARTITION BY backups.site_id ORDER BY restore_tested_at DESC NULLS LAST, id DESC)
                    AS tested_place,
                max(started_at) FILTER (
                    WHERE backups.storage_connection_id = live.storage_connection_id
                        AND backups.database_kind = live.database_kind
                ) OVER (PARTITION BY backups.site_id) AS newest
            FROM backups JOIN live ON live.site_id = backups.site_id
            WHERE backups.status = 'succeeded' AND backups.kind = 'database'
         )
         SELECT backups.id FROM backups JOIN good ON good.id = backups.id
         WHERE backups.trigger = 'schedule'
            AND backups.started_at < {now}::timestamptz - good.keep_days * interval '1 day'
            AND good.place > {kept}
            AND NOT (backups.restore_tested_at IS NOT NULL AND good.tested_place = 1)
            AND good.newest > {recent}
            AND backups.status = 'succeeded' AND backups.kind = 'database'
            AND ({only}::bigint IS NULL OR backups.id = {only})
         ORDER BY backups.id
         FOR UPDATE OF backups"
    )
    .select_as()
    .await
}

fn has_reader() -> db::Condition {
    db::exists(BackupRestore::reading().filter(BackupRestore::backup_id.eq(Backup::id)))
}

fn expired() -> db::Builder<Backup> {
    Backup::for_work()
        .filter(Backup::status.eq(BackupStatus::Expired))
        .filter(Backup::clean_up_at.le(laravel::now().timestamp()))
        .filter(!has_reader())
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
            match Box::pin(delete_file(&connection, resolver, &backup)).await? {
                Ok(()) => {
                    failures = 0;
                    this(&backup).delete().await?;
                    deleted.push(backup.domain);
                }
                Err(error) => {
                    tracing::warn!(backup_id = backup.id, %error, "could not delete an old backup");
                    failures += 1;
                    if !error.unsure {
                        // Storage was not asked, or said no: this try did nothing to the file.
                        update!(this(&backup) {
                            deletion_sent_at: backup.deletion_sent_at
                        })
                        .await?;
                    }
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
    Backup::for_work().filter(Backup::id.eq(backup.id) & Backup::status.eq(BackupStatus::Expired))
}

/// Takes one file for this worker. The time in the condition is what a second worker loses on.
///
/// Between the mark and this, days can pass: storage did not answer, or the backups stopped working. So one
/// that Sokmo marked has to be past its time still. If it is not, it is a good backup again, unless storage was
/// asked to delete it before: then its file may be gone, and it waits.
async fn claim(backup: &Backup) -> laravel::Result<bool> {
    let now = laravel::now();
    let after = |span| Some(now.plus(span).timestamp());
    db::transaction(async |_| {
        let due = this(backup).filter(Backup::clean_up_at.le(now.timestamp()));
        let Some(mut backup) = due.lock_for_update().first().await? else {
            return Ok(false);
        };
        let goes = backup.deletion_asked_at.is_some() || {
            // For the rules it is what it was before the mark.
            update!(backup {
                status: BackupStatus::Succeeded
            })
            .await?;
            !past(Some(i64::try_from(backup.id)?)).await?.is_empty()
        };
        let (status, clean_up_at) = match (goes, backup.deletion_sent_at) {
            (true, _) => (BackupStatus::Expired, after(CLAIM_MINUTES.minutes())),
            (false, None) => (BackupStatus::Succeeded, None),
            (false, Some(_)) => (BackupStatus::Expired, after(RETRY_HOURS.hours())),
        };
        // Why it could not be deleted says nothing about a good backup.
        let error = backup.error.clone().filter(|_| status == BackupStatus::Expired);
        update!(backup {
            status,
            clean_up_at,
            error
        })
        .await?;
        Ok(goes)
    })
    .await
}

async fn delete_file(
    connection: &StorageConnection,
    resolver: &Resolver,
    backup: &Backup,
) -> laravel::Result<Result<(), StorageError>> {
    let Some(key) = &backup.object_key else {
        return Ok(Ok(()));
    };
    let bucket: Bucket<'_> = match storage::open(connection, resolver).await {
        Ok(bucket) => bucket,
        Err(error) => return Ok(Err(error)),
    };
    // From here on the file may be gone, also when no answer comes.
    update!(this(backup).filter(Backup::deletion_sent_at.is_null()) {
        deletion_sent_at: Some(laravel::now().timestamp())
    })
    .await?;
    Ok(bucket.delete(key).await)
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

/// Why nothing is deleted for a site, as the page shows it. `last_good_at` is that of its schedule.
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
