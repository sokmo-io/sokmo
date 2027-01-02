//! Backups of a site's database, from the click to the file in the team's bucket.
//!
//! The database's server does the work and goes on without the panel. The panel opens the upload,
//! signs its parts, asks how the job is going, and completes the upload only when the dump ended
//! well and storage has every byte. So half a dump never becomes a backup.
//! See `docs/decisions/0025-backups.md`.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Timestamp, ZonedDateTime};
use laravel::validation::invalid;
use serde_json::{Value, json};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{BACKUP_AGENT, JobAnswer, JobLimits, JobProblem, JobRequest, JobState, Upload, plain_line};
use sokmo_engine::mysql::{agent_for, main_version};
use tokio::time::timeout;

pub(crate) use super::backup_locks::database_server;
use super::backup_locks::lock_sites;
pub(super) use super::backup_locks::{lock_for_backup, lock_for_schedule};
use super::status_report::array;
use super::{
    agent_updates,
    backup_parts::{Parts, assemble},
    backup_plans,
    backup_seals::{self, File},
    backup_storage::turn_at_storage,
    claims, database_programs, deployments, php_versions, restore_tests, restores, site_changes, storage,
};
use crate::jobs::{FollowBackup, StartBackup};
use crate::models::{
    ActorType, AuditLog, Backup, BackupKey, BackupKind, BackupPart, BackupStatus, BackupTrigger, Deployment, FirstTry,
    Server, ServerStatus, SetupStatus, Site, StopCause, StorageConnection, User, ending,
};
use crate::services::jobs::{self, Start};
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

/// Storage that answers sooner costs nobody a worker, so the next minute may ask again.
const QUICK_ANSWER: Duration = Duration::from_secs(10);

/// The server gets a short rest before the second try.
const RETRY_MINUTES: i64 = 10;

/// After so many stops by deploys, a backup waits until the deploys are over for a while.
pub const DEPLOY_STOPS: i16 = 2;
pub const QUIET_MINUTES: i64 = 30;

const STOPPED_BY_DEPLOY: &str = "A deploy stopped it, because deploys go first. It runs again after the deploy.";

/// The agent names no more tables than this.
const MAX_UNSTEADY: usize = 20;

impl BackupPart {
    /// Where a failed backup stopped. The row keeps only the reason, and some reasons can come up
    /// anywhere: then nobody knows.
    pub fn reached(backup: &Backup) -> Option<Self> {
        let reason = backup
            .error
            .as_deref()
            .filter(|_| backup.known_status() == BackupStatus::Failed)?;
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
            JobProblem::UploadPartLimit,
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

/// Puts a backup in line. It starts as soon as no deploy and no other backup is in its way.
pub async fn request(user: &User, site: &Site, connection: Uuid) -> laravel::Result<Backup> {
    // Boxed: with the request around it, the future would be too large for the stack of a worker.
    let backup = Box::pin(db::transaction(async |_| {
        let site = lock_for_backup(&[site.id]).await?.pop().or_abort(404)?;
        crate::actions::site_move::check(&site, "backup").await?;
        // Locked, so it cannot be removed or pointed elsewhere while it gets a backup.
        let connection = StorageConnection::query()
            .filter(StorageConnection::public_id.eq(connection) & StorageConnection::team_id.eq(site.team_id))
            .lock_for_update()
            .first()
            .await?;
        let Some(connection) = connection else {
            invalid!(storage => "Choose one of this team's storage connections.");
        };
        storage::check_for_backups(&connection).await?;
        if site.removing() || !site.databases().exists().await? {
            invalid!(backup => "This site has no database to back up.");
        }
        let server = Box::pin(Server::find_or_fail(database_server(&site))).await?;
        if !server.known() { invalid!(backup => Server::UNKNOWN); }
        if !server.on_agent() {
            invalid!(backup => backup_plans::needs_agent(&[server.name]));
        }
        let Some(key) = saved_key(site.team_id).await? else {
            invalid!(backup => "The owner must download the backup key first. Without it, nobody can open a backup.");
        };
        let active = Backup::busy_on(&site)
            .lock_for_update()
            .get()
            .await?;
        if active.iter().any(|backup| backup.known_status() == BackupStatus::Unknown) {
            invalid!(backup => "Sokmo cannot read an unfinished backup of this site. Update Sokmo before starting another.");
        }
        let backup = match active.into_iter().next() {
            Some(retry) if only_waits(&retry) => Box::pin(take_over(retry, user, connection.id)).await?,
            Some(_) => invalid!(backup => "A backup of this site is already on its way."),
            None => {
                let first = Box::pin(backup_plans::waits_for_first(&site)).await?;
                create!(Backup {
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
                    first,
                })
                .await?
            }
        };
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
    }))
    .await?;
    // The minute's check sends it too, so a queue that is down only delays it.
    if let Err(error) = (StartBackup { backup_id: backup.id }).dispatch().await {
        tracing::warn!(backup_id = backup.id, %error, "could not queue the backup");
    }
    Ok(backup)
}

/// The second try of the schedule waits for its time, and no worker has it yet.
fn only_waits(backup: &Backup) -> bool {
    backup.status == BackupStatus::Queued && backup.start_after.is_some() && backup.claimed_at.is_none()
}

/// A person does not have to wait for the second try. It is their backup from then on, so it stays until a
/// person deletes it. In another place than that of the schedule it is not the first one any more, and the
/// schedule gets its try after it, see [`backup_plans::try_again_at_home`].
async fn take_over(mut retry: Backup, user: &User, connection_id: u64) -> laravel::Result<Backup> {
    let place = backup_plans::place_of(retry.site_id.unwrap_or_default()).await?;
    update!(retry {
        first: retry.first && place == Some(connection_id),
        start_after: None::<Timestamp>,
        trigger: BackupTrigger::Manual,
        actor: &user.name,
        storage_connection_id: Some(connection_id),
    })
    .await?;
    Ok(retry)
}

/// The team's key, once the owner has a copy.
pub(super) async fn saved_key(team_id: u64) -> laravel::Result<Option<BackupKey>> {
    let key = BackupKey::first_where(BackupKey::team_id.eq(team_id)).await?;
    Ok(key.filter(|key| key.downloaded_at.is_some()))
}

/// Puts a site's scheduled backup in line. Call it with the site locked and no backup on its way.
pub(super) async fn enqueue_scheduled(
    site: &Site,
    connection_id: u64,
    key: &BackupKey,
    first: bool,
) -> laravel::Result<Backup> {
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
        public_key: &key.public_key,
        trigger: BackupTrigger::Schedule,
        first,
    })
    .await
}

/// When a second try begins that is put in line now.
pub(super) fn second_try_at() -> Timestamp {
    laravel::now().plus(RETRY_MINUTES.minutes()).timestamp()
}

/// What the second try keeps of the first one, which failed.
pub(super) fn first_try(failed: &Backup) -> FirstTry {
    FirstTry {
        storage_connection_id: failed.storage_connection_id,
        database_kind: failed.database_kind.clone(),
        error: failed.error.clone(),
        stopped_at: BackupPart::reached(failed),
    }
}

/// [`go_on`] for servers whose sites just got a first copy to make. The minute's check does it too, so
/// trouble here only delays it.
pub(super) async fn begin(servers: &[u64]) {
    for server_id in servers {
        if let Err(error) = Box::pin(go_on(*server_id)).await {
            tracing::warn!(server_id, %error, "could not begin the first copies of a server");
        }
    }
}

/// [`go_on`] once a backup ended: also after one that is no first copy, a first one can wait. One that still
/// waits or runs changes nothing.
pub async fn after_job(id: u64) -> laravel::Result<()> {
    let backup = Backup::for_work().find(id).await?;
    match backup.filter(|backup| !backup.status.active()) {
        Some(Backup {
            server_id: Some(server_id),
            ..
        }) => Box::pin(go_on(server_id)).await,
        _ => Ok(()),
    }
}

/// What a server does next when it is done with a first copy: open it, or else copy the next site. So many
/// sites do not wait a minute for each step. Only first copies need this: at night nobody waits.
pub async fn go_on(server_id: u64) -> laravel::Result<()> {
    if restore_tests::go_on(server_id).await? {
        return Ok(());
    }
    let now = laravel::now().timestamp();
    let next = Backup::for_work()
        // The state stands in the SQL, or PostgreSQL cannot use the index `backups_unfinished` for any state.
        .filter(Backup::server_id.eq(server_id) & Backup::first.eq(true) & db::raw!("backups.status = 'queued'"))
        .filter(Backup::start_after.is_null() | Backup::start_after.le(now))
        .filter(Backup::not_held())
        .order_by(Backup::id)
        .first()
        .await?;
    if let Some(backup) = next {
        StartBackup { backup_id: backup.id }.dispatch().await?;
    }
    Ok(())
}

/// Whether deploys stopped this backup so often that it waits for a quiet moment, and the site had
/// a deploy a short time ago.
async fn waits_for_quiet(backup: &Backup) -> laravel::Result<bool> {
    if backup.deploy_stops < DEPLOY_STOPS {
        return Ok(false);
    }
    let quiet = laravel::now().minus(QUIET_MINUTES.minutes()).timestamp();
    let recent = Deployment::query()
        .filter(Deployment::site_id.eq(backup.site_id.unwrap_or_default()) & Deployment::finished_at.gt(quiet))
        .order_by(Deployment::created_at.desc())
        .value(Deployment::id)
        .await?;
    Ok(recent.is_some())
}

/// Whether a server works on a backup, or is about to. One that only waits for storage is not its
/// business any more.
pub(super) async fn busy(server_id: u64) -> laravel::Result<bool> {
    let claimed = Backup::claimed_at.ge(claims::lost());
    let taken = Backup::status.eq(BackupStatus::Queued) & claimed.clone();
    let running = Backup::status.eq(BackupStatus::Running) & Backup::job_ended_at.is_null();
    let readable = Backup::site_id.is_null() | Backup::site_id.is_in(Site::work_ids());
    let known = Backup::kind.eq(BackupKind::Database) & (running | taken) & readable;
    Backup::query()
        .filter(Backup::server_id.eq(server_id))
        .filter(known | unknown_at_work())
        .exists()
        .await
}

/// One that only a newer panel knows, itself or its site, and that a server can still work on. As for restores,
/// allow an hour beyond the server's limit for a job we cannot follow.
fn unknown_at_work() -> db::Condition {
    let limit = i64::from(JobLimits::STREAMED_DUMP.seconds) + 3600;
    let since = laravel::now().minus(limit.seconds()).timestamp();
    let sent = Backup::job_id.is_not_null() & Backup::started_at.gt(since);
    let site = Site::query().filter(!Site::known_runtime()).select_column(Site::id);
    let of_a_newer_site = Backup::finished_at.is_null() & Backup::site_id.is_in(site);
    (Backup::unknown_work() | of_a_newer_site)
        & Backup::job_ended_at.is_null()
        & (sent | Backup::claimed_at.ge(claims::lost()))
}

/// Whether this version knows the backup and the language of its site.
pub async fn may_work(backup: &Backup) -> laravel::Result<bool> {
    Backup::for_work().filter(Backup::id.eq(backup.id)).exists().await
}

enum Claim {
    Taken(Box<Backup>),
    Waits,
    /// It ended here, because it is not wanted any more.
    Over,
}

/// Takes a waiting backup if nothing is in its way. The locks and their order are those of a new
/// deploy, so a deploy sees this backup or this sees the deploy.
async fn claim(id: u64) -> laravel::Result<Claim> {
    let lost = claims::lost();
    db::transaction(async |_| {
        let waiting = Backup::for_work().find(id).await?;
        let Some(site_id) = waiting.and_then(|backup| backup.site_id) else {
            return Ok(Claim::Waits);
        };
        let Some(current) = Site::for_work().find(site_id).await? else {
            return Ok(Claim::Waits);
        };
        let server = Server::query()
            .lock_for_update()
            .find(database_server(&current))
            .await?;
        let site = Site::for_work().lock_for_update().find(site_id).await?;
        let backup = Backup::for_work().lock_for_update().find(id).await?;
        let (Some(server), Some(site), Some(mut backup)) = (server, site, backup) else {
            return Ok(Claim::Waits);
        };
        if database_server(&site) != server.id
            || !server.known()
            || backup.status != BackupStatus::Queued
            || backup.claimed_at.is_some_and(|at| at >= lost)
        {
            return Ok(Claim::Waits);
        }
        if !site.uses_program() {
            Box::pin(end(
                id,
                BackupStatus::Stopped,
                Some("This site has no database to back up."),
            ))
            .await?;
            return Ok(Claim::Over);
        }
        if backup.trigger == BackupTrigger::Schedule
            && backup_plans::called_off(site.id, backup.created_at, backup.first).await?
        {
            Box::pin(end(id, BackupStatus::Stopped, Some(backup_plans::TURNED_OFF))).await?;
            return Ok(Claim::Over);
        }
        let in_the_way = backup.start_after.is_some_and(|at| at > laravel::now().timestamp())
            || server.known_status() != ServerStatus::Ready
            || server.switch_holds_work()
            || site.removing()
            || site.setup_status.is_busy()
            // A build does not touch the database, and the deploy after it makes a backup give way.
            || !deployments::only_building(&site).await?
            || site_changes::running(site.id).await?
            || php_versions::removing(server.id).await?
            || database_programs::installing(server.id).await?
            || waits_for_quiet(&backup).await?
            // This one is not taken: that was looked at above.
            || Backup::unknown_on(site.id).exists().await?
            || busy(server.id).await?
            || restores::busy(server.id, None).await?
            // Each first copy is opened before the next one is made. Any other backup goes before the test,
            // so it may not wait for it.
            || (backup.first && restore_tests::first_waits(server.id).await?);
        if in_the_way {
            return Ok(Claim::Waits);
        }
        update!(backup {
            server_id: Some(server.id),
            claimed_at: Some(claims::time())
        })
        .await?;
        Ok(Claim::Taken(Box::new(backup)))
    })
    .await
}

/// Starts a waiting backup on its server. Returns whether a job may be running there now.
pub async fn start(remote: &dyn Remote, resolver: &Resolver, id: u64) -> laravel::Result<bool> {
    let backup = match Box::pin(claim(id)).await? {
        Claim::Taken(backup) => *backup,
        Claim::Waits => return Ok(false),
        Claim::Over => {
            Box::pin(clean_up(resolver, id)).await?;
            return Ok(false);
        }
    };
    let mut mine = Mine {
        id,
        times: claims::Times::new(backup.claimed_at),
    };
    let work = Box::pin(start_taken(remote, resolver, backup));
    let Some(started) = claims::hold(&mut mine, work).await else {
        tracing::warn!(backup_id = id, "another worker took over the start of a backup");
        return Ok(false);
    };
    started
}

/// The claim of the worker that makes this start.
struct Mine {
    id: u64,
    times: claims::Times,
}

impl claims::Claim for Mine {
    async fn renew(&mut self) -> laravel::Result<bool> {
        if self.times.too_old() {
            return Ok(false);
        }
        let now = Some(claims::time());
        let waiting = Backup::known().filter(Backup::id.eq(self.id) & Backup::status.eq(BackupStatus::Queued));
        let known = Backup::claimed_at.eq(self.times.at) | Backup::claimed_at.eq(self.times.sent);
        self.times.sent = now;
        let renewed = update!(waiting.clone().filter(known) {
            claimed_at: now
        })
        .await?;
        if won(renewed, waiting.clone().filter(Backup::claimed_at.eq(now))).await? {
            self.times.at = now;
            return Ok(true);
        }
        Ok(!waiting.filter(Backup::claimed_at.is_not_null()).exists().await?)
    }
}

async fn start_taken(remote: &dyn Remote, resolver: &Resolver, mut backup: Backup) -> laravel::Result<bool> {
    let id = backup.id;
    // An earlier start that was cut off can have opened an upload.
    if backup.upload_open {
        backup.load(Backup::storage_connection).await?;
        match Box::pin(sweep_in_turn(resolver, &mut backup)).await? {
            Swept::Clean => {}
            Swept::NoTurn => {
                // The next minute asks again.
                let queued = Backup::status.eq(BackupStatus::Queued);
                update!(Backup::known().filter(Backup::id.eq(id) & queued) {
                    claimed_at: None::<Timestamp>
                })
                .await?;
                return Ok(false);
            }
            Swept::Trouble(reason) => {
                // Storage was just asked, so the clean-up waits for the next minute.
                Box::pin(end(id, BackupStatus::Failed, Some(&reason))).await?;
                return Ok(false);
            }
        }
    }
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
    let mut server = server;

    let ssh = remote.connect(&server).await.map_err(|error| {
        tracing::warn!(backup_id = id, %error, "could not connect for a backup");
        format!("Could not connect to {}. Check the server and try again.", server.name)
    })?;
    if !ssh.agent() {
        return Err(backup_plans::needs_agent(&[server.name]));
    }
    let version = Box::pin(backup_agent(&ssh, &mut server, backup.program(), unexpected)).await?;
    let parts = Box::pin(Parts::for_site(&site, version)).await;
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
        part_mib: Some(i32::try_from(parts.mib).unwrap_or(i32::MAX)),
        upload_open: true,
        upload_id: None::<String>,
    })
    .await
    .map_err(unexpected)?;
    let upload = bucket.begin(&key).await.map_err(|error| error.to_string())?;
    // Someone can have stopped it since, and the clean-up found no upload then. With a time, the minute's
    // check finds this one, also when the panel stops now.
    update!(Backup::known().filter(Backup::id.eq(id)) {
        upload_open: true,
        clean_up_at: Some(laravel::now().timestamp()),
        upload_id: Some(upload.clone()),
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

    Box::pin(start_job(&ssh, resolver, id, &server.name, &request, unexpected)).await
}

async fn backup_agent(
    ssh: &Connection,
    server: &mut Server,
    program: DatabaseKind,
    unexpected: impl Fn(laravel::Error) -> String,
) -> Result<(u64, u64, u64), String> {
    let enough = match program {
        DatabaseKind::Postgresql => BACKUP_AGENT,
        kind => agent_for(kind),
    };
    let version = Box::pin(agent_updates::keep_current_now(ssh, server, enough))
        .await
        .map_err(unexpected)?;
    if let Some(version) = version.filter(|version| *version >= enough) {
        return Ok(version);
    }
    if let Some(newer) = server.newer_agent() {
        return Err(newer);
    }
    let (major, minor, patch) = enough;
    Err(format!(
        "Backups need sokmo-agent {major}.{minor}.{patch} on {}, and it could not be updated. Its server page says why.",
        server.name
    ))
}

async fn start_job(
    ssh: &Connection,
    resolver: &Resolver,
    id: u64,
    server_name: &str,
    request: &JobRequest,
    unexpected: impl Fn(laravel::Error) -> String + Copy,
) -> Result<(), String> {
    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let job_id: Uuid = request.id.parse().map_err(|_| "Could not name the job.".to_owned())?;
    // Either this is first and a stop finds the ID, or the stop is first and nothing is sent.
    let wanted = Backup::status.eq(BackupStatus::Queued) & Backup::stopping.is_null();
    let running = update!(Backup::known().filter(Backup::id.eq(id) & wanted) {
        status: BackupStatus::Running,
        job_id: Some(job_id),
        started_at: Some(laravel::now().timestamp()),
    })
    .await
    .map_err(unexpected)?;
    if !won(
        running,
        Backup::known().filter(Backup::id.eq(id) & Backup::job_id.eq(job_id)),
    )
    .await
    .map_err(unexpected)?
    {
        // Who wanted to stop it can be gone by now. Any other loss is the business of another worker.
        let left = Backup::status.eq(BackupStatus::Queued) & Backup::stopping.is_not_null();
        let left = Backup::known().filter(Backup::id.eq(id) & left).exists().await;
        if left.map_err(unexpected)? {
            let reason = Some("It was stopped before it began.");
            Box::pin(finish(resolver, id, BackupStatus::Stopped, reason))
                .await
                .map_err(unexpected)?;
        }
        clean_up(resolver, id).await.map_err(unexpected)?;
        return Ok(());
    }
    Box::pin(send_job(ssh, resolver, id, server_name, request)).await
}

async fn send_job(
    ssh: &Connection,
    resolver: &Resolver,
    id: u64,
    server_name: &str,
    request: &JobRequest,
) -> Result<(), String> {
    match jobs::start_and_check(ssh, request).await {
        Start::Known => {}
        Start::Arriving | Start::Silent => return Ok(()),
        Start::Busy => {
            return Err(format!(
                "{server_name} is still busy with another job. Try again later."
            ));
        }
        Start::Unknown | Start::Refused(_) => {
            return Err(format!(
                "{server_name} did not accept the backup. Check the server and try again."
            ));
        }
    }
    // The server works from here on. Trouble in the panel does not end that, and the minute's check
    // finds the job by its ID.
    if let Err(error) = Box::pin(stop_unwanted(ssh, resolver, id, &request.id)).await {
        tracing::error!(backup_id = id, %error, "could not look at a backup after its job began");
    }
    Ok(())
}

/// A deploy or a person can have wanted to stop the backup before the job arrived there.
async fn stop_unwanted(ssh: &Connection, resolver: &Resolver, id: u64, job: &str) -> laravel::Result<()> {
    let current = Backup::query().find(id).await?;
    if current
        .as_ref()
        .is_some_and(|backup| backup.known_status() == BackupStatus::Unknown)
    {
        return Ok(());
    }
    if current.is_none_or(|backup| backup.status != BackupStatus::Running || backup.stopping.is_some()) {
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
/// have other things to do at night. Somebody can be watching a first one.
pub async fn looks(id: u64, most: u32) -> laravel::Result<u32> {
    let backup = Backup::known().find(id).await?;
    let quiet = match backup {
        Some(backup) if backup.trigger == BackupTrigger::Schedule => !backup.first || !few_at_work().await?,
        _ => false,
    };
    Ok(if quiet { most.min(2) } else { most })
}

/// Each look is a connection to the server, and the checks of all sites share the same workers.
const WATCHED: u64 = 4;

/// Whether so few servers make or open a first copy that each can be watched closely.
pub(super) async fn few_at_work() -> laravel::Result<bool> {
    let copying = Backup::known()
        .filter(Backup::status.eq(BackupStatus::Running) & Backup::first.eq(true))
        .count()
        .await?;
    Ok(copying + restore_tests::first_at_work().await? <= WATCHED)
}

/// Asks the server how a running backup is going, and ends it here when it ended there. Returns
/// whether it is still running.
pub async fn follow(remote: &dyn Remote, resolver: &Resolver, id: u64) -> laravel::Result<bool> {
    let backup = Backup::for_work()
        .with((Backup::server, Backup::storage_connection))
        .find(id)
        .await?
        .filter(|backup| backup.status == BackupStatus::Running);
    let Some(mut backup) = backup else {
        return Ok(false);
    };
    if backup.server.as_ref().is_some_and(|server| !server.known()) && backup.job_ended_at.is_none() {
        return Ok(false);
    }
    let progress = if backup.job_ended_at.is_some() {
        Progress::Done
    } else {
        Box::pin(check(remote, &mut backup)).await?
    };
    match progress {
        Progress::Running => Ok(true),
        Progress::Trouble(ref note) | Progress::Newer(ref note) => {
            let started = backup.started_at.unwrap_or(backup.created_at);
            let long = started <= laravel::now().minus(GIVE_UP_HOURS.hours()).timestamp();
            if long && matches!(progress, Progress::Trouble(_)) {
                Box::pin(finish(resolver, id, BackupStatus::Failed, Some(note))).await?;
                return Ok(false);
            }
            if backup.error.as_deref() != Some(note.as_str()) {
                update!(running(id) {
                    error: Some(note.clone())
                })
                .await?;
            }
            Ok(true)
        }
        Progress::Done => {
            let now = laravel::now();
            if backup.store_after.is_some_and(|at| at > now.timestamp()) {
                return Ok(true);
            }
            let Some(turn) = turn_at_storage(backup.team_id).await? else {
                return Ok(true);
            };
            // Saved first, so that a try that is cut off also waits before the next one. While this one goes on,
            // its job is the only one for this backup.
            let started = backup.started_at.unwrap_or(backup.created_at);
            let done = backup.job_ended_at.unwrap_or(now.timestamp());
            let work = async {
                update!(running(id) {
                    store_after: Some(next_try(now.timestamp(), done, started, backup.refused_since))
                })
                .await?;
                Ok((Instant::now(), Box::pin(store(resolver, &backup)).await))
            };
            let Some((began, result)) = turn.run(work).await? else {
                return Ok(true);
            };
            let stored = match result {
                Ok(stored) => stored,
                Err(error) => {
                    // The parts wait in storage, so the next check can still complete them.
                    let now = laravel::now();
                    let refused_since = error
                        .refused
                        .then(|| backup.refused_since.unwrap_or_else(|| now.timestamp()));
                    let refused =
                        refused_since.is_some_and(|at| at <= now.minus(REFUSED_MINUTES.minutes()).timestamp());
                    if !refused && started > now.minus(GIVE_UP_HOURS.hours()).timestamp() {
                        let slow = error.slow || began.elapsed() > QUICK_ANSWER;
                        let next = next_try(now.timestamp(), done, started, refused_since);
                        update!(running(id) {
                            error: Some(error.to_string()),
                            refused_since,
                            store_after: slow.then_some(next),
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

/// When storage is asked again, later each time after the server was `done`. Never after the moment at which one
/// more no ends the backup.
fn next_try(now: Timestamp, done: Timestamp, started: Timestamp, refused_since: Option<Timestamp>) -> Timestamp {
    let age = now.duration_since(done).as_secs();
    let given_up = started.plus(GIVE_UP_HOURS.hours());
    let refused = refused_since.map_or(given_up, |at| at.plus(REFUSED_MINUTES.minutes()));
    now.plus(age.clamp(60, 60 * 60).seconds()).min(given_up).min(refused)
}

fn running(id: u64) -> laravel::db::Builder<Backup> {
    Backup::known().filter(Backup::id.eq(id) & Backup::status.eq(BackupStatus::Running))
}

/// Whether the server is done with a backup, so that only storage has to answer. The next minute asks.
pub async fn only_waits_for_storage(id: u64) -> laravel::Result<bool> {
    running(id).filter(Backup::job_ended_at.is_not_null()).exists().await
}

enum Progress {
    Running,
    /// The dump is complete and storage accepted every part.
    Done,
    Ended(BackupStatus, String),
    /// Nothing is known right now. The job goes on without the panel.
    Trouble(String),
    /// The server answers, and only an updated panel knows what it says. So this is never given up.
    Newer(String),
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
                .is_some_and(|at| at > laravel::now().minus(jobs::ARRIVAL_MINUTES.minutes()).timestamp());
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
            return Ok(if jobs::newer(&error) {
                Progress::Newer(jobs::newer_note(&server.name))
            } else {
                unreachable
            });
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
    let now = laravel::now().timestamp();
    // The server's clock may be wrong, and the panel may hear of the end much later.
    let said = status
        .finished_at
        .and_then(|at| Timestamp::from_second(i64::try_from(at).ok()?).ok());
    let ended = said.filter(|at| *at <= now && backup.started_at.is_some_and(|started| *at >= started));
    update!(running(backup.id) {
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
        Some(size) if size == bytes => match Box::pin(backup_seals::claim_stored(&bucket, key, backup)).await? {
            File::Own => Ok(()),
            File::Unreadable => Err(
                "The file in storage does not open with the backup key, so Sokmo threw it away. Try again.".to_owned(),
            ),
            File::Replaced | File::OfAnother => Err(
                "The server sent a file with the key of another backup, so Sokmo threw it away. Check who can sign \
                     in to this server."
                    .to_owned(),
            ),
        },
        Some(_) => Err("The file in storage does not have the size of the backup, so Sokmo threw it away.".to_owned()),
        None => Err("The backup is not in storage. A clean-up rule of the bucket can remove uploads.".to_owned()),
    })
}

/// Ends a backup once. Later news about it changes nothing.
async fn finish(resolver: &Resolver, id: u64, status: BackupStatus, reason: Option<&str>) -> laravel::Result<()> {
    if Box::pin(end(id, status, reason)).await? {
        clean_up(resolver, id).await?;
    }
    Ok(())
}

/// Saves how a backup ended, and puts the next one in line when it has to run again. The site is
/// locked first, as everywhere, so nothing else can put a backup of it in line meanwhile. See [`lock_sites`].
async fn end(id: u64, status: BackupStatus, reason: Option<&str>) -> laravel::Result<bool> {
    db::transaction(async |_| {
        let Some(site_id) = Backup::known().find(id).await?.map(|backup| backup.site_id) else {
            return Ok(false);
        };
        let site = match site_id {
            Some(site_id) => lock_sites(&[site_id]).await?.pop(),
            None => None,
        };
        let backup = Backup::known()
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

        let given_up = Box::pin(backup_plans::after(&backup, site.as_ref())).await?;
        let site = site.filter(|site| !site.removing());
        if let Some(site) = &site {
            if succeeded && backup.first {
                Box::pin(restore_tests::after_first(site, &backup)).await?;
            }
            if !given_up
                && let Some(reason) = Box::pin(run_again(site, &backup)).await?
                && status == BackupStatus::Stopped
            {
                let reason = format!("A deploy stopped it, and it does not run again. {reason}");
                update!(backup { error: Some(reason) }).await?;
            }
            Box::pin(backup_plans::try_again_at_home(site, &backup)).await?;
            Box::pin(backup_plans::make_room_for_first(site, &backup)).await?;
        }
        // Every night's good news would hide what people did.
        if backup.trigger != BackupTrigger::Schedule || (status == BackupStatus::Failed && given_up) {
            record_end(&backup).await?;
        }
        Ok(true)
    })
    .await
}

/// Puts a stopped or failed backup in line again: after a deploy always, after a failure once and
/// only for the schedule. A person who asked for a backup sees the failure and decides. Returns the reason
/// when its storage is not for backups any more.
async fn run_again(site: &Site, ended: &Backup) -> laravel::Result<Option<String>> {
    let after_deploy = ended.status == BackupStatus::Stopped && ended.stopping == Some(StopCause::Deploy);
    let second_try =
        ended.status == BackupStatus::Failed && ended.trigger == BackupTrigger::Schedule && ended.attempt == 1;
    if !after_deploy && !second_try {
        return Ok(None);
    }
    if ended.trigger == BackupTrigger::Schedule
        && backup_plans::called_off(site.id, ended.created_at, ended.first).await?
    {
        return Ok(None);
    }
    // The app can have a database elsewhere by now, which Sokmo does not back up.
    if !site.databases().exists().await? {
        return Ok(Some("This site has no database to back up.".into()));
    }
    // The schedule can go elsewhere by now. This one does not count there any more, so what a new backup
    // needs holds for the next one too.
    if let Some(id) = ended.storage_connection_id {
        let connection = StorageConnection::query()
            .filter(StorageConnection::id.eq(id))
            .lock_for_update()
            .first()
            .await?;
        if let Some(connection) = connection
            && let Some(reason) = storage::not_for_backups(&connection).await?
        {
            return Ok(Some(reason));
        }
    }
    create!(Backup {
        team_id: ended.team_id,
        site_id: ended.site_id,
        server_id: Some(database_server(site)),
        storage_connection_id: ended.storage_connection_id,
        kind: ended.kind,
        site_name: &ended.site_name,
        domain: &ended.domain,
        database_name: &ended.database_name,
        database_kind: &ended.database_kind,
        actor: &ended.actor,
        status: BackupStatus::Queued,
        public_key: &ended.public_key,
        // A name that only a newer panel knows is not saved again.
        trigger: match ended.trigger {
            BackupTrigger::Unknown => BackupTrigger::Manual,
            known => known,
        },
        first: ended.first,
        attempt: ended.attempt + i16::from(second_try),
        first_try: if second_try {
            Some(Json(first_try(ended)))
        } else {
            ended.first_try.clone()
        },
        deploy_stops: ended.deploy_stops + i16::from(after_deploy),
        start_after: second_try.then(second_try_at),
        worked_before: i32::try_from(ended.worked()).unwrap_or(i32::MAX),
    })
    .await?;
    Ok(None)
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
/// often, because the keys or the bucket can be gone for good. Before that time it does nothing.
pub async fn clean_up(resolver: &Resolver, id: u64) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let backup = Backup::for_work().with(Backup::storage_connection).find(id).await?;
    let left = backup.filter(|backup| backup.upload_open && !backup.status.active());
    let Some(mut backup) = left.filter(|backup| backup.clean_up_at.is_none_or(|at| at <= now)) else {
        return Ok(());
    };
    if let Swept::Trouble(reason) = Box::pin(sweep_in_turn(resolver, &mut backup)).await? {
        tracing::warn!(backup_id = id, reason, "could not remove an unfinished upload");
    }
    Ok(())
}

enum Swept {
    Clean,
    /// Enough others wait for storage.
    NoTurn,
    Trouble(String),
}

/// Throws away what a backup has in storage. `clean_up_at` says when to try again after anything else than
/// [`Swept::Clean`].
async fn sweep_in_turn(resolver: &Resolver, backup: &mut Backup) -> laravel::Result<Swept> {
    let now = laravel::now();
    let Some(turn) = turn_at_storage(backup.team_id).await? else {
        // The next minute asks again.
        update!(backup {
            clean_up_at: Some(now.timestamp())
        })
        .await?;
        return Ok(Swept::NoTurn);
    };
    let work = async {
        // Saved first, so that a try that is cut off also waits before the next one.
        let since = backup.finished_at.or(backup.claimed_at).unwrap_or(backup.created_at);
        let age = now.timestamp().duration_since(since).as_secs();
        update!(backup {
            clean_up_at: Some(now.plus(age.clamp(60, 24 * 60 * 60).seconds()).timestamp())
        })
        .await?;
        let result = match (backup.storage_connection.as_ref(), &backup.object_key) {
            (Some(connection), Some(key)) => {
                let swept = sweep(connection, resolver, key, backup.upload_id.as_deref());
                Box::pin(timeout(SWEEP_TIME, swept)).await
            }
            _ => Ok(Ok(())),
        };
        Ok(result)
    };
    let Some(result) = turn.run(work).await? else {
        return Ok(Swept::NoTurn);
    };
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return Ok(Swept::Trouble(error.to_string())),
        Err(_) => {
            let reason = "The storage service took too long to remove an unfinished upload. Try again later.";
            return Ok(Swept::Trouble(reason.to_owned()));
        }
    }
    update!(backup {
        upload_open: false,
        upload_id: None::<String>,
        clean_up_at: None::<Timestamp>,
    })
    .await?;
    Ok(Swept::Clean)
}

/// One request takes a second or less, and there are a few.
const SWEEP_TIME: Duration = Duration::from_secs(60);

/// Removes an upload that nobody finishes, and the file that came of it without the panel hearing so.
pub(super) async fn sweep(
    connection: &StorageConnection,
    resolver: &Resolver,
    key: &str,
    upload: Option<&str>,
) -> Result<(), StorageError> {
    let bucket = storage::open(connection, resolver).await?;
    let (uploads, more) = match upload {
        Some(upload) => (vec![upload.to_owned()], false),
        // The panel stopped between opening the upload and saving its ID.
        None => bucket.uploads_of(key).await?,
    };
    for upload in &uploads {
        bucket.abort(key, upload).await?;
    }
    if more {
        return Err(StorageError::unfinished());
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
/// the answer is `false`. An error means that it may still run there.
pub async fn stop(
    remote: &dyn Remote,
    resolver: &Resolver,
    backup: &Backup,
    cause: StopCause,
    reason: &str,
) -> laravel::Result<bool> {
    let active = Backup::known().filter(Backup::id.eq(backup.id) & Backup::status.is_in(BackupStatus::ACTIVE));
    // A person's stop is final, so a deploy does not take it back.
    let active = match cause {
        StopCause::Deploy => active.filter(Backup::stopping.is_null()),
        StopCause::Person => active,
    };
    update!(active { stopping: Some(cause) }).await?;
    // Its job can have been sent since it was read. From here on none is.
    let now = Backup::known().find(backup.id).await?;
    let Some(backup) = now.filter(|backup| backup.status.active()) else {
        return Ok(true);
    };
    if backup.job_ended_at.is_some() {
        return Ok(false);
    }
    if let (Some(server_id), Some(job)) = (backup.server_id, backup.job_id) {
        let server = Server::find_or_fail(server_id).await?;
        let ssh = remote.connect(&server).await?;
        let sent = backup.started_at.unwrap_or(backup.created_at);
        if let JobAnswer::Job(status) = jobs::stop_sent(&ssh, &job.to_string(), sent).await?
            && status.state == JobState::Succeeded
        {
            return Ok(false);
        }
    }
    Box::pin(finish(resolver, backup.id, BackupStatus::Stopped, Some(reason))).await?;
    Ok(true)
}

/// Before a deploy tries once more to stop a backup.
const GIVE_WAY_PAUSE: Duration = Duration::from_secs(3);

/// Makes room for a deploy: `pg_dump` holds locks that a migration would wait for, and every later
/// query would wait behind the migration. A backup that has not started yet just waits.
///
/// Tries twice. Returns the server on which the backup still runs then.
pub async fn give_way(remote: &dyn Remote, resolver: &Resolver, site: &Site) -> laravel::Result<Option<String>> {
    // Nobody here can stop one that only a newer panel knows.
    if let Some(server) = server_of(site, Backup::query().filter(unknown_at_work())).await? {
        return Ok(Some(server));
    }
    // One that only waits for storage holds no lock any more.
    let at_work = || {
        let started = Backup::status.eq(BackupStatus::Running) | Backup::claimed_at.is_not_null();
        started & Backup::job_ended_at.is_null()
    };
    for last in [false, true] {
        let stopped = stop_active(remote, resolver, site, at_work(), StopCause::Deploy, STOPPED_BY_DEPLOY);
        let Err(error) = Box::pin(stopped).await else {
            return Ok(None);
        };
        tracing::warn!(site_id = site.id, %error, "could not stop the backup before the deploy");
        if !last {
            tokio::time::sleep(GIVE_WAY_PAUSE).await;
        }
    }
    let known = Backup::known().filter(Backup::status.is_in(BackupStatus::ACTIVE));
    server_of(site, known.filter(at_work())).await
}

/// The server of the first of these backups that the site has.
async fn server_of(site: &Site, which: db::Builder<Backup>) -> laravel::Result<Option<String>> {
    let left = which
        .with(Backup::server)
        .filter(Backup::site_id.eq(site.id))
        .first()
        .await?;
    Ok(left.map(|backup| {
        let server = Option::<Server>::clone(&backup.server);
        server.map_or_else(|| "its server".to_owned(), |server| server.name)
    }))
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
    let active = Backup::known()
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
    let unfinished = Backup::for_work()
        .filter(
            Backup::server_id.is_null()
                | Backup::server_id.is_in(Server::known_ids())
                | (Backup::status.eq(BackupStatus::Queued) & Backup::site_id.is_in(Server::database_site_ids()))
                | Backup::job_ended_at.is_not_null()
                | Backup::finished_at.is_not_null(),
        )
        .filter(
            Backup::status.ne(BackupStatus::Queued)
                | Backup::site_id.is_null()
                | Backup::site_id.is_not_in(crate::models::SiteMove::sites()),
        )
        .filter(
            Backup::status.is_in(BackupStatus::ACTIVE)
                | (Backup::upload_open.eq(true) & Backup::clean_up_at.le(now.timestamp())),
        )
        .order_by(Backup::id)
        .get()
        .await?;
    let ready = ready_sites(&unfinished).await?;
    for backup in unfinished {
        let backup_id = backup.id;
        let can_start = backup.site_id.is_some_and(|site| ready.contains(&site));
        // One backup's trouble must not keep the others waiting.
        if let Err(error) = Box::pin(move_one(resolver, &backup, can_start, &now)).await {
            tracing::error!(backup_id, %error, "could not go on with a backup");
        }
    }
    Ok(())
}

/// A running backup keeps its server. A queued one uses the site's current database server.
async fn ready_sites(unfinished: &[Backup]) -> laravel::Result<HashSet<u64>> {
    let queued = unfinished.iter().filter(|b| b.status == BackupStatus::Queued);
    let queued = array(queued.filter_map(|b| b.site_id));
    let running = unfinished
        .iter()
        .filter(|b| b.status == BackupStatus::Running && b.job_ended_at.is_none());
    let busy = array(running.filter_map(|b| b.server_id));
    let sites = Site::query()
        .filter(db::raw!("id = ANY({queued}::bigint[])"))
        .filter(Site::setup_status.is_in(SetupStatus::KNOWN))
        .filter(db::raw!(
            "COALESCE(database_server_id, server_id) <> ALL({busy}::bigint[])"
        ))
        .pluck(Site::id)
        .await?;
    Ok(sites.into_iter().collect())
}

async fn move_one(resolver: &Resolver, backup: &Backup, can_start: bool, now: &ZonedDateTime) -> laravel::Result<()> {
    let backup_id = backup.id;
    if backup.status != BackupStatus::Queued {
        if backup.status != BackupStatus::Running || backup.store_after.is_none_or(|at| at <= now.timestamp()) {
            FollowBackup { backup_id }.dispatch().await?;
        }
    } else if backup.site_id.is_none() {
        let reason = "The site or its server was removed before the backup started.";
        Box::pin(finish(resolver, backup_id, BackupStatus::Stopped, Some(reason))).await?;
    } else if backup.trigger != BackupTrigger::Schedule
        && backup.created_at <= now.minus(GIVE_UP_HOURS.hours()).timestamp()
    {
        let reason = "It could not start for a day. Check the server, its deploys and its other backups.";
        Box::pin(finish(resolver, backup_id, BackupStatus::Failed, Some(reason))).await?;
    } else if can_start && backup.start_after.is_none_or(|at| at <= now.timestamp()) {
        StartBackup { backup_id }.dispatch().await?;
    }
    Ok(())
}

/// What became of a backup that a person deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Done,
    /// Storage did not say whether the file is gone. The hourly clean-up asks again.
    Waits,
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
) -> laravel::Result<Result<Removal, StorageError>> {
    let until = laravel::now().plus(DELETE_MINUTES.minutes()).timestamp();
    let backup = db::transaction(async |_| {
        let mut backup = Backup::query()
            .filter(Backup::id.eq(backup.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if backup.known_status() == BackupStatus::Unknown {
            invalid!(backup => "Sokmo cannot read this backup. Update Sokmo before removing it.");
        }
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
                deletion_asked_at: Some(laravel::now().timestamp()),
            })
            .await?;
        }
        Ok(Some(before))
    })
    .await?;
    let Some(mut backup) = backup else {
        return Ok(Ok(Removal::Done));
    };
    backup.load(Backup::storage_connection).await?;
    if let (Some(connection), Some(key)) = (backup.storage_connection.as_ref(), &backup.object_key) {
        let removed = if backup.upload_open {
            Box::pin(sweep(connection, resolver, key, backup.upload_id.as_deref())).await
        } else if matches!(backup.status, BackupStatus::Succeeded | BackupStatus::Expired) {
            match storage::open(connection, resolver).await {
                Ok(bucket) => delete_for_sure(&bucket, key).await,
                Err(error) => Err(error),
            }
        } else {
            Ok(())
        };
        if let Err(error) = removed {
            let marked = Backup::known()
                .filter(Backup::id.eq(backup.id) & Backup::status.eq(BackupStatus::Expired))
                .filter(Backup::clean_up_at.eq(until));
            if error.unsure && !backup.upload_open {
                db::transaction(async |_| {
                    let now = laravel::now().timestamp();
                    let waits = update!(marked {
                        clean_up_at: Some(now),
                        error: Some(NOT_SURE.to_owned())
                    })
                    .await?;
                    if waits > 0 {
                        note_delete(user, &backup, "started", false).await?;
                    }
                    Ok(())
                })
                .await?;
                return Ok(Ok(Removal::Waits));
            }
            update!(marked {
                status: backup.status,
                clean_up_at: backup.clean_up_at,
                deletion_asked_at: backup.deletion_asked_at,
            })
            .await?;
            return Ok(Err(error));
        }
    }
    db::transaction(async |_| forget(user, &backup, false).await).await?;
    Ok(Ok(Removal::Done))
}

const NOT_SURE: &str =
    "Storage did not say that the file is gone, so Sokmo does not know it yet. It tries again within the hour.";

/// Deletes a file, and asks for it when storage did not say. One that is still there proves nothing:
/// storage can be deleting it.
async fn delete_for_sure(bucket: &Bucket<'_>, key: &str) -> Result<(), StorageError> {
    let Err(error) = bucket.delete(key).await else {
        return Ok(());
    };
    if error.unsure && matches!(bucket.size(key).await, Ok(None)) {
        return Ok(());
    }
    Err(error)
}

async fn forget(user: &User, backup: &Backup, keep_file: bool) -> laravel::Result<()> {
    Backup::known().filter(Backup::id.eq(backup.id)).delete().await?;
    note_delete(user, backup, "succeeded", keep_file).await
}

async fn note_delete(user: &User, backup: &Backup, result: &str, keep_file: bool) -> laravel::Result<()> {
    AuditLog::for_team(
        user,
        backup.team_id,
        "backup.delete",
        &backup.domain,
        result,
        Some(json!({ "file_kept": keep_file, "backup_at": backup.created_at })),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[laravel::test(app = crate::testing::create)]
    async fn a_backup_queue_can_exceed_the_parameter_limit(_app: Application) -> laravel::Result<()> {
        let site = Site::factory().create().await?;
        let backup = create!(Backup {
            team_id: site.team_id,
            site_id: site.id,
            server_id: site.server_id,
            kind: BackupKind::Database,
            site_name: &site.name,
            domain: &site.domain,
            database_name: site.database_name(),
            actor: "Owner",
            status: BackupStatus::Queued,
            public_key: "example",
        })
        .await?;
        let queue = vec![backup; 65_536];
        assert_eq!(ready_sites(&queue).await?, HashSet::from([site.id]));
        Ok(())
    }

    #[test]
    fn a_domain_cannot_leave_its_folder() {
        assert_eq!(folder("shop.example.com"), "shop.example.com");
        assert_eq!(folder("*.example.com/../a?b"), "-.example.com-..-a-b");
    }

    #[test]
    fn the_next_try_comes_later_and_never_after_the_end() {
        let start = Timestamp::from_second(1_800_000_000).unwrap();
        let at = |minutes: i64| start.plus(minutes.minutes());
        let next = |now, refused: Option<i64>| next_try(at(now), at(10), start, refused.map(at));
        assert_eq!(next(10, None), at(11));
        assert_eq!(next(40, None), at(70));
        assert_eq!(next(10 * 60, None), at(11 * 60));
        // The first no after hours still ends the backup within 5 minutes.
        assert_eq!(next(10 * 60, Some(10 * 60)), at(10 * 60 + 5));
        assert_eq!(next(10 * 60 + 4, Some(10 * 60)), at(10 * 60 + 5));
        assert_eq!(next(24 * 60 - 10, None), at(24 * 60));
    }
}
