//! Backups of a site's database, from the click to the file in the team's bucket.
//!
//! The database's server does the work and goes on without the panel. The panel opens the upload,
//! signs its parts, asks how the job is going, and completes the upload only when the dump ended
//! well and storage has every byte. So half a dump never becomes a backup.
//! See `docs/decisions/0025-backups.md`.

use std::time::Duration;

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Value, json};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{BACKUP_AGENT, JobAnswer, JobProblem, JobState, MAX_PARTS, Upload, plain_line};
use sokmo_engine::mysql::{MYSQL_SITES_AGENT, main_version};

use super::databases::no_backups;
use super::{agent_updates, backup_plans, database_programs, php_versions, restores, site_data, storage};
use crate::jobs::{FollowBackup, StartBackup};
use crate::models::{
    ActorType, AuditLog, Backup, BackupKey, BackupKind, BackupStatus, BackupTrigger, Deployment, Server, ServerStatus,
    SetupStatus, Site, StopCause, StorageConnection, User, ending,
};
use crate::services::jobs;
use crate::services::object_storage::{Bucket, StorageError};
use crate::services::public_http::Resolver;
use crate::services::remote::{Connection, Remote};
use crate::support::writes::won;

/// How long the signatures of the parts work. A job ends long before that.
const SIGNED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// The server keeps a job's result for 7 days, but the upload can only be finished while it is new.
const GIVE_UP_HOURS: i64 = 24;

/// Storage that says no to the key gets some more tries in this time. Then the backup is over.
const REFUSED_MINUTES: i64 = 5;

/// How long a server may say that it does not know a job that was just sent.
const ARRIVAL_MINUTES: i64 = 3;

/// The server gets a short rest before the second try.
const RETRY_MINUTES: i64 = 10;

/// After so many stops by deploys, a backup waits until the deploys are over for a while.
pub const DEPLOY_STOPS: i16 = 2;
pub const QUIET_MINUTES: i64 = 30;

const STOPPED_BY_DEPLOY: &str = "A deploy stopped it, because deploys go first. It runs again after the deploy.";

/// The agent names no more tables than this.
const MAX_UNSTEADY: usize = 20;

const MIB: u64 = 1024 * 1024;

/// How to cut an upload into parts.
#[derive(Debug, PartialEq, Eq)]
struct Parts {
    mib: u32,
    count: usize,
}

impl Parts {
    /// Enough for twice the database, which is far more than its compressed dump. Unused
    /// signatures cost nothing. Parts are equal because some services demand it.
    fn for_database(bytes: Option<u64>) -> Self {
        let Some(bytes) = bytes else {
            return Self { mib: 16, count: 1_000 };
        };
        let needed = bytes.saturating_mul(2);
        let mib = [16, 32, 64]
            .into_iter()
            .find(|mib| needed <= u64::from(*mib) * MIB * MAX_PARTS as u64)
            .unwrap_or(128);
        let count = usize::try_from(needed.div_ceil(u64::from(mib) * MIB)).unwrap_or(MAX_PARTS);
        Self {
            mib,
            count: count.clamp(64, MAX_PARTS),
        }
    }
}

/// The places a backup passes on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupPart {
    /// It never began to read the database.
    Server,
    Database,
    Bucket,
}

impl BackupPart {
    /// Where a failed backup stopped. The row keeps only the reason, and some reasons can come up
    /// anywhere: then nobody knows.
    pub fn reached(backup: &Backup) -> Option<Self> {
        let reason = backup
            .error
            .as_deref()
            .filter(|_| backup.status == BackupStatus::Failed)?;
        let is = |problems: &[JobProblem]| {
            problems
                .iter()
                .any(|problem| problem.message_for(backup.program()) == reason)
        };
        if is(&[
            JobProblem::DumpFailed,
            JobProblem::TableLocked,
            JobProblem::TableChanged,
        ]) {
            Some(Self::Database)
        } else if is(&[
            JobProblem::UploadRefused,
            JobProblem::UploadFailed,
            JobProblem::TooLarge,
        ]) || ["torage", "bucket"].iter().any(|word| reason.contains(word))
        {
            Some(Self::Bucket)
        } else if backup.started_at.is_none()
            || is(&[JobProblem::NotStarted])
            || reason.ends_with("It never started there.")
        {
            Some(Self::Server)
        } else {
            None
        }
    }
}

/// The server a site's database is on.
pub(crate) fn database_server(site: &Site) -> u64 {
    site.database_server_id.unwrap_or(site.server_id)
}

/// Puts a backup in line. It starts as soon as no deploy and no other backup is in its way.
pub async fn request(user: &User, site: &Site, connection: Uuid) -> laravel::Result<Backup> {
    let backup = db::transaction(async |_| {
        let site = Site::query()
            .filter(Site::id.eq(site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Locked, so it cannot be removed or pointed elsewhere while it gets a backup.
        let connection = StorageConnection::query()
            .filter(StorageConnection::public_id.eq(connection) & StorageConnection::team_id.eq(site.team_id))
            .lock_for_update()
            .first()
            .await?;
        let Some(connection) = connection else {
            invalid!(storage => "Choose one of this team's storage connections.");
        };
        if site.removing() || !site.databases().exists().await? {
            invalid!(backup => "This site has no database to back up.");
        }
        if let Some(reason) = no_backups(&site, "backups") {
            invalid!(backup => reason);
        }
        let server = Box::pin(Server::find_or_fail(database_server(&site))).await?;
        if !server.on_agent() {
            invalid!(backup => backup_plans::needs_agent(&[server.name]));
        }
        let Some(key) = saved_key(site.team_id).await? else {
            invalid!(backup => "The owner must download the backup key first. Without it, nobody can open a backup.");
        };
        if Backup::query()
            .filter(Backup::site_id.eq(site.id) & Backup::status.is_in(BackupStatus::ACTIVE))
            .exists()
            .await?
        {
            invalid!(backup => "A backup of this site is already on its way.");
        }
        let backup = create!(Backup {
            team_id: site.team_id,
            site_id: Some(site.id),
            server_id: Some(database_server(&site)),
            storage_connection_id: Some(connection.id),
            kind: BackupKind::Database,
            site_name: &site.name,
            domain: &site.domain,
            database_name: site.database_name(),
            database_kind: site.database_program().key(),
            actor: &user.name,
            status: BackupStatus::Queued,
            public_key: key.public_key,
        })
        .await?;
        AuditLog::for_team(
            user,
            site.team_id,
            "backup.start",
            &site.domain,
            "succeeded",
            Some(json!({ "storage": connection.name })),
        )
        .await?;
        Ok(backup)
    })
    .await?;
    // The minute's check sends it too, so a queue that is down only delays it.
    if let Err(error) = (StartBackup { backup_id: backup.id }).dispatch().await {
        tracing::warn!(backup_id = backup.id, %error, "could not queue the backup");
    }
    Ok(backup)
}

/// The team's key, once the owner has a copy.
pub(super) async fn saved_key(team_id: u64) -> laravel::Result<Option<BackupKey>> {
    let key = BackupKey::first_where(BackupKey::team_id.eq(team_id)).await?;
    Ok(key.filter(|key| key.downloaded_at.is_some()))
}

/// Puts a site's scheduled backup in line. Call it with the site locked and no backup on its way.
pub(super) async fn enqueue_scheduled(site: &Site, connection_id: u64, key: BackupKey) -> laravel::Result<()> {
    create!(Backup {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(database_server(site)),
        storage_connection_id: Some(connection_id),
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        database_kind: site.database_program().key(),
        actor: "The schedule",
        status: BackupStatus::Queued,
        public_key: key.public_key,
        trigger: BackupTrigger::Schedule,
    })
    .await?;
    Ok(())
}

/// Whether deploys stopped this backup so often that it waits for a quiet moment, and the site had
/// a deploy a short time ago.
async fn waits_for_quiet(backup: &Backup) -> laravel::Result<bool> {
    if backup.deploy_stops < DEPLOY_STOPS {
        return Ok(false);
    }
    let quiet = laravel::now().minus(QUIET_MINUTES.minutes()).timestamp();
    Deployment::query()
        .filter(Deployment::site_id.eq(backup.site_id.unwrap_or_default()) & Deployment::finished_at.gt(quiet))
        .exists()
        .await
}

/// Before this, a worker that took a backup is gone.
fn lost() -> Timestamp {
    laravel::now()
        .minus(StartBackup::TIMEOUT_MINUTES.minutes())
        .minus(1.minute())
        .timestamp()
}

/// Whether a server works on a backup, or is about to. One that only waits for storage is not its
/// business any more.
pub(super) async fn busy(server_id: u64) -> laravel::Result<bool> {
    let taken = Backup::status.eq(BackupStatus::Queued) & Backup::claimed_at.ge(lost());
    Backup::query()
        .filter(Backup::server_id.eq(server_id))
        .filter((Backup::status.eq(BackupStatus::Running) & Backup::job_ended_at.is_null()) | taken)
        .exists()
        .await
}

/// Takes a waiting backup if nothing is in its way. The locks and their order are those of a new
/// deploy, so a deploy sees this backup or this sees the deploy.
async fn claim(id: u64) -> laravel::Result<Option<Backup>> {
    let lost = lost();
    db::transaction(async |_| {
        let waiting = Backup::query().find(id).await?;
        let Some((server_id, site_id)) = waiting.and_then(|backup| Some((backup.server_id?, backup.site_id?))) else {
            return Ok(None);
        };
        let server = Server::query()
            .filter(Server::id.eq(server_id))
            .lock_for_update()
            .first()
            .await?;
        let site = Site::query()
            .filter(Site::id.eq(site_id))
            .lock_for_update()
            .first()
            .await?;
        let backup = Backup::query()
            .filter(Backup::id.eq(id))
            .lock_for_update()
            .first()
            .await?;
        let (Some(server), Some(site), Some(mut backup)) = (server, site, backup) else {
            return Ok(None);
        };
        let in_the_way = backup.status != BackupStatus::Queued
            || backup.claimed_at.is_some_and(|at| at >= lost)
            || backup.start_after.is_some_and(|at| at > laravel::now().timestamp())
            || server.status != ServerStatus::Ready
            || server.switching_agent
            || site.removing()
            || site.setup_status == SetupStatus::Running
            || php_versions::site_busy(&site).await?
            || php_versions::removing(server.id).await?
            || database_programs::installing(server.id).await?
            || waits_for_quiet(&backup).await?
            // This one is not taken: that was looked at above.
            || busy(server.id).await?
            || restores::busy(server.id, None).await?;
        if in_the_way {
            return Ok(None);
        }
        update!(backup {
            claimed_at: Some(laravel::now().timestamp())
        })
        .await?;
        Ok(Some(backup))
    })
    .await
}

/// Starts a waiting backup on its server. Returns whether a job may be running there now.
pub async fn start(remote: &dyn Remote, resolver: &Resolver, id: u64) -> laravel::Result<bool> {
    let Some(mut backup) = Box::pin(claim(id)).await? else {
        return Ok(false);
    };
    match Box::pin(launch(remote, resolver, &mut backup)).await {
        Ok(()) => Ok(true),
        Err(reason) => {
            Box::pin(finish(resolver, id, BackupStatus::Failed, Some(&reason))).await?;
            Ok(false)
        }
    }
}

/// An error here is the reason a person reads.
async fn launch(remote: &dyn Remote, resolver: &Resolver, backup: &mut Backup) -> Result<(), String> {
    let id = backup.id;
    let unexpected = |error: laravel::Error| {
        tracing::error!(backup_id = id, %error, "could not start the backup");
        "The panel could not start the backup. Try again.".to_owned()
    };
    backup
        .load((
            Backup::site.with(Site::server),
            Backup::server,
            Backup::storage_connection,
        ))
        .await
        .map_err(unexpected)?;
    let (Some(site), Some(server), Some(connection)) = (
        Option::<Site>::clone(&backup.site),
        Option::<Server>::clone(&backup.server),
        Option::<StorageConnection>::clone(&backup.storage_connection),
    ) else {
        return Err("The site, its server or the storage connection was removed.".to_owned());
    };
    if let Some(reason) = no_backups(&site, "backups") {
        return Err(reason);
    }
    let mut server = server;

    let ssh = remote.connect(&server).await.map_err(|error| {
        tracing::warn!(backup_id = id, %error, "could not connect for a backup");
        format!("Could not connect to {}. Check the server and try again.", server.name)
    })?;
    if !ssh.agent() {
        return Err(backup_plans::needs_agent(&[server.name]));
    }
    let enough = match backup.program() {
        DatabaseKind::Postgresql => BACKUP_AGENT,
        DatabaseKind::Mysql | DatabaseKind::Mariadb => MYSQL_SITES_AGENT,
    };
    let version = Box::pin(agent_updates::keep_current_now(&ssh, &mut server, enough))
        .await
        .map_err(unexpected)?;
    if version.is_none_or(|version| version < enough) {
        let (major, minor, patch) = enough;
        return Err(format!(
            "Backups need sokmo-agent {major}.{minor}.{patch} on {}, and it could not be updated. Its server page says why.",
            server.name
        ));
    }

    // An earlier start that was cut off can have opened an upload.
    if backup.upload_open
        && let Some(key) = &backup.object_key
    {
        Box::pin(sweep(&connection, resolver, key, backup.upload_id.as_deref()))
            .await
            .map_err(|error| error.to_string())?;
    }

    // Only a guide for the number of parts, so a backup goes on without it.
    let bytes = Box::pin(site_data::database(&site, true))
        .await
        .ok()
        .map(|data| data.bytes());
    let parts = Parts::for_database(bytes);
    let bucket = storage::open(&connection, resolver)
        .await
        .map_err(|error| error.to_string())?;
    let time = laravel::now().timestamp().strftime("%Y%m%d-%H%M%S").to_string();
    let key = connection.object_key(&format!(
        "backups/{}/{time}-{}.{}",
        folder(&backup.domain),
        backup.public_id,
        ending(backup.program())
    ));
    // Saved before the upload exists: if the panel stops now, the clean-up finds it by this name.
    update!(backup {
        object_key: Some(key.clone()),
        upload_open: true,
        upload_id: None::<String>,
    })
    .await
    .map_err(unexpected)?;
    let upload = bucket.begin(&key).await.map_err(|error| error.to_string())?;
    update!(backup {
        upload_id: Some(upload.clone()),
        part_mib: Some(i32::try_from(parts.mib).unwrap_or(i32::MAX)),
    })
    .await
    .map_err(unexpected)?;
    let (url, signatures) = bucket
        .sign_parts(&key, &upload, parts.count, SIGNED_FOR)
        .map_err(|error| error.to_string())?;
    let request = jobs::back_up(
        &site,
        Upload {
            recipient: backup.public_key.clone(),
            url,
            part_mib: parts.mib,
            signatures,
        },
    );

    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let job_id: Uuid = request.id.parse().map_err(|_| "Could not name the job.".to_owned())?;
    let running = update!(Backup::query().filter(Backup::id.eq(id) & Backup::status.eq(BackupStatus::Queued)) {
        status: BackupStatus::Running,
        job_id: Some(job_id),
        started_at: Some(laravel::now().timestamp()),
    })
    .await
    .map_err(unexpected)?;
    if !won(
        running,
        Backup::query().filter(Backup::id.eq(id) & Backup::job_id.eq(job_id)),
    )
    .await
    .map_err(unexpected)?
    {
        clean_up(resolver, id).await.map_err(unexpected)?;
        return Ok(());
    }
    let answer = match jobs::start(&ssh, &request).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(backup_id = id, %error, "the server did not confirm the backup job");
            // The connection can break after the server took the job.
            match jobs::status(&ssh, &request.id).await {
                Ok(answer) => answer,
                Err(_) => return Ok(()),
            }
        }
    };
    match answer {
        JobAnswer::Job(_) => {}
        JobAnswer::Busy { .. } => {
            return Err(format!(
                "{} is still busy with another job. Try again later.",
                server.name
            ));
        }
        JobAnswer::Unknown => {
            return Err(format!(
                "{} did not accept the backup. Check the server and try again.",
                server.name
            ));
        }
    }
    // The server works from here on. Trouble in the panel does not end that, and the minute's check
    // finds the job by its ID.
    if let Err(error) = Box::pin(stop_unwanted(&ssh, resolver, id, &request.id)).await {
        tracing::error!(backup_id = id, %error, "could not look at a backup after its job began");
    }
    Ok(())
}

/// A deploy can have stopped the backup before the job arrived there.
async fn stop_unwanted(ssh: &Connection, resolver: &Resolver, id: u64, job: &str) -> laravel::Result<()> {
    let current = Backup::query().find(id).await?;
    if current.is_none_or(|backup| backup.status != BackupStatus::Running) {
        jobs::stop(ssh, job).await?;
        clean_up(resolver, id).await?;
    }
    Ok(())
}

/// The domain as a folder name. A wildcard or anything else unusual becomes a hyphen.
fn folder(domain: &str) -> String {
    domain
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// How often to look before the next minute. Nobody waits for a scheduled backup, and the workers
/// have other things to do at night.
pub async fn looks(id: u64, most: usize) -> laravel::Result<usize> {
    let backup = Backup::query().find(id).await?;
    let scheduled = backup.is_some_and(|backup| backup.trigger == BackupTrigger::Schedule);
    Ok(if scheduled { most.min(2) } else { most })
}

/// Asks the server how a running backup is going, and ends it here when it ended there. Returns
/// whether it is still running.
pub async fn follow(remote: &dyn Remote, resolver: &Resolver, id: u64) -> laravel::Result<bool> {
    let backup = Backup::query()
        .with((Backup::server, Backup::storage_connection))
        .find(id)
        .await?
        .filter(|backup| backup.status == BackupStatus::Running);
    let Some(mut backup) = backup else {
        return Ok(false);
    };
    let progress = if backup.job_ended_at.is_some() {
        Progress::Done
    } else {
        Box::pin(check(remote, &mut backup)).await?
    };
    match progress {
        Progress::Running => Ok(true),
        Progress::Trouble(note) => {
            let started = backup.started_at.unwrap_or(backup.created_at);
            if started <= laravel::now().minus(GIVE_UP_HOURS.hours()).timestamp() {
                Box::pin(finish(resolver, id, BackupStatus::Failed, Some(&note))).await?;
                return Ok(false);
            }
            if backup.error.as_deref() != Some(note.as_str()) {
                update!(Backup::query().filter(Backup::id.eq(id) & Backup::status.eq(BackupStatus::Running)) {
                    error: Some(note.clone())
                })
                .await?;
            }
            Ok(true)
        }
        Progress::Done => {
            let stored = match Box::pin(store(resolver, &backup)).await {
                Ok(stored) => stored,
                Err(error) => {
                    // The parts wait in storage, so the next check can still complete them.
                    let now = laravel::now();
                    let started = backup.started_at.unwrap_or(backup.created_at);
                    let refused_since = error
                        .refused
                        .then(|| backup.refused_since.unwrap_or_else(|| now.timestamp()));
                    let refused =
                        refused_since.is_some_and(|at| at <= now.minus(REFUSED_MINUTES.minutes()).timestamp());
                    if !refused && started > now.minus(GIVE_UP_HOURS.hours()).timestamp() {
                        update!(Backup::query().filter(Backup::id.eq(id) & Backup::status.eq(BackupStatus::Running)) {
                            error: Some(error.to_string()),
                            refused_since,
                        })
                        .await?;
                        return Ok(true);
                    }
                    Err(error.to_string())
                }
            };
            let (status, reason) = match &stored {
                Ok(()) => (BackupStatus::Succeeded, None),
                Err(reason) => (BackupStatus::Failed, Some(reason.as_str())),
            };
            Box::pin(finish(resolver, id, status, reason)).await?;
            Ok(false)
        }
        Progress::Ended(status, reason) => {
            Box::pin(finish(resolver, id, status, Some(&reason))).await?;
            Ok(false)
        }
    }
}

enum Progress {
    Running,
    /// The dump is complete and storage accepted every part.
    Done,
    Ended(BackupStatus, String),
    /// Nothing is known right now. The job goes on without the panel.
    Trouble(String),
}

async fn check(remote: &dyn Remote, backup: &mut Backup) -> laravel::Result<Progress> {
    let (Some(server), Some(job)) = (Option::<Server>::clone(&backup.server), backup.job_id) else {
        return Ok(Progress::Ended(
            BackupStatus::Failed,
            "The server was removed during the backup.".to_owned(),
        ));
    };
    let unreachable = Progress::Trouble(format!(
        "Sokmo cannot reach {} right now. The backup goes on there, and Sokmo keeps asking.",
        server.name
    ));
    let Ok(ssh) = remote.connect_for_poll(&server).await else {
        return Ok(unreachable);
    };
    let status = match jobs::status(&ssh, &job.to_string()).await {
        Ok(JobAnswer::Job(status)) => status,
        Ok(_) => {
            let arriving = backup
                .started_at
                .is_some_and(|at| at > laravel::now().minus(ARRIVAL_MINUTES.minutes()).timestamp());
            return Ok(if arriving {
                Progress::Running
            } else {
                Progress::Ended(
                    BackupStatus::Failed,
                    format!("{} does not know this backup. It never started there.", server.name),
                )
            });
        }
        Err(error) => {
            tracing::warn!(backup_id = backup.id, %error, "could not read the backup job");
            return Ok(unreachable);
        }
    };
    let progress = match (status.state, status.problem) {
        (JobState::Running, _) => Progress::Running,
        // A word from a newer agent. Only the end time tells whether it still works.
        (JobState::Unknown, _) if status.finished_at.is_none() => Progress::Running,
        (JobState::Succeeded, _) => Progress::Done,
        // Nobody asked for it here, so the schedule tries once more.
        (JobState::Stopped, _) if backup.trigger == BackupTrigger::Schedule => {
            Progress::Ended(BackupStatus::Failed, "It was stopped on the server.".to_owned())
        }
        (JobState::Stopped, _) => Progress::Ended(BackupStatus::Stopped, "It was stopped on the server.".to_owned()),
        (JobState::Failed | JobState::Unknown, problem) => Progress::Ended(
            BackupStatus::Failed,
            problem
                .map_or("The backup failed on the server.", |problem| {
                    problem.message_for(backup.program())
                })
                .to_owned(),
        ),
    };
    let running = Backup::query().filter(Backup::id.eq(backup.id) & Backup::status.eq(BackupStatus::Running));
    let now = laravel::now().timestamp();
    // The server's clock may be wrong, and the panel may hear of the end much later.
    let said = status
        .finished_at
        .and_then(|at| Timestamp::from_second(i64::try_from(at).ok()?).ok());
    let ended = said.filter(|at| *at <= now && backup.started_at.is_some_and(|started| *at >= started));
    update!(running {
        job_ended_at: matches!(progress, Progress::Done).then(|| ended.unwrap_or(now)),
        bytes: Some(i64::try_from(status.bytes)?),
        postgres_version: status.postgres.and_then(|version| i16::try_from(version).ok()),
        database_release: status.release.filter(|release| a_release(release)),
        unsteady_tables: Json(
            status
                .unsteady
                .iter()
                .take(MAX_UNSTEADY)
                .map(|name| plain_line(name))
                .collect()
        ),
        error: None::<String>,
    })
    .await?;
    backup.bytes = Some(i64::try_from(status.bytes)?);
    Ok(progress)
}

/// Whether the server sent a version, such as `9.7.4`, and not something else.
fn a_release(text: &str) -> bool {
    text.len() <= 16 && text.bytes().all(|b| b.is_ascii_digit() || b == b'.') && main_version(text).is_some()
}

/// Turns the parts into the backup. The outer error is worth another try, the inner one is final.
async fn store(resolver: &Resolver, backup: &Backup) -> Result<Result<(), String>, StorageError> {
    let (Some(connection), Some(key), Some(upload), Some(bytes)) = (
        backup.storage_connection.as_ref(),
        &backup.object_key,
        &backup.upload_id,
        backup.bytes.and_then(|bytes| u64::try_from(bytes).ok()),
    ) else {
        return Ok(Err("The storage connection was removed during the backup.".to_owned()));
    };
    let bucket = storage::open(connection, resolver).await?;
    match assemble(&bucket, key, upload, bytes, backup.part_mib).await {
        Ok(true) => {}
        Ok(false) => {
            return Ok(Err(
                "Storage does not have every part of the backup, so Sokmo threw it away. Try again.".to_owned(),
            ));
        }
        // An earlier check can have completed it without hearing the answer. The size decides.
        Err(error) if error.missing => {}
        Err(error) => return Err(error),
    }
    Ok(match bucket.size(key).await? {
        Some(size) if size == bytes => Ok(()),
        Some(_) => Err("The file in storage does not have the size of the backup, so Sokmo threw it away.".to_owned()),
        None => Err("The backup is not in storage. A clean-up rule of the bucket can remove uploads.".to_owned()),
    })
}

async fn assemble(
    bucket: &Bucket<'_>,
    key: &str,
    upload: &str,
    bytes: u64,
    part_mib: Option<i32>,
) -> Result<bool, StorageError> {
    let parts = bucket.parts(key, upload).await?;
    let size = part_mib.and_then(|mib| u64::try_from(mib).ok()).unwrap_or_default() * MIB;
    let whole = !parts.is_empty()
        && parts.iter().zip(1..).all(|(part, number)| part.number == number)
        && parts[..parts.len() - 1].iter().all(|part| part.bytes == size)
        && parts.iter().map(|part| part.bytes).sum::<u64>() == bytes;
    if whole {
        bucket.complete(key, upload, &parts).await?;
    }
    Ok(whole)
}

/// Ends a backup once. Later news about it changes nothing.
async fn finish(resolver: &Resolver, id: u64, status: BackupStatus, reason: Option<&str>) -> laravel::Result<()> {
    if Box::pin(end(id, status, reason)).await? {
        clean_up(resolver, id).await?;
    }
    Ok(())
}

/// Saves how a backup ended, and puts the next one in line when it has to run again. The site is
/// locked first, as everywhere, so nothing else can put a backup of it in line meanwhile.
async fn end(id: u64, status: BackupStatus, reason: Option<&str>) -> laravel::Result<bool> {
    db::transaction(async |_| {
        let Some(site_id) = Backup::query().find(id).await?.map(|backup| backup.site_id) else {
            return Ok(false);
        };
        let site = match site_id {
            Some(site_id) => {
                Site::query()
                    .filter(Site::id.eq(site_id))
                    .lock_for_update()
                    .first()
                    .await?
            }
            None => None,
        };
        let backup = Backup::query()
            .filter(Backup::id.eq(id))
            .lock_for_update()
            .first()
            .await?;
        let Some(mut backup) = backup.filter(|backup| backup.status.active()) else {
            return Ok(false);
        };
        let succeeded = status == BackupStatus::Succeeded;
        // However it ended, it ended because someone stopped it.
        let (status, reason) = match backup.stopping {
            Some(StopCause::Deploy) if !succeeded => (BackupStatus::Stopped, Some(STOPPED_BY_DEPLOY)),
            Some(StopCause::Person) if !succeeded => (BackupStatus::Stopped, reason),
            _ => (status, reason),
        };
        let now = laravel::now().timestamp();
        let open = backup.upload_open && !succeeded;
        update!(backup {
            status,
            error: reason,
            finished_at: Some(now),
            upload_open: open,
            clean_up_at: open.then_some(now),
        })
        .await?;

        let site = site.filter(|site| !site.removing());
        let given_up = Box::pin(backup_plans::after(&backup)).await?;
        if site.is_some() && !given_up {
            Box::pin(run_again(&backup)).await?;
        }
        // Every night's good news would hide what people did.
        if backup.trigger == BackupTrigger::Manual || (status == BackupStatus::Failed && given_up) {
            record_end(&backup).await?;
        }
        Ok(true)
    })
    .await
}

/// Puts a stopped or failed backup in line again: after a deploy always, after a failure once and
/// only for the schedule. A person who asked for a backup sees the failure and decides.
async fn run_again(ended: &Backup) -> laravel::Result<()> {
    let after_deploy = ended.status == BackupStatus::Stopped && ended.stopping == Some(StopCause::Deploy);
    let second_try =
        ended.status == BackupStatus::Failed && ended.trigger == BackupTrigger::Schedule && ended.attempt == 1;
    if !after_deploy && !second_try {
        return Ok(());
    }
    create!(Backup {
        team_id: ended.team_id,
        site_id: ended.site_id,
        server_id: ended.server_id,
        storage_connection_id: ended.storage_connection_id,
        kind: ended.kind,
        site_name: &ended.site_name,
        domain: &ended.domain,
        database_name: &ended.database_name,
        database_kind: &ended.database_kind,
        actor: &ended.actor,
        status: BackupStatus::Queued,
        public_key: &ended.public_key,
        trigger: ended.trigger,
        attempt: ended.attempt + i16::from(second_try),
        deploy_stops: ended.deploy_stops + i16::from(after_deploy),
        start_after: second_try.then(|| laravel::now().plus(RETRY_MINUTES.minutes()).timestamp()),
        worked_before: i32::try_from(ended.worked()).unwrap_or(i32::MAX),
    })
    .await?;
    Ok(())
}

async fn record_end(backup: &Backup) -> laravel::Result<()> {
    let mut meta = json!({ "bytes": backup.bytes });
    if let Some(reason) = &backup.error {
        meta["reason"] = Value::from(reason.as_str());
    }
    create!(AuditLog {
        team_id: backup.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "backup.finish",
        target: &backup.domain,
        result: match backup.status {
            BackupStatus::Succeeded => "succeeded",
            BackupStatus::Stopped => "stopped",
            _ => "failed",
        },
        meta: Some(meta),
    })
    .await?;
    Ok(())
}

/// Removes what an ended backup left in storage. A failure is tried again later, less and less
/// often, because the keys or the bucket can be gone for good.
pub async fn clean_up(resolver: &Resolver, id: u64) -> laravel::Result<()> {
    let backup = Backup::query().with(Backup::storage_connection).find(id).await?;
    let Some(mut backup) = backup.filter(|backup| backup.upload_open && !backup.status.active()) else {
        return Ok(());
    };
    let result = match (backup.storage_connection.as_ref(), &backup.object_key) {
        (Some(connection), Some(key)) => Box::pin(sweep(connection, resolver, key, backup.upload_id.as_deref())).await,
        _ => Ok(()),
    };
    if let Err(error) = result {
        tracing::warn!(backup_id = id, %error, "could not remove an unfinished upload");
        let now = laravel::now();
        let since = backup.finished_at.unwrap_or(backup.created_at);
        let age = now.timestamp().duration_since(since).as_secs();
        update!(backup {
            clean_up_at: Some(now.plus(age.clamp(60, 24 * 60 * 60).seconds()).timestamp())
        })
        .await?;
        return Ok(());
    }
    update!(backup {
        upload_open: false,
        upload_id: None::<String>,
        clean_up_at: None::<Timestamp>,
    })
    .await?;
    Ok(())
}

async fn sweep(
    connection: &StorageConnection,
    resolver: &Resolver,
    key: &str,
    upload: Option<&str>,
) -> Result<(), StorageError> {
    let bucket = storage::open(connection, resolver).await?;
    let uploads = match upload {
        Some(upload) => vec![upload.to_owned()],
        // The panel stopped between opening the upload and saving its ID.
        None => bucket.uploads_of(key).await?,
    };
    for upload in uploads {
        bucket.abort(key, &upload).await?;
    }
    // It can have been completed without the panel hearing the answer.
    if bucket.size(key).await?.is_some() {
        bucket.delete(key).await?;
    }
    Ok(())
}

/// Stops a backup because a person pressed the button, also when it only waits for storage.
pub async fn call_off(remote: &dyn Remote, resolver: &Resolver, backup: &Backup, reason: &str) -> laravel::Result<()> {
    if !Box::pin(stop(remote, resolver, backup, StopCause::Person, reason)).await? {
        Box::pin(finish(resolver, backup.id, BackupStatus::Stopped, Some(reason))).await?;
    }
    Ok(())
}

/// Stops one backup, on its server first. One that already ended well there is left to finish, and
/// the answer is `false`.
pub async fn stop(
    remote: &dyn Remote,
    resolver: &Resolver,
    backup: &Backup,
    cause: StopCause,
    reason: &str,
) -> laravel::Result<bool> {
    let active = Backup::query().filter(Backup::id.eq(backup.id) & Backup::status.is_in(BackupStatus::ACTIVE));
    // A person's stop is final, so a deploy does not take it back.
    let active = match cause {
        StopCause::Deploy => active.filter(Backup::stopping.is_null()),
        StopCause::Person => active,
    };
    update!(active { stopping: Some(cause) }).await?;
    if backup.job_ended_at.is_some() {
        return Ok(false);
    }
    if let (Some(server_id), Some(job)) = (backup.server_id, backup.job_id) {
        let server = Server::find_or_fail(server_id).await?;
        let ssh = remote.connect(&server).await?;
        if let JobAnswer::Job(status) = jobs::stop(&ssh, &job.to_string()).await?
            && status.state == JobState::Succeeded
        {
            return Ok(false);
        }
    }
    Box::pin(finish(resolver, backup.id, BackupStatus::Stopped, Some(reason))).await?;
    Ok(true)
}

/// Makes room for a deploy: `pg_dump` holds locks that a migration would wait for, and every later
/// query would wait behind the migration. A backup that has not started yet just waits.
pub async fn give_way(remote: &dyn Remote, resolver: &Resolver, site: &Site) -> laravel::Result<()> {
    let started = Backup::status.eq(BackupStatus::Running) | Backup::claimed_at.is_not_null();
    let at_work = started & Backup::job_ended_at.is_null();
    stop_active(remote, resolver, site, at_work, StopCause::Deploy, STOPPED_BY_DEPLOY).await
}

/// Stops the site's backup before its database is removed.
pub async fn stop_for_removal(remote: &dyn Remote, resolver: &Resolver, site: &Site) -> laravel::Result<()> {
    let any = Backup::id.gt(0);
    let reason = "The site was removed during the backup.";
    stop_active(remote, resolver, site, any, StopCause::Person, reason).await
}

async fn stop_active(
    remote: &dyn Remote,
    resolver: &Resolver,
    site: &Site,
    which: impl db::IntoCondition,
    cause: StopCause,
    reason: &str,
) -> laravel::Result<()> {
    let active = Backup::query()
        .filter(Backup::site_id.eq(site.id) & Backup::status.is_in(BackupStatus::ACTIVE))
        .filter(which)
        .get()
        .await?;
    for backup in active {
        Box::pin(stop(remote, resolver, &backup, cause, reason)).await?;
    }
    Ok(())
}

/// Every minute: starts what waits, asks about what runs and removes what failed ones left.
pub async fn move_along(resolver: &Resolver) -> laravel::Result<()> {
    if let Err(error) = Box::pin(backup_plans::start_due()).await {
        tracing::error!(%error, "could not start the scheduled backups");
    }
    let now = laravel::now();
    let unfinished = Backup::query()
        .filter(
            Backup::status.is_in(BackupStatus::ACTIVE)
                | (Backup::upload_open.eq(true) & Backup::clean_up_at.le(now.timestamp())),
        )
        .order_by(Backup::id)
        .get()
        .await?;
    let busy: Vec<_> = unfinished
        .iter()
        .filter(|backup| backup.status == BackupStatus::Running && backup.job_ended_at.is_none())
        .filter_map(|backup| backup.server_id)
        .collect();
    for backup in unfinished {
        let backup_id = backup.id;
        if backup.status != BackupStatus::Queued {
            FollowBackup { backup_id }.dispatch().await?;
        } else if backup.site_id.is_none() || backup.server_id.is_none() {
            let reason = "The site or its server was removed before the backup started.";
            Box::pin(finish(resolver, backup_id, BackupStatus::Stopped, Some(reason))).await?;
        } else if backup.trigger == BackupTrigger::Manual
            && backup.created_at <= now.minus(GIVE_UP_HOURS.hours()).timestamp()
        {
            let reason = "It could not start for a day. Check the server, its deploys and its other backups.";
            Box::pin(finish(resolver, backup_id, BackupStatus::Failed, Some(reason))).await?;
        } else if backup.start_after.is_none_or(|at| at <= now.timestamp())
            && !backup.server_id.is_some_and(|server| busy.contains(&server))
        {
            StartBackup { backup_id }.dispatch().await?;
        }
    }
    Ok(())
}

/// How long a file that a person deletes is left to that request. Then the hourly clean-up takes over.
const DELETE_MINUTES: i64 = 15;

/// Deletes a backup and its file. With `keep_file` only the panel forgets it, for a bucket that is
/// gone. The inner error says why storage did not delete the file; the backup then stays.
///
/// It is marked before its file goes, so that no restore begins from it meanwhile.
pub async fn remove(
    user: &User,
    resolver: &Resolver,
    backup: &Backup,
    keep_file: bool,
) -> laravel::Result<Result<(), StorageError>> {
    let until = laravel::now().plus(DELETE_MINUTES.minutes()).timestamp();
    let backup = db::transaction(async |_| {
        let mut backup = Backup::query()
            .filter(Backup::id.eq(backup.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if backup.status.active() {
            invalid!(backup => "This backup is still on its way. Stop it first.");
        }
        if backup.being_restored().await? {
            invalid!(backup => "A restore is reading this backup. Delete it when that is done.");
        }
        if keep_file {
            forget(user, &backup, true).await?;
            return Ok(None);
        }
        let before = backup.clone();
        if matches!(backup.status, BackupStatus::Succeeded | BackupStatus::Expired) {
            update!(backup {
                status: BackupStatus::Expired,
                clean_up_at: Some(until),
            })
            .await?;
        }
        Ok(Some(before))
    })
    .await?;
    let Some(mut backup) = backup else {
        return Ok(Ok(()));
    };
    backup.load(Backup::storage_connection).await?;
    if let (Some(connection), Some(key)) = (backup.storage_connection.as_ref(), &backup.object_key) {
        let removed = if backup.upload_open {
            Box::pin(sweep(connection, resolver, key, backup.upload_id.as_deref())).await
        } else if matches!(backup.status, BackupStatus::Succeeded | BackupStatus::Expired) {
            match storage::open(connection, resolver).await {
                Ok(bucket) => bucket.delete(key).await,
                Err(error) => Err(error),
            }
        } else {
            Ok(())
        };
        if let Err(error) = removed {
            let marked = Backup::query()
                .filter(Backup::id.eq(backup.id) & Backup::status.eq(BackupStatus::Expired))
                .filter(Backup::clean_up_at.eq(until));
            update!(marked {
                status: backup.status,
                clean_up_at: backup.clean_up_at,
            })
            .await?;
            return Ok(Err(error));
        }
    }
    db::transaction(async |_| forget(user, &backup, false).await).await?;
    Ok(Ok(()))
}

async fn forget(user: &User, backup: &Backup, keep_file: bool) -> laravel::Result<()> {
    Backup::query().filter(Backup::id.eq(backup.id)).delete().await?;
    AuditLog::for_team(
        user,
        backup.team_id,
        "backup.delete",
        &backup.domain,
        "succeeded",
        Some(json!({ "file_kept": keep_file, "backup_at": backup.created_at })),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_hold_twice_the_database_within_the_limits_of_s3() {
        const GIB: u64 = 1024 * MIB;
        for (bytes, mib, count) in [
            (Some(0), 16, 64),
            (Some(8 * MIB), 16, 64),
            (Some(GIB), 16, 128),
            (Some(100 * GIB), 32, 6400),
            (Some(300 * GIB), 64, 9600),
            (Some(600 * GIB), 128, 9600),
            (Some(u64::MAX), 128, 10_000),
            (None, 16, 1000),
        ] {
            assert_eq!(Parts::for_database(bytes), Parts { mib, count }, "{bytes:?}");
        }
    }

    #[test]
    fn a_domain_cannot_leave_its_folder() {
        assert_eq!(folder("shop.example.com"), "shop.example.com");
        assert_eq!(folder("*.example.com/../a?b"), "-.example.com-..-a-b");
    }
}
