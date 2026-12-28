//! Restoring a backup: into a new database first, and then a person switches.
//!
//! Until then the site's own database is only read. After a switch it stays under a dated name, and
//! one press goes back. The server does each step as a job that needs no panel, so what the panel
//! keeps here is where the restore stands and what the server said last. A test of a backup is the
//! same work without a copy to keep: [`restore_tests`] starts it and decides what its end means.
//! See `docs/decisions/0025-backups.md`.

use std::time::Duration;

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Span, Timestamp};
use laravel::validation::invalid;
use serde_json::{Value, json};
use sokmo_engine::copies::COPIES_AGENT;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::deploy::keys;
use sokmo_engine::job::{JobAnswer, JobProblem, JobRequest, JobState, JobStatus, JobStep, SWITCH_NOT_KNOWN};
use sokmo_engine::mysql::agent_for;
use sokmo_engine::restore::{Copy, Download, RESTORE_AGENT, copy_name, is_copy_name};

use super::databases::not_yet;
use super::{
    agent_updates, backup_plans,
    backup_seals::{self, File},
    backups, claims, database_copies, database_people, database_programs, deployments, php_versions, restore_leftovers,
    restore_tests, site_changes, site_data, storage,
};
use crate::jobs::MoveRestore;
use crate::models::{
    ActorType, AuditLog, Backup, BackupKey, BackupRestore, BackupStatus, Deployment, DeploymentStep, LineTone,
    RestoreLine, RestorePurpose, RestoreStatus, RestoreStep, Server, ServerStatus, SetupStatus, Site, StepStatus,
    StopCause, StorageConnection, User,
};
use crate::services::backup_files::{self, Unopened};
use crate::services::commands;
use crate::services::jobs;
use crate::services::public_http::Resolver;
use crate::services::remote::{Connection, Remote};
use crate::support::counted;
use crate::support::writes::won;

/// The server reads the backup with this link, also after breaks.
const LINK_VALID: Duration = Duration::from_secs(24 * 60 * 60);
/// A restore that could not start or be followed for so long is over.
const GIVE_UP_HOURS: i64 = 24;
/// A switch that no server has after so long is called off. The site's database is away for some
/// seconds, so it happens while the person who pressed the button is still there, or not at all.
const SWITCH_WITHIN_MINUTES: i64 = 5;
/// The server ends a restore after 12 hours. Whatever it says about an older job, that no longer holds it.
pub(super) const WORKS_AT_MOST_HOURS: i64 = 13;
/// The server ends a switch after 10 minutes, and PostgreSQL can need longer for its last word.
const SWITCHES_WITHIN_HOURS: i64 = 1;
/// The server keeps how a job ended for 7 days. Its clock can be another one, so this is a day less.
const RECORDED_DAYS: i64 = 6;
/// How long a deploy that has begun waits for a switch.
const WAIT_MINUTES: i64 = 2;

/// Puts a restore in line. It changes nothing about the site.
pub async fn request(user: &User, backup: &Backup) -> laravel::Result<(Site, BackupRestore)> {
    let (site, restore) = db::transaction(async |_| {
        let site = match backup.site_id {
            Some(site_id) => backups::lock_sites(&[site_id]).await?.pop(),
            None => None,
        };
        let Some(site) = site.filter(|site| !site.removing()) else {
            invalid!(restore => "The site of this backup was removed. Restore it by hand.");
        };
        // Locked, so its file is not deleted while a restore gets in line.
        let backup = Backup::query()
            .filter(Backup::id.eq(backup.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if backup.status == BackupStatus::Expired {
            invalid!(restore => "This backup is being deleted. Restore another one.");
        }
        let (BackupStatus::Succeeded, Some(at), Some(bytes)) = (backup.status, backup.started_at, backup.bytes) else {
            invalid!(restore => "Only a complete backup can be restored.");
        };
        if site.setup_status != SetupStatus::Ok || !site.databases().exists().await? {
            invalid!(restore => "Finish the site setup first.");
        }
        if let Some(reason) = not_yet(&site, "restores") {
            invalid!(restore => reason);
        }
        if backup.storage_connection_id.is_none() {
            invalid!(restore => "The storage connection of this backup is gone. Restore it by hand.");
        }
        let server = Box::pin(Server::find_or_fail(backups::database_server(&site))).await?;
        if !server.on_agent() {
            invalid!(restore => backup_plans::needs_agent(&[server.name]));
        }
        if current(&site).await?.is_some() {
            invalid!(restore => "This site already has a restored database. Finish that one first.");
        }
        let now = laravel::now().timestamp();
        let database = site.database_name();
        let restore = create!(BackupRestore {
            team_id: site.team_id,
            backup_id: Some(backup.id),
            site_id: Some(site.id),
            server_id: Some(server.id),
            site_name: &site.name,
            domain: &site.domain,
            restored_name: copy_name(&database, Copy::Restored, &stamp(now)),
            database_name: database,
            actor: &user.name,
            status: RestoreStatus::Queued,
            backup_at: at,
            backup_bytes: bytes,
        })
        .await?;
        audit(user, &restore, "restore.start").await?;
        Ok((site, restore))
    })
    .await?;
    dispatch(restore.id).await;
    Ok((site, restore))
}

/// The restore that has a copy of the site's database, or is on its way to one.
pub async fn current(site: &Site) -> laravel::Result<Option<BackupRestore>> {
    BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.eq(RestorePurpose::Keep))
        .first()
        .await
}

/// The restore whose copy stands beside the site's database now, or may stand there.
pub async fn with_copy(site: &Site) -> laravel::Result<Option<BackupRestore>> {
    let has_copy = |restore: &BackupRestore| restore.ready_at.is_some() || restore.unsure();
    Ok(current(site).await?.filter(has_copy))
}

/// The restores that a person asked for, newest first.
pub async fn asked_for(site: &Site) -> laravel::Result<Vec<BackupRestore>> {
    BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::purpose.eq(RestorePurpose::Keep))
        .order_by(BackupRestore::id.desc())
        .get()
        .await
}

/// How large the site's own database was at the newest of these that measured it, with its ID.
pub fn live(restores: &[BackupRestore]) -> Option<(u64, i64)> {
    let of = |restore: &BackupRestore| restore.live_bytes.map(|bytes| (restore.id, bytes));
    restores.iter().filter_map(of).max()
}

/// What the site's page shows: the current restore, or for a day why the last one ended early.
pub fn shown(asked_for: &[BackupRestore]) -> Option<BackupRestore> {
    let day = laravel::now().minus(1.day()).timestamp();
    let last = asked_for.first().filter(|restore| match restore.status {
        RestoreStatus::Removed => false,
        RestoreStatus::Failed | RestoreStatus::Stopped => restore.finished_at.is_some_and(|at| at > day),
        _ => true,
    });
    last.cloned()
}

/// About how much free disk the server asks for before it restores: its own rule, with the usual
/// room for PostgreSQL's log. A dump of MySQL or MariaDB is text, which gets smaller, and leaves no such log.
pub fn room_needed(program: DatabaseKind, backup_bytes: i64, live_bytes: Option<i64>) -> i64 {
    const GIB: i64 = 1024 * 1024 * 1024;
    if program != DatabaseKind::Postgresql {
        let data = backup_bytes.saturating_mul(8).max(live_bytes.unwrap_or_default());
        return data.saturating_add(GIB / 2);
    }
    let data = backup_bytes.saturating_mul(4).max(live_bytes.unwrap_or_default());
    data.saturating_add(data.min(GIB)).saturating_add(GIB / 2)
}

/// When the site was deployed after the backup: its code may expect newer tables. A deploy that failed
/// counts when its release is live.
pub async fn deploys_since(restore: &BackupRestore) -> laravel::Result<Vec<Timestamp>> {
    let site_id = restore.site_id.unwrap_or_default();
    let live = live_release(site_id).await?.unwrap_or_default();
    let deploys = Deployment::query()
        .filter(Deployment::site_id.eq(site_id) & Deployment::finished_at.gt(restore.backup_at))
        .filter(Deployment::worked() | Deployment::release_id.eq(live))
        .order_by(Deployment::finished_at)
        .get()
        .await?;
    let mut times = Vec::new();
    for mut deploy in deploys {
        if !deploy.has_worked() {
            deploy.load(Deployment::steps).await?;
            if !migrated(&deploy) {
                continue;
            }
        }
        times.extend(deploy.finished_at);
    }
    Ok(times)
}

async fn live_release(site_id: u64) -> laravel::Result<Option<u64>> {
    let site = Site::query().find(site_id).await?;
    Ok(site.and_then(|site| site.current_release_id))
}

/// Whether its migrations ran, however it ended: a server that has a problem keeps the new release.
fn migrated(deploy: &Deployment) -> bool {
    let ran = |step: &DeploymentStep| step.key == keys::MIGRATE && step.status == StepStatus::Ok;
    deploy.steps.iter().any(ran)
}

/// Whether the site went back to a database that has not had the migrations of its live release. A later
/// deploy runs them. A rollback runs none, but an older release may not need them.
pub async fn deploy_again(restore: &BackupRestore) -> laravel::Result<bool> {
    let (Some(site_id), Some(from), Some(until)) = (restore.site_id, restore.away_from, restore.away_until) else {
        return Ok(false);
    };
    let live = live_release(site_id).await?;
    let mut missed = false;
    for deploy in migrated_since(site_id, from).await? {
        if deploy.finished_at.is_none_or(|at| at <= until) {
            missed |= Some(deploy.release_id) == live;
        } else if caught_up(&deploy, live) {
            return Ok(false);
        }
    }
    Ok(missed)
}

/// Whether this deploy gave the database what the live release needs. One that failed and left another
/// release live may have run older migrations only.
fn caught_up(deploy: &Deployment, live: Option<u64>) -> bool {
    deploy.has_worked() || Some(deploy.release_id) == live
}

/// [`deploy_again`] for the site, also when the copy is gone or a newer restore stands there.
pub async fn site_misses_deploy(asked_for: &[BackupRestore]) -> laravel::Result<bool> {
    for restore in asked_for {
        // The site uses this one, or stayed with it. What its database of before misses is over.
        if restore.switched_at.is_some() {
            return Ok(false);
        }
        if deploy_again(restore).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Since when the site's own database misses migrations, now that it is back. A site that went back before
/// and had no deploy until the next switch still misses those of that time.
async fn away_from(restore: &BackupRestore) -> laravel::Result<Option<Timestamp>> {
    let (Some(site_id), Some(from), Some(until)) = (restore.site_id, restore.away_from, restore.away_until) else {
        return Ok(restore.switched_at);
    };
    let live = live_release(site_id).await?;
    let caught_up = migrated_since(site_id, until)
        .await?
        .iter()
        .any(|deploy| deploy.finished_at < restore.switched_at && caught_up(deploy, live));
    Ok(if caught_up { restore.switched_at } else { Some(from) })
}

/// The deploys that ran their migrations after this moment. A rollback runs none.
async fn migrated_since(site_id: u64, from: Timestamp) -> laravel::Result<Vec<Deployment>> {
    let mut deploys = Deployment::query()
        .filter(Deployment::site_id.eq(site_id) & Deployment::finished_at.gt(from))
        .with(Deployment::steps)
        .get()
        .await?;
    deploys.retain(|deploy| {
        let succeeded = deploy.has_worked();
        (succeeded && !deployments::is_rollback(&deploy.steps)) || migrated(deploy)
    });
    Ok(deploys)
}

/// Whether the site's database is on its way to another name, by a person's wish.
pub async fn switching(site: &Site) -> laravel::Result<bool> {
    BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::status.is_in(RestoreStatus::SWITCHES))
        .filter(BackupRestore::job_id.is_null() | BackupRestore::sent_at.gt(ago(SWITCHES_WITHIN_HOURS.hours())))
        .exists()
        .await
}

/// Whether a server works for a restore or a test, so nothing else may start there. A server runs one
/// job.
pub(super) async fn busy(server_id: u64, except: Option<u64>) -> laravel::Result<bool> {
    at_work(server_id, except).exists().await
}

/// The same without the tests, which make way for what a person asks for.
pub(super) async fn busy_for_a_person(server_id: u64, except: Option<u64>) -> laravel::Result<bool> {
    at_work(server_id, except)
        .filter(BackupRestore::purpose.eq(RestorePurpose::Keep))
        .exists()
        .await
}

fn at_work(server_id: u64, except: Option<u64>) -> db::Builder<BackupRestore> {
    BackupRestore::query()
        .filter(BackupRestore::server_id.eq(server_id) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::id.ne(except.unwrap_or_default()))
        .filter(BackupRestore::status.is_in(RestoreStatus::MOVING))
        .filter(
            (BackupRestore::job_id.is_not_null()
                & BackupRestore::sent_at.gt(ago(WORKS_AT_MOST_HOURS.hours()))
                & BackupRestore::unsure_since.is_null())
                | BackupRestore::claimed_at.gt(claims::lost()),
        )
}

pub(super) fn ago(time: Span) -> Timestamp {
    laravel::now().minus(time).timestamp()
}

/// The site uses the restored database from now on, and its own one stays under another name.
pub async fn switch(user: &User, restore: &BackupRestore, confirmation: &str) -> laravel::Result<()> {
    let id = restore.id;
    let ask = async |_: &mut db::Transaction<'_>| {
        let (server, site, mut restore) = Box::pin(locked(id)).await?.or_abort(404)?;
        if confirmation != site.name {
            invalid!(confirmation => "Enter the site name to confirm.");
        }
        if restore.status != RestoreStatus::Ready {
            invalid!(restore => "This restore has moved on. Look at the page again.");
        }
        if restore.unsure() {
            invalid!(restore => "Sokmo does not know whether this database is whole. Remove it and restore the backup again.");
        }
        Box::pin(refuse_when_busy(&server, &site, &restore)).await?;
        let kept = copy_name(&restore.database_name, Copy::Before, &stamp(laravel::now().timestamp()));
        let line = step(
            format!("{} asked to switch the site to the restored database.", user.name),
            None,
        );
        update!(restore {
            kept_name: Some(kept),
            log: Json(with(&restore, line)),
        })
        .await?;
        begin(&mut restore, RestoreStatus::Switching).await?;
        audit(user, &restore, "restore.switch").await
    };
    beside_no_login(restore, Box::pin(db::transaction(ask))).await?;
    dispatch(id).await;
    Ok(())
}

/// A switch gives the logins that Sokmo knows their rights in the other database. One that is being
/// made on the server would come too late for that.
async fn beside_no_login(
    restore: &BackupRestore,
    work: impl Future<Output = laravel::Result<()>>,
) -> laravel::Result<()> {
    let site_id = restore.site_id.unwrap_or_default();
    if Box::pin(database_people::alone(site_id, async |_| work.await))
        .await?
        .is_none()
    {
        invalid!(restore => database_people::BUSY);
    }
    Ok(())
}

/// The site uses its own database again. The restored one keeps what the app wrote meanwhile.
pub async fn go_back(user: &User, restore: &BackupRestore) -> laravel::Result<()> {
    let id = restore.id;
    let ask = async |_: &mut db::Transaction<'_>| {
        let (server, site, mut restore) = Box::pin(locked(id)).await?.or_abort(404)?;
        if restore.status != RestoreStatus::Live {
            invalid!(restore => "The site does not use the restored database now. Look at the page again.");
        }
        Box::pin(refuse_when_busy(&server, &site, &restore)).await?;
        let line = step(
            format!("{} asked to go back to the database from before.", user.name),
            None,
        );
        update!(restore {
            log: Json(with(&restore, line))
        })
        .await?;
        begin(&mut restore, RestoreStatus::Returning).await?;
        audit(user, &restore, "restore.back").await
    };
    beside_no_login(restore, Box::pin(db::transaction(ask))).await?;
    dispatch(id).await;
    Ok(())
}

/// Removes the copy that the site does not use. `database` is the name that the person saw: a switch
/// makes the other one the copy.
pub async fn remove_copy(user: &User, restore: &BackupRestore, database: &str) -> laravel::Result<()> {
    let id = restore.id;
    db::transaction(async |_| {
        let (_, _, mut restore) = Box::pin(locked(id)).await?.or_abort(404)?;
        if !matches!(restore.status, RestoreStatus::Ready | RestoreStatus::Live) || restore.copy() != database {
            invalid!(restore => "This restore has moved on. Look at the page again.");
        }
        begin(&mut restore, RestoreStatus::Removing).await?;
        audit(user, &restore, "restore.remove").await
    })
    .await?;
    dispatch(id).await;
    Ok(())
}

/// Stops a restore that has no database yet. The server removes what it had.
pub async fn stop(user: &User, remote: &dyn Remote, restore: &BackupRestore) -> laravel::Result<()> {
    let reason = format!("{} stopped it. Nothing was changed.", user.name);
    if Box::pin(halt(remote, restore, &reason)).await? {
        audit(user, restore, "restore.stop").await?;
    }
    Ok(())
}

/// The restore that has to end before the site goes: until then nobody knows which databases there are, and
/// the server may know of one more. A database that stays on a server that is gone waits for nothing, and so
/// does a switch that nobody can explain: both of its names are known. When the databases stay, so does what
/// any other step may have left, and its name is known too.
pub async fn before_removal(site: &Site, drop_database: bool) -> laravel::Result<Option<BackupRestore>> {
    let moving = |restore: &BackupRestore| {
        let names_known = restore.unsure_switch() || (!drop_database && restore.unsure_since.is_some());
        RestoreStatus::MOVING.contains(&restore.status) && !names_known
    };
    let Some(restore) = current(site).await?.filter(moving) else {
        return Ok(None);
    };
    if drop_database {
        return Ok(Some(restore));
    }
    let server = Server::query().find(restore.server_id.unwrap_or_default()).await?;
    let answers = server.is_some_and(|server| server.unreachable_since().is_none());
    Ok(answers.then_some(restore))
}

/// Whether [`stop_for_removal`] can end it. The rest goes on until it is done.
pub fn can_stop(restore: &BackupRestore) -> bool {
    matches!(restore.status, RestoreStatus::Queued | RestoreStatus::Restoring)
}

/// What to do about [`before_removal`].
pub fn removal_waits(restore: &BackupRestore) -> &'static str {
    if can_stop(restore) {
        "A backup of this site is being restored. Stop that on the Backups tab or wait until it is done, then try again."
    } else {
        "The restored database of this site is changing right now. Wait until that is done, then try again."
    }
}

/// Stops the site's restore and test before its database is removed. Its copies go with the database.
/// What could not be stopped is found by [`before_removal`].
pub async fn stop_for_removal(remote: &dyn Remote, site: &Site) -> laravel::Result<()> {
    let open = BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::finished_at.is_null())
        .get()
        .await?;
    for restore in open {
        if let Err(error) = halt(remote, &restore, "The site was removed during the restore.").await {
            tracing::warn!(site_id = site.id, %error, "could not stop the restore before the removal");
        }
    }
    Ok(())
}

/// Remembers the jobs of a site that leaves and that did not end in the panel: their server may not have answered.
/// It hears of them later. Call it in the transaction that deletes the site.
pub(crate) async fn note_open(site: &Site) -> laravel::Result<()> {
    let open = BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::status.eq(RestoreStatus::Restoring) & BackupRestore::job_id.is_not_null())
        .get()
        .await?;
    for restore in open {
        restore_leftovers::note(&restore).await?;
    }
    Ok(())
}

async fn halt(remote: &dyn Remote, restore: &BackupRestore, reason: &str) -> laravel::Result<bool> {
    let mut restore = restore.clone();
    loop {
        if !can_stop(&restore) {
            return Ok(false);
        }
        if let (Some(server_id), Some(job)) = (restore.server_id, restore.job_id) {
            restore_tests::stops(restore.id, job, StopCause::Person).await?;
            let server = Server::find_or_fail(server_id).await?;
            let ssh = remote.connect(&server).await?;
            let sent = restore.sent_at.unwrap_or(restore.updated_at);
            let known = match jobs::stop_sent(&ssh, &job.to_string(), sent).await {
                Ok(JobAnswer::Job(status)) => Some(status),
                Ok(_) => None,
                Err(error) if jobs::lost(&ssh, &job.to_string(), &error).await => None,
                Err(error) => return Err(error),
            };
            // Saved here: a removal of the site asks for its databases next.
            match known {
                Some(status) if status.state == JobState::Succeeded => {
                    settle(&restore, End::Done(Some(Box::new(status)))).await?;
                    return Ok(false);
                }
                None => match happened(&ssh, &restore).await {
                    Happened::Yes => {
                        settle(&restore, End::Done(None)).await?;
                        return Ok(false);
                    }
                    seen => {
                        restore_leftovers::note(&restore).await?;
                        match seen {
                            Happened::ByAnother(name) => {
                                let reason = format!(
                                    "{reason} The database {name} on {} is not from this restore, so it stays there.",
                                    server.name
                                );
                                return settle(&restore, End::Stopped(reason)).await;
                            }
                            // Its copy comes last, so a removal now would find nothing.
                            Happened::Working if !restore.purpose.is_test() => {
                                let note = format!(
                                    "{} has lost its record of this job, and still works on it. Nothing was stopped \
                                     or removed. Press Stop again when it is over.",
                                    server.name
                                );
                                return wait_with(&restore, note, None).await;
                            }
                            Happened::Unknown if !restore.purpose.is_test() => {
                                return clean_up(&restore).await;
                            }
                            _ => {}
                        }
                    }
                },
                _ => {}
            }
        }
        if settle(&restore, End::Stopped(reason.to_owned())).await? {
            return Ok(true);
        }
        // Its job was sent since the page was loaded, so that one has to stop.
        match BackupRestore::query().find(restore.id).await? {
            Some(now) if now.job_id != restore.job_id => restore = now,
            _ => return Ok(false),
        }
    }
}

/// Ends a restore that may have left a database: the server removes the one with that name, if there is one and
/// the job of this restore made it.
/// Not while the site is being removed: whoever does that says what happens to its databases, and the ones that
/// they keep stay. Returns whether nothing had changed about it meanwhile.
async fn clean_up(restore: &BackupRestore) -> laravel::Result<bool> {
    let text = format!(
        "Stopped. Sokmo does not know whether the server has made {}, so it removes it.",
        restore.restored_name
    );
    let changed = db::transaction(async |_| {
        let known = Box::pin(locked(restore.id)).await?;
        if known.is_none_or(|(_, site, _)| site.removing()) {
            return Ok(false);
        }
        let changed = update!(still(restore) {
            status: RestoreStatus::Removing,
            made_by: restore.job_id,
            waits_for_agent: false,
            job_id: None::<Uuid>,
            claimed_at: None::<Timestamp>,
            sent_at: None::<Timestamp>,
            unsure_since: None::<Timestamp>,
            error: None::<String>,
            log: Json(with(restore, step(text, None))),
        })
        .await?;
        Ok(changed > 0)
    })
    .await?;
    if changed {
        dispatch(restore.id).await;
    }
    Ok(changed)
}

async fn refuse_when_busy(server: &Server, site: &Site, restore: &BackupRestore) -> laravel::Result<()> {
    if site.removing() || php_versions::site_busy(site).await? {
        invalid!(restore => "A deploy of this site is running. Try again when it is done.");
    }
    if backups::busy(server.id).await? || busy_for_a_person(server.id, Some(restore.id)).await? {
        invalid!(restore => format!("{} is busy with a backup. Try again when it is done.", server.name));
    }
    if php_versions::removing(server.id).await? {
        invalid!(restore => format!("{} is removing a PHP version. Try again when it is done.", server.name));
    }
    if database_programs::installing(server.id).await? {
        invalid!(restore => format!("{} is installing a database. Try again when it is done.", server.name));
    }
    Ok(())
}

/// The server, the site and the restore, locked in the order that deploys and backups use.
async fn locked(id: u64) -> laravel::Result<Option<(Server, Site, BackupRestore)>> {
    let known = BackupRestore::query().find(id).await?;
    let Some((server_id, site_id)) = known.and_then(|restore| Some((restore.server_id?, restore.site_id?))) else {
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
    let restore = BackupRestore::query()
        .filter(BackupRestore::id.eq(id))
        .lock_for_update()
        .first()
        .await?;
    Ok(server
        .zip(site)
        .zip(restore)
        .map(|((server, site), restore)| (server, site, restore)))
}

async fn begin(restore: &mut BackupRestore, status: RestoreStatus) -> laravel::Result<()> {
    let switches = RestoreStatus::SWITCHES.contains(&status);
    update!(restore {
        status,
        switch_asked_at: switches.then(|| laravel::now().timestamp()),
        job_id: None::<Uuid>,
        claimed_at: None::<Timestamp>,
        sent_at: None::<Timestamp>,
        unsure_since: None::<Timestamp>,
        error: None::<String>,
    })
    .await
}

/// The minute's check sends it too, so a queue that is down only delays it.
pub(super) async fn dispatch(restore_id: u64) {
    if let Err(error) = (MoveRestore { restore_id }).dispatch().await {
        tracing::warn!(restore_id, %error, "could not queue the restore");
    }
}

fn stamp(at: Timestamp) -> String {
    at.strftime("%Y%m%d_%H%M%S").to_string()
}

fn line(tone: LineTone, text: impl Into<String>) -> RestoreLine {
    RestoreLine {
        at: laravel::now().timestamp(),
        tone,
        text: text.into(),
        step: None,
    }
}

fn step(text: impl Into<String>, step: Option<RestoreStep>) -> RestoreLine {
    RestoreLine {
        step,
        ..line(LineTone::Step, text)
    }
}

fn with(restore: &BackupRestore, line: RestoreLine) -> Vec<RestoreLine> {
    let mut log = restore.log.0.clone();
    // A failure that comes back every minute is one line.
    if log.last().is_none_or(|last| last.text != line.text) {
        log.push(line);
    }
    log
}

async fn audit(user: &User, restore: &BackupRestore, action: &str) -> laravel::Result<()> {
    let meta = json!({ "backup_at": restore.backup_at });
    AuditLog::for_team(user, restore.team_id, action, &restore.domain, "succeeded", Some(meta)).await?;
    Ok(())
}

/// Every minute: sends what waits and asks about what runs.
pub async fn move_along() -> laravel::Result<()> {
    let open = BackupRestore::query()
        .filter(BackupRestore::finished_at.is_null())
        .order_by(BackupRestore::id)
        .get()
        .await?;
    for restore in open {
        let restore_id = restore.id;
        // One restore's trouble must not keep the others waiting.
        if let Err(error) = Box::pin(move_one(restore)).await {
            tracing::error!(restore_id, %error, "could not go on with a restore");
        }
    }
    Ok(())
}

async fn move_one(restore: BackupRestore) -> laravel::Result<()> {
    if restore.site_id.is_none() || restore.server_id.is_none() {
        // The copies went with the database, or the panel no longer reaches them.
        Box::pin(forget(restore)).await?;
    } else if restore_tests::too_late(&restore) {
        // Said from here, because the queue may be what does not run.
        Box::pin(settle(&restore, End::Failed(restore_tests::never_started(&restore)))).await?;
    } else if Box::pin(call_off_late_switch(&restore)).await? {
        // The same.
    } else if RestoreStatus::MOVING.contains(&restore.status) {
        MoveRestore { restore_id: restore.id }.dispatch().await?;
    }
    Ok(())
}

/// Before this a switch may still be sent.
fn switch_deadline() -> Timestamp {
    laravel::now().minus(SWITCH_WITHIN_MINUTES.minutes()).timestamp()
}

fn late_switch(restore: &BackupRestore) -> bool {
    RestoreStatus::SWITCHES.contains(&restore.status)
        && restore.job_id.is_none()
        && restore.switch_asked_at.is_none_or(|at| at <= switch_deadline())
}

/// Returns whether it was too late for this one.
async fn call_off_late_switch(restore: &BackupRestore) -> laravel::Result<bool> {
    if !late_switch(restore) {
        return Ok(false);
    }
    db::transaction(async |_| {
        let current = BackupRestore::query()
            .filter(BackupRestore::id.eq(restore.id))
            .lock_for_update()
            .first()
            .await?;
        // A worker can have sent it a moment ago.
        let Some(restore) = current.filter(late_switch) else {
            return Ok(false);
        };
        let why = "Sokmo could not start this in time, so nothing was changed. Try again.".to_owned();
        record(&restore, &End::Failed(why.clone().into())).await?;
        undone(restore, RestoreStatus::Failed, why).await?;
        Ok(true)
    })
    .await
}

async fn forget(mut restore: BackupRestore) -> laravel::Result<()> {
    update!(restore {
        status: RestoreStatus::Removed,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await
}

/// Sends the job of a restore, or asks how it is going. Returns whether to ask again soon.
pub async fn advance(remote: &dyn Remote, resolver: &Resolver, id: u64) -> laravel::Result<bool> {
    let restore = BackupRestore::query().find(id).await?;
    let Some(restore) = restore.filter(|restore| RestoreStatus::MOVING.contains(&restore.status)) else {
        return Ok(false);
    };
    if restore.job_id.is_some() {
        // Nobody watches the weekly test, so once a minute is enough.
        let watched = restore_tests::watched(&restore).await?;
        return Ok(Box::pin(follow(remote, restore)).await? && watched);
    }
    if restore_tests::too_late(&restore) {
        Box::pin(settle(&restore, End::Failed(restore_tests::never_started(&restore)))).await?;
        return Ok(false);
    }
    // A cleanup can wait for its server for days, and then it still has time until a test is over.
    let cleans_up = restore.status == RestoreStatus::Removing && restore.compares_job();
    if !restore.purpose.is_test()
        && !cleans_up
        && let Some(server_id) = restore.server_id
        && let Err(error) = Box::pin(restore_tests::make_way(remote, &[server_id])).await
    {
        tracing::warn!(restore_id = id, %error, "could not stop a test for a restore");
    }
    if Box::pin(call_off_late_switch(&restore)).await? {
        return Ok(false);
    }
    let mut restore = match Box::pin(claim(id)).await? {
        Claim::Taken(restore) => *restore,
        Claim::Over => return Ok(false),
        Claim::Waits => {
            let old = laravel::now().minus(GIVE_UP_HOURS.hours()).timestamp();
            if restore.updated_at <= old {
                let reason = "It could not start for a day. Check the server and its other jobs.";
                Box::pin(settle(&restore, End::Failed(reason.to_owned().into()))).await?;
            }
            return Ok(false);
        }
        Claim::Refused(reason) => {
            Box::pin(settle(&restore, End::Failed(reason.to_owned().into()))).await?;
            return Ok(false);
        }
    };
    let mut mine = Mine {
        id,
        times: claims::Times::new(restore.claimed_at),
    };
    let work = Box::pin(send(remote, resolver, &mut restore));
    let Some(sent) = claims::hold(&mut mine, work).await else {
        tracing::warn!(restore_id = id, "another worker took over a step of a restore");
        return Ok(false);
    };
    match sent {
        Ok(sent) => Ok(sent && restore_tests::watched(&restore).await?),
        Err(reason) => {
            Box::pin(settle(&restore, End::Failed(reason))).await?;
            Ok(false)
        }
    }
}

/// The claim of the worker that makes this step.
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
        let waiting = BackupRestore::query().filter(BackupRestore::id.eq(self.id) & BackupRestore::job_id.is_null());
        let known = BackupRestore::claimed_at.eq(self.times.at) | BackupRestore::claimed_at.eq(self.times.sent);
        self.times.sent = now;
        let renewed = update!(waiting.clone().filter(known) {
            claimed_at: now
        })
        .await?;
        if won(renewed, waiting.clone().filter(BackupRestore::claimed_at.eq(now))).await? {
            self.times.at = now;
            return Ok(true);
        }
        Ok(!waiting.filter(BackupRestore::claimed_at.is_not_null()).exists().await?)
    }
}

enum Claim {
    Taken(Box<BackupRestore>),
    Waits,
    /// It ended here, because it is not wanted any more.
    Over,
    /// A person pressed a button for now, not for some time later.
    Refused(&'static str),
}

async fn claim(id: u64) -> laravel::Result<Claim> {
    db::transaction(async |_| {
        let Some((server, site, mut restore)) = Box::pin(locked(id)).await? else {
            return Ok(Claim::Waits);
        };
        let taken = restore.claimed_at.is_some_and(|at| at > claims::lost());
        if taken || restore.job_id.is_some() || !RestoreStatus::MOVING.contains(&restore.status) {
            return Ok(Claim::Waits);
        }
        if restore.purpose == RestorePurpose::WeeklyTest
            && backup_plans::called_off(site.id, restore.created_at, restore_tests::of_first(&restore).await?).await?
        {
            let end = End::Stopped(backup_plans::TURNED_OFF.to_owned());
            Box::pin(restore_tests::ended(restore, &end)).await?;
            return Ok(Claim::Over);
        }
        let switches = RestoreStatus::SWITCHES.contains(&restore.status);
        let in_the_way = server.status != ServerStatus::Ready
            || server.switching_agent
            || site.removing()
            || site.setup_status == SetupStatus::Running
            || site_changes::running(site.id).await?
            || database_programs::installing(server.id).await?
            || (switches && (site.environment_pending_at.is_some() || deployments::active(&site).await?))
            || (switches && super::tuning::address_waits(site.id).await?.is_some())
            || backups::busy(server.id).await?
            || busy(server.id, Some(id)).await?
            || (restore.purpose.is_test() && restore_tests::in_the_way(server.id, &restore).await?);
        if in_the_way {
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

/// Whose fault it is that a step did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// The backup cannot be restored on its server. Only this makes a test fail.
    Backup,
    /// There is no room for a second database.
    Space,
    /// PostgreSQL refused, which a restart in the middle also looks like.
    Unsure,
    /// A server, storage or the panel. It says nothing about the backup.
    Other,
}

/// Why a step did not work.
#[derive(Clone, Debug)]
pub(super) struct Why {
    pub fault: Fault,
    /// In words that a person reads.
    pub text: String,
}

impl From<String> for Why {
    fn from(text: String) -> Self {
        Self {
            fault: Fault::Other,
            text,
        }
    }
}

impl Why {
    fn of_backup(text: impl Into<String>) -> Self {
        Self {
            fault: Fault::Backup,
            text: text.into(),
        }
    }
}

/// Sends the job, and returns whether it may be running now. From the moment that it can be there,
/// `restore` has its ID, and an error is what the server said about it.
async fn send(remote: &dyn Remote, resolver: &Resolver, restore: &mut BackupRestore) -> Result<bool, Why> {
    let id = restore.id;
    let unexpected = |error: laravel::Error| {
        tracing::error!(restore_id = id, %error, "could not start a step of the restore");
        "The panel could not start this. Try again.".to_owned()
    };
    let gone = || "The site or its server was removed.".to_owned();
    let site = Site::query()
        .with(Site::server)
        .find(restore.site_id.unwrap_or_default())
        .await
        .map_err(unexpected)?
        .ok_or_else(gone)?;
    let mut server = Server::query()
        .find(restore.server_id.unwrap_or_default())
        .await
        .map_err(unexpected)?
        .ok_or_else(gone)?;

    let ssh = remote.connect(&server).await.map_err(|error| {
        tracing::warn!(restore_id = id, %error, "could not connect for a restore");
        format!("Could not connect to {}. Check the server and try again.", server.name)
    })?;
    if !ssh.agent() {
        return Err(backup_plans::needs_agent(&[server.name]).into());
    }
    if restore.status == RestoreStatus::Removing && restore.compares_job() {
        if !Box::pin(may_clean_up(&ssh, &mut server, &site, restore)).await? {
            return Ok(false);
        }
    } else {
        let needed = RESTORE_AGENT.max(agent_for(site.database_program()));
        let version = Box::pin(agent_updates::keep_current_now(&ssh, &mut server, needed))
            .await
            .map_err(unexpected)?;
        if version.is_none_or(|version| version < needed) {
            if let Some(newer) = server.newer_agent() {
                return Err(newer.into());
            }
            let (major, minor, patch) = needed;
            return Err(format!(
                "A restore needs sokmo-agent {major}.{minor}.{patch} on {}, and it could not be updated. Its server page says why.",
                server.name
            )
            .into());
        }
    }

    let kept = restore.kept_name.as_deref().unwrap_or_default();
    let request = match restore.status {
        RestoreStatus::Queued => Box::pin(prepare(resolver, &site, restore)).await?,
        RestoreStatus::Switching => jobs::switch_database(&site, &restore.restored_name, kept),
        RestoreStatus::Returning => jobs::switch_database(&site, kept, &restore.restored_name),
        _ => {
            // Another copy can have the name by now. An agent from before does not compare the job.
            let made = restore.copy_job.filter(|_| database_copies::known_to(&server));
            let job = restore.made_by.or(made);
            jobs::remove_copy(&site, restore.copy(), job.map(|job| job.to_string()))
        }
    };
    // The preparations can take minutes.
    if restore_tests::too_late(restore) {
        return Err(restore_tests::never_started(restore));
    }
    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let job: Uuid = request.id.parse().map_err(|_| "Could not name the job.".to_owned())?;
    let mut expected = BackupRestore::query()
        .filter(BackupRestore::id.eq(id) & BackupRestore::status.eq(restore.status) & BackupRestore::job_id.is_null());
    if RestoreStatus::SWITCHES.contains(&restore.status) {
        // It can have been called off meanwhile, and a person asked again.
        expected = expected.filter(
            BackupRestore::switch_asked_at.gt(switch_deadline())
                & BackupRestore::switch_asked_at.eq(restore.switch_asked_at),
        );
    }
    let running = match restore.status {
        RestoreStatus::Queued => RestoreStatus::Restoring,
        status => status,
    };
    let saved = update!(expected {
        status: running,
        job_id: Some(job),
        sent_at: Some(laravel::now().timestamp()),
        error: None::<String>,
    })
    .await
    .map_err(unexpected)?;
    if !won(
        saved,
        BackupRestore::query().filter(BackupRestore::id.eq(id) & BackupRestore::job_id.eq(job)),
    )
    .await
    .map_err(unexpected)?
    {
        return Ok(false);
    }
    restore.status = running;
    restore.job_id = Some(job);
    let answer = match jobs::start(&ssh, &request).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(restore_id = id, %error, "the server did not confirm the job");
            // The connection can break after the server took the job, or while the job is on its way there.
            match jobs::status(&ssh, &request.id).await {
                Ok(JobAnswer::Unknown) if !jobs::said_no(&error) => return Ok(true),
                Ok(answer) => answer,
                Err(_) => return Ok(true),
            }
        }
    };
    match answer {
        JobAnswer::Job(_) => {}
        JobAnswer::Busy { .. } if restore.purpose.is_test() => {
            restore_tests::wait_again(id, job, restore.attempt)
                .await
                .map_err(unexpected)?;
            return Ok(false);
        }
        JobAnswer::Busy { .. } => {
            return Err(format!("{} is still busy with another job. Try again later.", server.name).into());
        }
        JobAnswer::Unknown => {
            return Err(format!(
                "{} did not accept the job. Check the server and try again.",
                server.name
            )
            .into());
        }
    }
    // The server works from here on. Trouble in the panel does not end that, and the minute's check
    // finds the job by its ID.
    Ok(match Box::pin(still_wanted(remote, &ssh, restore, server.id)).await {
        Ok(wanted) => wanted,
        Err(error) => {
            tracing::error!(restore_id = id, %error, "could not look at a restore after its job began");
            true
        }
    })
}

/// Whether the server can remove the copy of a restore whose end nobody heard. Only an agent that compares the job
/// does it: another restore can have made a database with that name. And only after the job before it is over,
/// because its copy comes last. Until then the removal waits, and the page says what for.
async fn may_clean_up(
    ssh: &Connection,
    server: &mut Server,
    site: &Site,
    restore: &BackupRestore,
) -> Result<bool, Why> {
    let unexpected = |error: laravel::Error| {
        tracing::error!(restore_id = restore.id, %error, "could not look at a copy before its removal");
        "The panel could not start this. Try again.".to_owned()
    };
    let version = Box::pin(agent_updates::keep_current_for(ssh, server, COPIES_AGENT))
        .await
        .inspect_err(|error| tracing::warn!(server_id = server.id, %error, "could not read the version of the agent"));
    let (name, on) = (&restore.restored_name, &server.name);
    // Without the claim, nothing else on the server waits for this.
    let wait = async |note: String, waits_for_agent: bool| {
        update!(still(restore) {
            claimed_at: None::<Timestamp>,
            error: Some(note),
            waits_for_agent,
        })
        .await
        .map_err(unexpected)
    };
    if !matches!(version, Ok(Some(version)) if version >= COPIES_AGENT) {
        let (major, minor, patch) = COPIES_AGENT;
        let note = format!(
            "Before Sokmo removes {name}, {on} has to say which restore made it. That needs sokmo-agent \
             {major}.{minor}.{patch} or later. Update it on the page of the server. Then Sokmo goes on by itself."
        );
        wait(note, true).await?;
        return Ok(false);
    }
    if restore.job_unknown() {
        let reason = format!(
            "Sokmo does not know any more whether this restore made {name}. If there is a database with this name on \
             {on}, it stays there."
        );
        Box::pin(settle(restore, End::Stopped(reason)))
            .await
            .map_err(unexpected)?;
        return Ok(false);
    }
    let job = restore.made_by.map(|job| job.to_string());
    let note = match database_copies::ask(ssh, site, job).await {
        Ok(found) if !found.working => return Ok(true),
        Ok(_) => format!("{on} still works on this restore. Sokmo removes {name} when that is over."),
        Err(error) => {
            tracing::warn!(restore_id = restore.id, %error, "could not ask whether a restore is over");
            format!("{on} did not say whether this restore is over. Sokmo asks again, and then removes {name}.")
        }
    };
    wait(note, false).await?;
    Ok(false)
}

/// Stops a job that nobody wants any more. `sent` is the restore with that job.
async fn still_wanted(
    remote: &dyn Remote,
    ssh: &Connection,
    sent: &BackupRestore,
    server_id: u64,
) -> laravel::Result<bool> {
    // Someone can have stopped the restore before the job arrived there.
    if let Some(job) = sent.job_id
        && !still(sent).exists().await?
    {
        jobs::stop(ssh, &job.to_string()).await?;
        return Ok(false);
    }
    // A deploy or a person's restore can have begun while the test was on its way.
    if sent.purpose.is_test() && restore_tests::in_the_way(server_id, sent).await? {
        restore_tests::make_way(remote, &[server_id]).await?;
        return Ok(false);
    }
    Ok(true)
}

/// Looks at the file before the server gets work: is it there, whole, and made for our key?
async fn prepare(resolver: &Resolver, site: &Site, restore: &BackupRestore) -> Result<JobRequest, Why> {
    let id = restore.id;
    let unexpected = |error: laravel::Error| {
        tracing::error!(restore_id = id, %error, "could not prepare the restore");
        "The panel could not start the restore. Try again.".to_owned()
    };
    let program = site.database_program();
    if !restore.purpose.is_test()
        && let Some(reason) = not_yet(site, "restores")
    {
        return Err(reason.into());
    }
    let backup = Backup::query()
        .with(Backup::storage_connection)
        .find(restore.backup_id.unwrap_or_default())
        .await
        .map_err(unexpected)?;
    let connection = backup
        .as_ref()
        .and_then(|backup| Option::<StorageConnection>::clone(&backup.storage_connection));
    let (Some(backup), Some(connection)) = (backup, connection) else {
        return Err("The backup or its storage connection was removed.".to_owned().into());
    };
    if backup.program() != program {
        return Err(format!("The backup is not of a database in {}.", program.name()).into());
    }
    let (Some(object), Some(bytes)) = (
        &backup.object_key,
        backup.bytes.and_then(|bytes| u64::try_from(bytes).ok()),
    ) else {
        return Err("Only a complete backup can be restored.".to_owned().into());
    };
    let team_key = BackupKey::first_where(BackupKey::team_id.eq(restore.team_id))
        .await
        .map_err(unexpected)?
        .ok_or_else(|| Why::of_backup("The team has no backup key any more, so nobody can open this backup here."))?;

    // For the comparison before a switch. A restore goes on without it. A test does not: a program
    // that is down would look like a bad backup.
    let live = Box::pin(site_data::database(site, true)).await;
    if restore.purpose.is_test()
        && let Err(error) = &live
    {
        tracing::warn!(restore_id = id, %error, "could not read the database before a test");
        return Err(format!("{} on the server did not answer.", program.name()).into());
    }
    if let Ok(live) = live {
        let made = backup.postgres_version.and_then(|version| u32::try_from(version).ok());
        if made.is_some_and(|made| made > live.version()) || backup.newer_than(live.release()) {
            return Err(Why::of_backup(JobProblem::OlderPostgres.message_for(program)));
        }
        update!(BackupRestore::query().filter(BackupRestore::id.eq(id)) {
            live_tables: i32::try_from(live.tables()).ok(),
            live_bytes: i64::try_from(live.bytes()).ok(),
        })
        .await
        .map_err(unexpected)?;
    }

    let bucket = storage::open(&connection, resolver)
        .await
        .map_err(|error| error.to_string())?;
    match bucket.size(object).await.map_err(|error| error.to_string())? {
        None => {
            return Err(Why::of_backup(format!(
                "The backup is no longer in {}. Someone or a clean-up rule of the bucket deleted it.",
                connection.bucket
            )));
        }
        Some(size) if size != bytes => return Err(Why::of_backup(JobProblem::BackupDamaged.message())),
        Some(_) => {}
    }
    let start = bucket.beginning(object).await.map_err(|error| error.to_string())?;
    let file_key = backup_files::file_key(&start, &team_key.private_key).map_err(|error| {
        let problem = match error {
            Unopened::Damaged => JobProblem::BackupDamaged,
            Unopened::OtherKey => JobProblem::BackupKey,
        };
        Why::of_backup(problem.message())
    })?;
    if let Some(left) = Box::pin(backup_seals::settle_older(&bucket, &backup))
        .await
        .map_err(unexpected)?
    {
        return Err(format!(
            "Sokmo checks the older backups in {} first, and has no answer yet about {}. Try again in a few minutes.",
            connection.bucket,
            backup_seals::name(&left)
        )
        .into());
    }
    let what = match backup_seals::claim(&backup, &file_key).await.map_err(unexpected)? {
        File::Own => None,
        File::OfAnother => Some("is the file of another backup"),
        File::Replaced | File::Unreadable => Some("is not the one that Sokmo put there for this backup"),
    };
    if let Some(what) = what {
        return Err(Why::of_backup(format!(
            "The file in {} {what}, so it is not restored. Choose another backup, and check who can write to the \
             bucket.",
            connection.bucket
        )));
    }
    let url = bucket
        .download_url(object, &backup.file_name(), LINK_VALID)
        .map_err(|error| error.to_string())?;
    let keep_as = (!restore.purpose.is_test()).then_some(restore.restored_name.as_str());
    Ok(jobs::restore_database(site, Download { url, bytes, file_key }, keep_as))
}

/// What a step looks like in the output.
fn words(job: &JobStatus) -> Option<(&'static str, RestoreStep)> {
    Some(match job.step {
        JobStep::ReadingBackup => ("Opening the backup and looking for free disk space", RestoreStep::Check),
        JobStep::RestoringData => ("Reading the data into a new database", RestoreStep::Read),
        JobStep::BuildingIndexes => ("All data is in. Building indexes and checking keys", RestoreStep::Index),
        JobStep::CountingRows => ("Counting the rows of every table", RestoreStep::Count),
        JobStep::SwitchingDatabase => (
            "Closing the site's connections and changing the names",
            RestoreStep::Switch,
        ),
        JobStep::RemovingDatabase => ("Removing the copy", RestoreStep::Remove),
        _ => return None,
    })
}

async fn follow(remote: &dyn Remote, mut restore: BackupRestore) -> laravel::Result<bool> {
    restore.load(BackupRestore::server).await?;
    let (Some(server), Some(job)) = (Option::<Server>::clone(&restore.server), restore.job_id) else {
        return Ok(false);
    };
    let sent = restore.sent_at.unwrap_or(restore.updated_at);
    let known = match remote.connect_for_poll(&server).await {
        Ok(ssh) => match jobs::status(&ssh, &job.to_string()).await {
            Ok(JobAnswer::Job(status)) => Ok(status),
            Ok(_) if sent > ago(jobs::ARRIVAL_MINUTES.minutes()) => return Ok(true),
            Ok(_) => {
                let came = sent <= ago(RECORDED_DAYS.days()) || told(&restore, sent);
                return Box::pin(without_record(&ssh, &server, &restore, came)).await;
            }
            Err(error) if jobs::lost(&ssh, &job.to_string(), &error).await => {
                return Box::pin(without_record(&ssh, &server, &restore, true)).await;
            }
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    let status = match known {
        Ok(status) => status,
        Err(error) => {
            tracing::warn!(restore_id = restore.id, %error, "could not read the job of a restore");
            // The server removes the copy of a test itself. One that a person asked for stays there, so
            // the panel must hear of it.
            if sent <= laravel::now().minus(GIVE_UP_HOURS.hours()).timestamp() && restore.purpose.is_test() {
                restore_leftovers::note(&restore).await?;
                let reason = if jobs::newer(&error) {
                    jobs::newer_note(&server.name)
                } else {
                    format!("Sokmo could not reach {} for a day.", server.name)
                };
                Box::pin(settle(&restore, End::Failed(reason.into()))).await?;
                return Ok(false);
            }
            let note = if error.to_string().contains(SWITCH_NOT_KNOWN) {
                format!(
                    "PostgreSQL on {} has not said yet whether the switch happened, so Sokmo does not know yet which \
                     database the site uses. Sokmo keeps asking.",
                    server.name
                )
            } else if jobs::newer(&error) {
                jobs::newer_note(&server.name)
            } else {
                format!(
                    "Sokmo cannot reach {} right now. The work goes on there, and Sokmo keeps asking.",
                    server.name
                )
            };
            // Of a job that is over, the last thing that the server said stays.
            if restore.unsure_since.is_none() && restore.error.as_ref() != Some(&note) {
                update!(still(&restore) { error: Some(note) }).await?;
            }
            return Ok(true);
        }
    };
    let end = match (status.state, status.problem) {
        (JobState::Running, _) => None,
        // A word from a newer agent. Only the end time tells whether it still works.
        (JobState::Unknown, _) if status.finished_at.is_none() => None,
        (JobState::Succeeded, _) => Some(End::Done(Some(Box::new(status.clone())))),
        (JobState::Stopped, _) => Some(End::Stopped(
            "It was stopped on the server. Nothing was changed.".to_owned(),
        )),
        (JobState::Failed | JobState::Unknown, problem) => Some(End::Failed(explain(problem, &status))),
    };
    if let Some(end) = end {
        Box::pin(settle(&restore, end)).await?;
        return Ok(false);
    }
    let log = match words(&status) {
        Some((words, part)) => with(&restore, step(words, Some(part))),
        None => restore.log.0.clone(),
    };
    let bytes = if restore.status == RestoreStatus::Restoring {
        i64::try_from(status.bytes).ok()
    } else {
        restore.bytes
    };
    update!(still(&restore) {
        bytes,
        log: Json(log),
        unsure_since: None::<Timestamp>,
        error: None::<String>,
    })
    .await?;
    Ok(true)
}

/// Whether the server said anything about the job that was sent at this time.
fn told(restore: &BackupRestore, sent: Timestamp) -> bool {
    let progress = |line: &RestoreLine| line.step.is_some() && line.at >= sent;
    restore.log.0.iter().any(progress) || (restore.status == RestoreStatus::Restoring && restore.bytes.is_some())
}

/// The job is over, and the server cannot say how it ended. The names and the marks of the databases tell it,
/// because each step changes them last and all at once. When they do not, nothing is forgotten and the next check
/// asks again.
/// `came` is whether the job can have been there at all.
async fn without_record(
    ssh: &Connection,
    server: &Server,
    restore: &BackupRestore,
    came: bool,
) -> laravel::Result<bool> {
    let Seen { happened, unfinished } = seen(ssh, restore).await;
    // A step that ended well has no temporary database any more. After any other one only the server knows, also
    // when it knows nothing of the job.
    if restore.status == RestoreStatus::Restoring && happened != Happened::Yes && unfinished != Some(false) {
        restore_leftovers::note(restore).await?;
    }
    let name = &server.name;
    let sent = restore.sent_at.unwrap_or(restore.updated_at);
    let lost = if came {
        format!("{name} has lost its record of this job, so Sokmo does not know")
    } else {
        format!("{name} does not know this job, so Sokmo does not know")
    };
    let reason = match (happened, restore.status) {
        (Happened::Yes, _) => {
            Box::pin(settle(restore, End::Done(None))).await?;
            return Ok(false);
        }
        _ if restore.purpose.is_test() => format!("{lost} how it ended."),
        (Happened::No, _) if !came && unfinished != Some(true) => {
            format!("{name} does not know this job. It never started there.")
        }
        // PostgreSQL can still be at it after the job is gone.
        (seen, _) if seen == Happened::Working || sent > ago(SWITCHES_WITHIN_HOURS.hours()) => {
            let note = format!("{lost} yet how it ended. Sokmo keeps asking.");
            return wait_with(restore, note, None).await;
        }
        (Happened::ByAnother(other), RestoreStatus::Switching | RestoreStatus::Returning) => {
            let note = format!(
                "{lost} which database the site uses. There is a database {other} on {name}, and this step did not \
                 give it that name."
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        (Happened::Unknown, RestoreStatus::Switching | RestoreStatus::Returning) => {
            let new = match (restore.status, &restore.kept_name) {
                (RestoreStatus::Switching, Some(kept)) => kept,
                _ => &restore.restored_name,
            };
            let note = format!(
                "{lost} which database the site uses. When there is a database {new} on {name}, the two changed \
                 their names."
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        (_, RestoreStatus::Switching | RestoreStatus::Returning) => {
            format!("The databases on {name} have kept their names, so nothing was changed. Try again.")
        }
        (Happened::No, RestoreStatus::Removing) => format!("The copy is still on {name}. Remove it again."),
        (_, RestoreStatus::Removing) => format!("{lost} whether the copy was removed. Remove it again."),
        (Happened::No, _) => format!("The restore on {name} did not get to its end. Nothing was changed. Try again."),
        (Happened::ByAnother(other), _) => {
            let note = format!(
                "{lost} how it ended. The site's own database was only read. There is a database {other} on {name}, and \
                 this restore did not make it. Stop leaves it there."
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        _ => {
            let note = format!(
                "{lost} how it ended. The site's own database was only read. A database {} may be on {name}. Stop \
                 removes it.",
                restore.restored_name
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
    };
    Box::pin(settle(restore, End::Failed(reason.into()))).await?;
    Ok(false)
}

/// The next check asks again. `unsure` is the time when nothing works on it any more.
async fn wait_with(restore: &BackupRestore, note: String, unsure: Option<Timestamp>) -> laravel::Result<bool> {
    let unsure_since = restore.unsure_since.or(unsure);
    if restore.error.as_ref() != Some(&note) || restore.unsure_since != unsure_since {
        update!(still(restore) { error: Some(note), unsure_since }).await?;
    }
    Ok(false)
}

/// Whether the current step of a restore happened, by the names and the marks of the databases.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Happened {
    Yes,
    /// Every database has the name from before.
    No,
    /// PostgreSQL still works on it.
    Working,
    /// A database has one of these names, and it is not the one that this restore gave it to.
    ByAnother(String),
    /// Nobody can say it.
    Unknown,
}

/// The site and the job that a copy has as its mark, or that it has none of this site.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mark {
    Job(String),
    Another,
}

/// The databases of a site beside its own, by name.
struct Beside {
    copies: Vec<(String, Mark)>,
    working: bool,
    /// See [`Seen::unfinished`].
    unfinished: Option<bool>,
}

/// What a server says about a job that it has no record of.
struct Seen {
    happened: Happened,
    /// Whether something of the job is still there that is no finished copy, or works. `None`: nobody said it.
    unfinished: Option<bool>,
}

/// Asks the agent, on both kinds of servers. Before 0.17.0 the login of the site reads the same, which works
/// without its password only on the site's own server.
async fn beside(ssh: &Connection, site: &Site, restore: &BackupRestore, names: &[&str]) -> Option<Beside> {
    let server = Server::query().find(restore.server_id?).await.ok()??;
    if database_copies::known_to(&server) {
        let job = restore.job_id.map(|job| job.to_string());
        let found = database_copies::ask(ssh, site, job)
            .await
            .inspect_err(|error| tracing::warn!(restore_id = restore.id, %error, "could not ask for copies"))
            .ok()?;
        // The site always has a database with its own name, so an answer without that one is none.
        let copies = found.copies.filter(|_| found.live)?;
        let ours = copies.into_iter().map(|copy| (copy.name, Mark::Job(copy.job)));
        let others = found.unmarked.into_iter().map(|name| (name, Mark::Another));
        let left = restore
            .job_id
            .is_some_and(|job| found.unfinished.contains(&job.to_string()));
        return Some(Beside {
            copies: ours.chain(others).collect(),
            working: found.working,
            unfinished: Some(left || found.working),
        });
    }
    if site.database_server_id.is_some() {
        return None;
    }
    let target = site.target().ok()?;
    let mut asked = vec![target.database.as_str()];
    asked.extend(names);
    let command = crate::services::site_data::names(&target, ssh.agent(), &asked);
    let answer = commands::capture_data(&*ssh.runner, &command).await.ok()?;
    let ours = format!("sokmo:{}:", site.public_id);
    let mut live = false;
    let mut copies = Vec::new();
    for line in &answer.lines {
        let (name, comment) = line.trim().split_once('|').unwrap_or((line.trim(), ""));
        live |= name == target.database;
        let mark = match comment.strip_prefix(&ours) {
            Some(job) => Mark::Job(job.to_owned()),
            None => Mark::Another,
        };
        copies.push((name.to_owned(), mark));
    }
    (answer.succeeded && live).then_some(Beside {
        copies,
        working: false,
        unfinished: None,
    })
}

async fn happened(ssh: &Connection, restore: &BackupRestore) -> Happened {
    seen(ssh, restore).await.happened
}

async fn seen(ssh: &Connection, restore: &BackupRestore) -> Seen {
    Box::pin(look(ssh, restore)).await.unwrap_or(Seen {
        happened: Happened::Unknown,
        unfinished: None,
    })
}

async fn look(ssh: &Connection, restore: &BackupRestore) -> Option<Seen> {
    let site = Site::query().find(restore.site_id?).await.ok()??;
    // A test keeps no copy that could say it.
    if restore.purpose.is_test() || site.database_program() != DatabaseKind::Postgresql {
        return None;
    }
    let (restored, kept) = (restore.restored_name.as_str(), restore.kept_name.as_deref());
    let (comes, goes) = match restore.status {
        RestoreStatus::Restoring => (Some(restored), None),
        RestoreStatus::Switching => (Some(kept?), Some(restored)),
        RestoreStatus::Returning => (Some(restored), Some(kept?)),
        RestoreStatus::Removing => (None, Some(restore.copy())),
        _ => return None,
    };
    let names: Vec<&str> = comes.into_iter().chain(goes).collect();
    if !names.iter().all(|name| is_copy_name(name, &restore.database_name)) {
        return None;
    }
    let beside = beside(ssh, &site, restore, &names).await?;
    Some(Seen {
        happened: compare(restore, &beside, comes, goes)?,
        unfinished: beside.unfinished,
    })
}

/// `comes` is the name of the database that this step makes, and `goes` the one that it takes away.
fn compare(restore: &BackupRestore, beside: &Beside, comes: Option<&str>, goes: Option<&str>) -> Option<Happened> {
    if beside.working {
        return Some(Happened::Working);
    }
    let mark = |name: &str| {
        beside
            .copies
            .iter()
            .find(|(copy, _)| copy == name)
            .map(|(_, mark)| mark)
    };
    // This job writes its number together with the name.
    let made = Mark::Job(restore.job_id?.to_string());
    if let Some(name) = comes
        && mark(name).is_some_and(|mark| *mark != made)
    {
        return Some(Happened::ByAnother(name.to_owned()));
    }
    if let Some(name) = goes
        && mark(name) == Some(&Mark::Another)
    {
        return Some(Happened::ByAnother(name.to_owned()));
    }
    let has = |name: &str| mark(name).is_some();
    Some(if comes.is_none_or(has) && !goes.is_some_and(has) {
        Happened::Yes
    } else if !comes.is_some_and(has) && goes.is_none_or(has) {
        Happened::No
    } else {
        Happened::Unknown
    })
}

/// This restore, if nothing has changed about its job meanwhile, and it is no later switch of the same copy.
fn still(restore: &BackupRestore) -> db::Builder<BackupRestore> {
    BackupRestore::query().filter(
        BackupRestore::id.eq(restore.id)
            & BackupRestore::status.eq(restore.status)
            & BackupRestore::job_id.eq(restore.job_id)
            & BackupRestore::switch_asked_at.eq(restore.switch_asked_at),
    )
}

fn explain(problem: Option<JobProblem>, status: &JobStatus) -> Why {
    let Some(problem) = problem else {
        return "It failed on the server.".to_owned().into();
    };
    let mut text = problem.message_for(status.database).to_owned();
    if !status.missing.is_empty() {
        text = format!("{text} Missing: {}.", status.missing.join(", "));
    }
    if let Some(space) = status.space {
        text = format!(
            "{text} It needs about {} free and has {}.",
            gigabytes(space.needed),
            gigabytes(space.free)
        );
    }
    Why {
        fault: fault(problem, status.step),
        text,
    }
}

fn fault(problem: JobProblem, step: JobStep) -> Fault {
    match problem {
        JobProblem::BackupDamaged
        | JobProblem::BackupKey
        | JobProblem::OlderPostgres
        | JobProblem::MissingDatabaseExtensions
        | JobProblem::ExtensionsNotAllowed
        | JobProblem::RestoreIncomplete => Fault::Backup,
        JobProblem::DiskSpace => Fault::Space,
        // Nothing of the backup was given to the program yet, so it is the server's own trouble.
        JobProblem::RestoreFailed if step == JobStep::ReadingBackup => Fault::Other,
        JobProblem::RestoreFailed => Fault::Unsure,
        _ => Fault::Other,
    }
}

fn gigabytes(bytes: u64) -> String {
    let tenths = bytes.div_ceil(100_000_000);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// "1284310 rows" as "1,284,310 rows".
fn grouped(counted: &str) -> String {
    let (digits, rest) = counted.split_at(counted.find(' ').unwrap_or(counted.len()));
    let mut text = String::new();
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text + rest
}

pub(super) enum End {
    /// Without a status, only the names of the databases say it.
    Done(Option<Box<JobStatus>>),
    Failed(Why),
    Stopped(String),
}

/// Saves how a step ended, once. When it did not work, the restore is what it was before.
async fn settle(seen: &BackupRestore, end: End) -> laravel::Result<bool> {
    let settled = db::transaction(async |_| {
        // A test can put the next one in line, and that holds the server and the site.
        if let Some(site_id) = seen.site_id {
            backups::lock_sites(&[site_id]).await?;
        }
        let current = BackupRestore::query()
            .filter(BackupRestore::id.eq(seen.id))
            .lock_for_update()
            .first()
            .await?;
        // A failed start is seen as queued, and saved as restoring by then.
        let begun = |status| match status {
            RestoreStatus::Queued => RestoreStatus::Restoring,
            status => status,
        };
        // Who saw no job cannot say how the one of now ended.
        let same = |restore: &BackupRestore| {
            begun(restore.status) == begun(seen.status)
                && restore.job_id == seen.job_id
                && restore.switch_asked_at == seen.switch_asked_at
        };
        let Some(restore) = current.filter(same) else {
            return Ok(false);
        };
        if restore.purpose.is_test() {
            Box::pin(restore_tests::ended(restore, &end)).await?;
            return Ok(true);
        }
        record(&restore, &end).await?;
        match end {
            End::Done(status) => done(restore, status.as_deref()).await?,
            End::Failed(why) => undone(restore, RestoreStatus::Failed, why.text).await?,
            End::Stopped(reason) => undone(restore, RestoreStatus::Stopped, reason).await?,
        }
        Ok(true)
    })
    .await?;
    if settled && RestoreStatus::SWITCHES.contains(&seen.status) {
        site_data::forget_database(seen.site_id).await?;
    }
    Ok(settled)
}

async fn done(mut restore: BackupRestore, job: Option<&JobStatus>) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let name = restore.restored_name.clone();
    match restore.status {
        RestoreStatus::Queued | RestoreStatus::Restoring => {
            let made = job.map(|job| job.restored.unwrap_or_default());
            let text = match made {
                Some(made) => format!(
                    "All data is in {name}: {} and {}.",
                    counted(made.tables.into(), "table"),
                    grouped(&counted(made.rows, "row")),
                ),
                None => format!(
                    "All data is in {name}. The server has lost the numbers of tables and rows, so look at the data \
                     before you switch."
                ),
            };
            let mut log = with(&restore, line(LineTone::Good, text));
            // A small database is done before the panel asks for the first time.
            if log.len() == 1 {
                let mut whole = step("Reading the data into a new database", Some(RestoreStep::Read));
                whole.at = restore.sent_at.unwrap_or(whole.at);
                log.insert(0, whole);
            }
            update!(restore {
                bytes: job.and_then(|job| i64::try_from(job.bytes).ok()),
                tables: made.and_then(|made| i32::try_from(made.tables).ok()),
                rows: made.and_then(|made| i64::try_from(made.rows).ok()),
                restored_bytes: made.and_then(|made| i64::try_from(made.bytes).ok()),
                seconds: job.and_then(seconds),
                ready_at: Some(now),
                copy_job: restore.job_id,
                log: Json(log),
            })
            .await?;
            restore_tests::restored(&restore).await?;
            begin(&mut restore, RestoreStatus::Ready).await
        }
        RestoreStatus::Switching => {
            let kept = restore.kept_name.clone().unwrap_or_default();
            let text = format!("The site uses the restored database. Its own one is kept as {kept}.");
            // The server does it seconds after that, however late the panel hears of it.
            let switched = restore.sent_at.unwrap_or(now);
            update!(restore {
                switched_at: Some(switched),
                copy_job: restore.job_id,
                log: Json(with(&restore, line(LineTone::Good, text))),
            })
            .await?;
            begin(&mut restore, RestoreStatus::Live).await
        }
        RestoreStatus::Returning => {
            let text = format!("The site uses its own database again. The restored one is {name}.");
            let from = away_from(&restore).await?;
            update!(restore {
                kept_name: None::<String>,
                switched_at: None::<Timestamp>,
                copy_job: restore.job_id,
                away_from: from,
                // As with the switch, so a deploy that ran before the panel heard of it counts.
                away_until: Some(restore.sent_at.unwrap_or(now)),
                log: Json(with(&restore, line(LineTone::Good, text))),
            })
            .await?;
            begin(&mut restore, RestoreStatus::Ready).await
        }
        _ => {
            update!(restore { finished_at: Some(now) }).await?;
            begin(&mut restore, RestoreStatus::Removed).await
        }
    }
}

/// How long the server worked, by its own clock.
pub(super) fn seconds(job: &JobStatus) -> Option<i32> {
    let finished = job.finished_at?;
    i32::try_from(finished.saturating_sub(job.started_at)).ok()
}

async fn undone(mut restore: BackupRestore, how: RestoreStatus, reason: String) -> laravel::Result<()> {
    let log = with(&restore, line(LineTone::Bad, &reason));
    let next = match restore.status {
        RestoreStatus::Queued | RestoreStatus::Restoring => how,
        // Nobody knows whether there is a copy of this restore, so there is nothing to go back to.
        RestoreStatus::Removing if restore.job_unknown() => how,
        _ => restore.resting(),
    };
    let over = next == how;
    let kept = restore.kept_name.clone().filter(|_| next == RestoreStatus::Live);
    update!(restore {
        kept_name: kept,
        log: Json(log),
        finished_at: over.then(|| laravel::now().timestamp()),
    })
    .await?;
    begin(&mut restore, next).await?;
    update!(restore { error: Some(reason) }).await
}

/// How a step ended goes to the Diary beside who asked for it. A copy that is gone needs no line.
async fn record(restore: &BackupRestore, end: &End) -> laravel::Result<()> {
    let action = match restore.status {
        RestoreStatus::Queued | RestoreStatus::Restoring => "restore.finish",
        RestoreStatus::Switching => "restore.switched",
        RestoreStatus::Returning => "restore.returned",
        _ if matches!(end, End::Done(_)) => return Ok(()),
        _ => "restore.removed",
    };
    let (result, reason) = match end {
        End::Done(_) => ("succeeded", None),
        End::Failed(why) => ("failed", Some(&why.text)),
        End::Stopped(reason) => ("stopped", Some(reason)),
    };
    let mut meta = json!({ "backup_at": restore.backup_at });
    if let Some(reason) = reason {
        meta["reason"] = Value::from(reason.as_str());
    }
    create!(AuditLog {
        team_id: restore.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action,
        target: &restore.domain,
        result,
        meta: Some(meta),
    })
    .await?;
    Ok(())
}

/// A deploy waits while the site's database changes its name, which takes seconds. Returns whether that
/// is over.
pub async fn wait_for_switch(site: &Site) -> laravel::Result<bool> {
    let until = laravel::now().plus(WAIT_MINUTES.minutes());
    while switching(site).await? {
        if laravel::now() >= until {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    Ok(true)
}
