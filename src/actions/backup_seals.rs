//! The file that is restored is the file that was made.
//!
//! Each backup file has a key of its own in its first bytes, closed with the key of the team. The panel remembers a
//! hash of it when the backup is complete. A file with another key is not the file of this backup. A key that
//! already belongs to another backup is not given to a server either: a server may read the backups of its own site
//! and no others. Nobody without the key of a file can change what is in it.

use std::time::{Duration, Instant};

use laravel::model::create;
use laravel::time::ToSpan;
use laravel::{cache, db};
use serde_json::json;

use super::storage;
use crate::jobs::SealBackups;
use crate::models::{ActorType, AuditLog, Backup, BackupKey, BackupSeal, BackupStatus, StorageConnection, newest_of};
use crate::services::backup_files;
use crate::services::object_storage::{Bucket, StorageError};
use crate::services::public_http::Resolver;
use crate::support::counted;
use crate::support::writes::once;

const BATCH: u64 = 100;
const TIME_LIMIT: Duration = Duration::from_secs(20 * 60);
/// A person waits for the restore. One question takes far less than a second, so this is enough for hundreds.
const TIME_BEFORE_A_RESTORE: Duration = Duration::from_secs(5 * 60);
/// So long nobody asks again for a file that is gone or closed. Otherwise many of them use up the time of each check.
const REMEMBER_DAYS: i64 = 1;
/// Backups that a line in the Diary names.
const NAMED: usize = 10;

/// What the panel knows about a file from its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum File {
    /// The one that was made for this backup.
    Own,
    /// Another one lies in its place.
    Replaced,
    /// The one of another backup, which has had this key for longer.
    OfAnother,
    /// The key of the team does not open it.
    Unreadable,
}

/// Whose file this key is. The first time, it becomes the one of this backup, and it never goes to another one.
pub async fn claim(backup: &Backup, file_key: &str) -> laravel::Result<File> {
    let seal = backup_files::seal(file_key);
    db::transaction(async |_| {
        let known = BackupSeal::query()
            .filter(BackupSeal::backup_id.eq(backup.id) | BackupSeal::seal.eq(&seal))
            .lock_for_update()
            .get()
            .await?;
        if let Some(own) = known.iter().find(|one| one.backup_id == backup.id) {
            return Ok(if own.seal == seal { File::Own } else { File::Replaced });
        }
        if !known.is_empty() {
            return Ok(File::OfAnother);
        }
        create!(BackupSeal {
            team_id: backup.team_id,
            backup_id: backup.id,
            seal: &seal,
        })
        .await?;
        Ok(File::Own)
    })
    .await
}

/// Claims the key of a file that just arrived in storage, or that is there since before the panel remembered them.
pub async fn claim_stored(bucket: &Bucket<'_>, object: &str, backup: &Backup) -> Result<File, StorageError> {
    let start = bucket.beginning(object).await?;
    let claimed = async {
        let Some(team_key) = BackupKey::first_where(BackupKey::team_id.eq(backup.team_id)).await? else {
            return Ok(File::Unreadable);
        };
        match backup_files::file_key(&start, &team_key.private_key) {
            Ok(file_key) => claim(backup, &file_key).await,
            Err(problem) => {
                tracing::warn!(backup_id = backup.id, ?problem, "a backup does not open");
                Ok(File::Unreadable)
            }
        }
    };
    claimed.await.map_err(|error| {
        tracing::error!(backup_id = backup.id, %error, "could not remember the key of a backup");
        StorageError::new("The panel could not check the backup. It tries again.")
    })
}

/// Every hour: backups whose key is not known yet, one job for each bucket. All are done after the first time.
pub async fn seal_old() -> laravel::Result<()> {
    let mut connections: Vec<u64> = unsealed()
        .distinct()
        .pluck(Backup::storage_connection_id)
        .await?
        .into_iter()
        .flatten()
        .collect();
    connections.sort_unstable();
    for storage_connection_id in connections {
        SealBackups { storage_connection_id }.dispatch().await?;
    }
    Ok(())
}

fn unsealed() -> db::Builder<Backup> {
    // Also of a kind that only a newer panel knows: its file can be older than a copy of it.
    Backup::query()
        .filter(Backup::status.eq(BackupStatus::Succeeded) & Backup::storage_connection_id.is_not_null())
        .filter(!Backup::id.is_in(BackupSeal::query().select_column(BackupSeal::backup_id)))
}

/// Oldest first, so a copy never comes before the file it was made from.
pub async fn seal_in(resolver: &Resolver, connection_id: u64) -> laravel::Result<()> {
    let Some(connection) = StorageConnection::query().find(connection_id).await? else {
        return Ok(());
    };
    let bucket = match storage::open(&connection, resolver).await {
        Ok(bucket) => bucket,
        Err(error) => {
            tracing::warn!(connection_id, %error, "could not open the storage of old backups");
            return Ok(());
        }
    };
    let mut bad = Vec::new();
    let everything = i64::MAX.cast_unsigned();
    look_at(&bucket, connection_id, everything, true, &mut bad).await?;
    tell(&connection, &bad).await
}

/// Before a backup without a key gets one: the older ones of the same storage go first, so that who restores first
/// does not decide whose file it is. Returns the one that has no answer yet.
pub async fn settle_older(bucket: &Bucket<'_>, backup: &Backup) -> laravel::Result<Option<Backup>> {
    let Some(connection_id) = backup.storage_connection_id else {
        return Ok(None);
    };
    if BackupSeal::query()
        .filter(BackupSeal::backup_id.eq(backup.id))
        .exists()
        .await?
    {
        return Ok(None);
    }
    let left = look_at(bucket, connection_id, backup.id, false, &mut Vec::new()).await?;
    if left.is_some() {
        SealBackups {
            storage_connection_id: connection_id,
        }
        .dispatch()
        .await?;
    }
    Ok(left)
}

/// Goes through the backups before `end`. What does not open goes into `bad`. Returns the one where it stopped: the
/// time was over, or storage did not answer. It never goes past that one, because a later file can be a copy of it.
/// The check of every hour leaves out what was out of reach. A restore asks again, because storage may be open now.
async fn look_at(
    bucket: &Bucket<'_>,
    connection_id: u64,
    end: u64,
    hourly: bool,
    bad: &mut Vec<Backup>,
) -> laravel::Result<Option<Backup>> {
    let started = Instant::now();
    let time_limit = if hourly { TIME_LIMIT } else { TIME_BEFORE_A_RESTORE };
    let mut last = 0;
    loop {
        let batch = unsealed()
            .filter(Backup::storage_connection_id.eq(connection_id))
            .filter(Backup::id.gt(last) & Backup::id.lt(end))
            .order_by(Backup::id)
            .limit(BATCH)
            .get()
            .await?;
        if batch.is_empty() {
            return Ok(None);
        }
        let skipped: Vec<Option<bool>> = cache::many(batch.iter().map(|backup| out_of_reach(backup.id))).await?;
        for (backup, skipped) in batch.into_iter().zip(skipped) {
            last = backup.id;
            if hourly && skipped.is_some() {
                continue;
            }
            if started.elapsed() > time_limit {
                return Ok(Some(backup));
            }
            let Some(object) = &backup.object_key else { continue };
            match Box::pin(claim_stored(bucket, object, &backup)).await {
                Ok(File::Own) => {}
                Ok(_) => bad.push(backup),
                Err(error) => {
                    // A person deleted it in the bucket, or storage keeps it closed, such as in an archive. Some
                    // services say only 404, and the question for the size tells that from a wrong address.
                    if error.missing
                        || error.refused
                        || error.field.is_none() && matches!(bucket.size(object).await, Ok(None))
                    {
                        cache::put(&out_of_reach(backup.id), true, REMEMBER_DAYS.days()).await?;
                        continue;
                    }
                    tracing::warn!(backup_id = backup.id, %error, "could not read the start of an old backup");
                    return Ok(Some(backup));
                }
            }
        }
    }
}

fn out_of_reach(backup_id: u64) -> String {
    format!("backup-seals:out-of-reach:{backup_id}")
}

/// How a person finds it in the list of backups, which shows when it began.
pub fn name(backup: &Backup) -> String {
    let at = backup.started_at.unwrap_or(backup.created_at);
    format!("{} of {}", backup.domain, at.strftime("%-d %b %Y %H:%M UTC"))
}

fn shortened(mut names: Vec<String>) -> Vec<String> {
    let more = names.len().saturating_sub(NAMED);
    if more > 0 {
        names.truncate(NAMED);
        names.push(format!("and {more} more"));
    }
    names
}

/// One line in the Diary, and another one only for a backup that is not in the last line. They keep no key: their
/// file can come back, and a restore says what is wrong with it.
async fn tell(connection: &StorageConnection, bad: &[Backup]) -> laravel::Result<()> {
    if bad.is_empty() {
        return Ok(());
    }
    let ids: Vec<u64> = bad.iter().map(|backup| backup.id).collect();
    let last = newest_of(AuditLog::query(), AuditLog::team_id, connection.team_id)
        .filter(AuditLog::action.eq("backup.check"))
        .filter(db::col("meta->storage_connection_id").eq(connection.id))
        .first()
        .await?;
    let told = last.and_then(|row| row.meta).map(|meta| meta["backup_ids"].clone());
    let told = told.as_ref().and_then(|ids| ids.as_array());
    if told.is_some_and(|told| ids.iter().all(|id| told.contains(&json!(id)))) {
        return Ok(());
    }
    once(create!(AuditLog {
        team_id: connection.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "backup.check",
        target: counted(bad.len() as u64, "old backup"),
        result: "failed",
        meta: Some(json!({
            "names": shortened(bad.iter().map(name).collect()), "backup_ids": ids, "storage_connection_id": connection.id,
            "reason": format!(
                "The files in {} do not open with the backup key, or they belong to other backups.",
                connection.bucket
            ),
        })),
    }))
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_of_backups_ends_with_how_many_more() {
        let names = |count: usize| shortened((1..=count).map(|n| format!("backup {n}")).collect());
        assert_eq!(names(10).len(), 10);
        let long = names(13);
        assert_eq!(
            (long.len(), long[9].as_str(), long[10].as_str()),
            (11, "backup 10", "and 3 more")
        );
    }
}
