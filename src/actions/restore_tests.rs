//! The weekly test of a site's backups: the newest one is restored into a database that the server
//! removes again. The work is that of a restore, see [`restores`]. This decides when it runs, what
//! goes first, and what its end says about the backup. See `docs/decisions/0025-backups.md`.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::{Value, json};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobAnswer, JobProblem, JobState};

use super::restores::{End, Fault, Why, seconds};
use super::status_report::array;
use super::{backup_plans, backups, recovery, restore_leftovers, restores};
use crate::jobs::MoveRestore;
use crate::models::{
    ActorType, AuditLog, Backup, BackupEvery, BackupPlan, BackupRestore, BackupStatus, Deployment, DeploymentStatus,
    ProgramState, RestorePurpose, RestoreStatus, Server, ServerDatabase, SetupStatus, Site, SiteBuild, SitePhpChange,
    SiteRedisChange, StopCause, User, newest_of,
};
use crate::notifications::{FailedBackups, notify, restore_tests_failed, restore_tests_passed};
use crate::services::jobs;
use crate::services::remote::Remote;

/// A test that has not begun so long after its time does not begin at all: the night is over.
const START_WITHIN_HOURS: i64 = 4;

/// One that made way has that long again, each time. This long after it was put in line it is over all the same:
/// the next night has a test of its own.
const MAKES_WAY_FOR_HOURS: i64 = 24;

/// A restore so shortly before the weekly test counts as that test.
const COUNTS_FOR_DAYS: i64 = 3;

/// Sites of one team share a message, as for failed backups.
const TOLD_EVERY_MINUTES: i64 = 60;

/// Every minute: puts the tests that are due in line.
pub async fn start_due() -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let due = BackupPlan::query()
        .filter(BackupPlan::site_id.is_in(Server::database_site_ids()))
        .filter(BackupPlan::site_id.is_in(Site::work_ids()))
        .filter(BackupPlan::every.ne(BackupEvery::Off))
        // A plan from before there were tests has no time yet.
        .filter(BackupPlan::next_test_at.is_null() | BackupPlan::next_test_at.le(now))
        .order_by(BackupPlan::id)
        .pluck(BackupPlan::site_id)
        .await?;
    for site_id in due {
        if let Err(error) = Box::pin(start_one(site_id)).await {
            tracing::error!(site_id, %error, "could not start a weekly restore test");
        }
    }
    Ok(())
}

/// The locks make a second scheduler wait, and then find that the next test is in the future.
async fn start_one(site_id: u64) -> laravel::Result<()> {
    db::transaction(async |_| {
        let Some(site) = locked(site_id).await? else {
            return Ok(());
        };
        let Some(mut plan) = plan_of(site.id).await?.filter(|plan| plan.every != BackupEvery::Off) else {
            return Ok(());
        };
        let now = laravel::now();
        let next = match plan.next_test_at {
            None => BackupPlan::next_test(&plan.time_zone, site.public_id, now.timestamp())?,
            Some(due) if due > now.timestamp() => return Ok(()),
            // Someone's own test counts for this one, but only once it passed.
            Some(_) if open(&site).await? => return Ok(()),
            Some(due) => {
                let in_time = due > now.minus(START_WITHIN_HOURS.hours()).timestamp();
                match testable(&site).await?.filter(|_| in_time) {
                    Some(backup) => {
                        enqueue(&site, &backup, "The schedule", RestorePurpose::WeeklyTest, Some(due)).await?;
                        next_week(&plan, &site)?
                    }
                    None => BackupPlan::next_test_night(&plan.time_zone, site.public_id, now.timestamp())?,
                }
            }
        };
        update!(plan {
            next_test_at: Some(next)
        })
        .await
    })
    .await
}

/// Puts the test of a first copy in line as soon as that copy is good: a copy that nobody opened may be
/// worth nothing. Call it with the site and the backup locked. When the server cannot read it, the weekly
/// one stays as it is. While another copy of the site is tested, it follows with [`first_is_next`].
pub(super) async fn after_first(site: &Site, backup: &Backup) -> laravel::Result<()> {
    let Some(mut plan) = plan_of(site.id).await?.filter(|plan| plan.every != BackupEvery::Off) else {
        return Ok(());
    };
    // It was on its way when the schedule went elsewhere. The first one there follows.
    if !backup_plans::counts_for(backup, site, plan.storage_connection_id) {
        return Ok(());
    }
    let server = Box::pin(Server::find_or_fail(backups::database_server(site))).await?;
    if open(site).await? || refused(&server, backup).await?.is_some() {
        return Ok(());
    }
    let now = laravel::now().timestamp();
    enqueue(site, backup, "The schedule", RestorePurpose::WeeklyTest, Some(now)).await?;
    let next = next_week(&plan, site)?;
    update!(plan {
        next_test_at: Some(next)
    })
    .await
}

/// The first copy was made while an older one was tested, and a site has one test at a time. Now it has its
/// turn, once. Call it with the plan of the site locked: the end of that copy locks it too, so one of the
/// two sees the other.
async fn first_is_next(test: &BackupRestore) -> laravel::Result<()> {
    let first = newest_of(Backup::known(), Backup::site_id, test.site_id.unwrap_or_default())
        .filter(Backup::first.eq(true) & Backup::status.eq(BackupStatus::Succeeded))
        .filter(Backup::restore_tested_at.is_null())
        .lock_for_update()
        .first()
        .await?;
    let Some(first) = first else {
        return Ok(());
    };
    // Also a test whose names only a newer panel knows.
    let had_its_turn = BackupRestore::query()
        .filter(BackupRestore::backup_id.eq(first.id) & BackupRestore::purpose.ne(RestorePurpose::Keep))
        .exists()
        .await?;
    if !had_its_turn
        && let Some(site) = Site::query().find(test.site_id.unwrap_or_default()).await?
        && !site.removing()
    {
        Box::pin(after_first(&site, &first)).await?;
    }
    Ok(())
}

/// Whether this is a test of a first copy.
pub(super) async fn of_first(test: &BackupRestore) -> laravel::Result<bool> {
    Backup::known()
        .filter(Backup::id.eq(test.backup_id.unwrap_or_default()) & Backup::first.eq(true))
        .exists()
        .await
}

/// The tests that are not over and that a first copy needs, oldest first, and whether their server has them:
/// its own, or that of an older copy of the same site, which has one test at a time. See [`first_is_next`].
async fn for_first_copies(server_id: Option<u64>, id: Option<u64>) -> laravel::Result<Vec<(i64, bool)>> {
    let server = server_id.map(i64::try_from).transpose()?;
    let id = id.map(i64::try_from).transpose()?;
    db::query!(
        "SELECT test.id, test.job_id IS NOT NULL FROM backup_restores test
         WHERE test.finished_at IS NULL AND test.purpose <> 'keep'
            AND ({server}::bigint IS NULL OR test.server_id = {server}) AND ({id}::bigint IS NULL OR test.id = {id})
            AND (test.purpose = 'weekly_test' AND EXISTS (
                    SELECT FROM backups WHERE id = test.backup_id AND first AND kind = 'database' AND status = 'succeeded'
                )
                OR EXISTS (
                    SELECT FROM backups copy JOIN backup_plans plans ON plans.site_id = copy.site_id AND plans.every <> 'off'
                    WHERE copy.site_id = test.site_id AND copy.first AND copy.kind = 'database' AND copy.status = 'succeeded'
                        AND copy.restore_tested_at IS NULL AND NOT EXISTS (
                            SELECT FROM backup_restores own WHERE own.backup_id = copy.id AND own.purpose <> 'keep'
                        )
                ))
         ORDER BY test.id"
    )
    .select_as()
    .await
}

/// A test on a site with an unfinished unfamiliar restore cannot take a turn or keep other sites waiting. Neither can
/// one that has not begun behind an unfamiliar build, Redis or PHP change.
async fn next_test(server_id: u64) -> laravel::Result<Option<(i64, bool)>> {
    let tests = for_first_copies(Some(server_id), None).await?;
    if tests.is_empty() {
        return Ok(None);
    }
    let ids = array(tests.iter().map(|(id, _)| id));
    let held = BackupRestore::unknown()
        .filter(BackupRestore::site_id.is_not_null())
        .select_column(BackupRestore::site_id);
    restores::for_work()
        .filter(BackupRestore::site_id.is_not_in(held))
        .filter(not_waiting_for_change())
        .filter(BackupRestore::job_id.is_not_null() | BackupRestore::site_id.is_not_in(SiteBuild::abandoned_sites()))
        .filter(db::raw!("backup_restores.id = ANY({ids}::bigint[])"))
        .filter(BackupRestore::finished_at.is_null())
        .order_by(BackupRestore::id)
        .select_column(BackupRestore::id)
        .add_select([db::raw!("job_id IS NOT NULL")])
        .first()
        .await
}

/// Starts the oldest test that a first copy on this server needs. Returns whether there is one, also when
/// it runs already.
pub(super) async fn go_on(server_id: u64) -> laravel::Result<bool> {
    let Some((id, sent)) = next_test(server_id).await? else {
        return Ok(false);
    };
    if !sent {
        let restore_id = u64::try_from(id)?;
        MoveRestore { restore_id }.dispatch().await?;
    }
    Ok(true)
}

/// Whether a test that a first copy needs waits or runs on this server.
pub(super) async fn first_waits(server_id: u64) -> laravel::Result<bool> {
    Ok(next_test(server_id).await?.is_some())
}

/// How many tests that first copies need run now.
pub(super) async fn first_at_work() -> laravel::Result<u64> {
    let tests = for_first_copies(None, None).await?;
    Ok(tests.iter().filter(|(_, sent)| *sent).count() as u64)
}

/// Whether somebody may be looking at this test: they pressed the button, or a first copy needs it.
pub(super) async fn watched(test: &BackupRestore) -> laravel::Result<bool> {
    if test.purpose != RestorePurpose::WeeklyTest {
        return Ok(true);
    }
    let first = !for_first_copies(None, Some(test.id)).await?.is_empty();
    Ok(first && backups::few_at_work().await?)
}

/// Lets the server go on with the next first copy when a test is over.
pub async fn after_job(id: u64) -> laravel::Result<()> {
    let test = restores::for_work()
        .find(id)
        .await?
        .filter(|test| test.purpose.is_test() && test.finished_at.is_some());
    match test.and_then(|test| test.server_id) {
        Some(server_id) => Box::pin(backups::go_on(server_id)).await,
        None => Ok(()),
    }
}

/// Tests the site's newest backup now, also when the site has no schedule.
pub async fn start_now(user: &User, site: &Site) -> laravel::Result<()> {
    let restore = db::transaction(async |_| {
        let site = locked(site.id).await?.or_abort(404)?;
        let Some(backup) = newest(&site).await? else {
            invalid!(test => "There is no complete backup to test yet.");
        };
        if site.setup_status != SetupStatus::Ok || !site.databases().exists().await? {
            invalid!(test => "Finish the site setup first.");
        }
        let server = Box::pin(Server::find_or_fail(backups::database_server(&site))).await?;
        if !server.known() {
            invalid!(test => Server::UNKNOWN);
        }
        if !server.on_agent() {
            invalid!(test => backup_plans::needs_agent(&[server.name]));
        }
        if let Some(reason) = refused(&server, &backup).await? {
            invalid!(test => reason);
        }
        if open(&site).await? {
            invalid!(test => "A test of this site is already waiting or running.");
        }
        let restore = enqueue(&site, &backup, &user.name, RestorePurpose::TestNow, None).await?;
        let meta = json!({ "backup_at": restore.backup_at });
        AuditLog::for_team(
            user,
            site.team_id,
            "restore.test",
            &site.domain,
            "succeeded",
            Some(meta),
        )
        .await?;
        Ok(restore)
    })
    .await?;
    super::restores::dispatch(restore.id).await;
    Ok(())
}

async fn locked(site_id: u64) -> laravel::Result<Option<Site>> {
    let site = backups::lock_for_backup(&[site_id]).await?.pop();
    Ok(site.filter(|site| !site.removing()))
}

async fn plan_of(site_id: u64) -> laravel::Result<Option<BackupPlan>> {
    BackupPlan::query()
        .filter(BackupPlan::site_id.eq(site_id))
        .lock_for_update()
        .first()
        .await
}

/// Whether a test of this site waits or runs.
pub(super) async fn open(site: &Site) -> laravel::Result<bool> {
    BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.ne(RestorePurpose::Keep) | !BackupRestore::known_names())
        .exists()
        .await
}

/// The newest complete backup, locked so its file is not deleted while a test gets in line.
async fn newest(site: &Site) -> laravel::Result<Option<Backup>> {
    Backup::known()
        .filter(Backup::site_id.eq(site.id) & Backup::status.eq(BackupStatus::Succeeded))
        .filter(Backup::storage_connection_id.is_not_null())
        .filter(Backup::database_kind.eq(&site.database_kind))
        .order_by(Backup::started_at.desc())
        .order_by(Backup::id.desc())
        .lock_for_update()
        .first()
        .await
}

/// The newest backup, unless the server cannot read it.
async fn testable(site: &Site) -> laravel::Result<Option<Backup>> {
    let Some(backup) = newest(site).await? else {
        return Ok(None);
    };
    let server = Box::pin(Server::find_or_fail(backups::database_server(site))).await?;
    Ok(refused(&server, &backup).await?.is_none().then_some(backup))
}

/// Why this server cannot test a backup: MySQL and MariaDB do not read a dump of a newer version.
pub async fn refused(server: &Server, backup: &Backup) -> laravel::Result<Option<String>> {
    if !server.known() {
        return Ok(Some(Server::UNKNOWN.to_owned()));
    }
    let kind = backup.program();
    if kind == DatabaseKind::Postgresql {
        return Ok(None);
    }
    let here = ServerDatabase::on(server.id).await?;
    if here.as_ref().is_some_and(|row| row.state == ProgramState::Unknown) {
        return Ok(Some(ProgramState::UPDATE.to_owned()));
    }
    let older = here.is_some_and(|here| backup.newer_than(Some(&here.version)));
    Ok(older.then(|| JobProblem::OlderPostgres.message_for(kind).to_owned()))
}

async fn enqueue(
    site: &Site,
    backup: &Backup,
    actor: &str,
    purpose: RestorePurpose,
    planned_at: Option<Timestamp>,
) -> laravel::Result<BackupRestore> {
    create!(BackupRestore {
        team_id: site.team_id,
        backup_id: Some(backup.id),
        site_id: Some(site.id),
        server_id: Some(backups::database_server(site)),
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        actor,
        purpose,
        planned_at,
        status: RestoreStatus::Queued,
        backup_at: backup.started_at.unwrap_or(backup.created_at),
        backup_bytes: backup.bytes.unwrap_or_default(),
        // The server gives it a name of its own, and removes it.
        restored_name: "",
    })
    .await
}

fn next_week(plan: &BackupPlan, site: &Site) -> laravel::Result<Timestamp> {
    let after = laravel::now().plus(COUNTS_FOR_DAYS.days()).timestamp();
    BackupPlan::next_test(&plan.time_zone, site.public_id, after)
}

/// A test that waited until the night was over. Its second try belongs to a night that began in time.
pub(super) fn too_late(restore: &BackupRestore) -> bool {
    let ago = |hours: i64| laravel::now().minus(hours.hours()).timestamp();
    let waits_since = restore.made_way_at.or(restore.planned_at).unwrap_or(restore.created_at);
    restore.purpose.is_test()
        && restore.job_id.is_none()
        && (restore.attempt == 1 && waits_since <= ago(START_WITHIN_HOURS)
            || restore.made_way_at.is_some() && restore.created_at <= ago(MAKES_WAY_FOR_HOURS))
}

/// Why a test that is [`too_late`] did not run.
pub(super) fn never_started(restore: &BackupRestore) -> Why {
    if restore.made_way_at.is_some() {
        return "It made way for other work on the server, and could not start again in time."
            .to_owned()
            .into();
    }
    format!("It could not start within {START_WITHIN_HOURS} hours. The server was busy, or Sokmo's queue was stopped.")
        .into()
}

/// A restore waiting for a newer panel to finish a Redis or PHP change cannot take another site's turn.
fn not_waiting_for_change() -> db::Condition {
    BackupRestore::job_id.is_not_null()
        | BackupRestore::site_id.is_null()
        | (BackupRestore::site_id.is_not_in(SiteRedisChange::deferred_sites())
            & BackupRestore::site_id.is_not_in(SitePhpChange::deferred_sites()))
}

/// Whether something on this server goes before a test: a restore that a person asked for, a backup
/// whose time has come, a deploy, a change or removal of a PHP version, the installation of a database
/// program, or a site that is being set up.
///
/// A build goes before it only on the server that builds. Elsewhere the deploy of that site has not begun, and
/// it stops the test when it does. Of one with an unknown status nobody knows that.
///
/// First copies of other sites do not go before a test that one needs: each is opened soon after it was sent.
/// The removal of a copy that waits for a newer agent does not go first either: that can take days.
pub(super) async fn in_the_way(server_id: u64, test: &BackupRestore) -> laravel::Result<bool> {
    let works_since = restores::ago(restores::WORKS_AT_MOST_HOURS.hours());
    let waiting = restores::for_work()
        .filter(BackupRestore::server_id.eq(server_id) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.eq(RestorePurpose::Keep))
        .filter(not_waiting_for_change())
        .filter(db::raw!(
            "status NOT IN ('ready', 'live', 'recovered')
             AND NOT (status IN ('removing', 'discarding') AND job_id IS NULL AND waits_for_agent)
             AND (job_id IS NULL OR (sent_at > {works_since} AND unsure_since IS NULL))"
        ));
    if waiting.exists().await? {
        return Ok(true);
    }
    // Without a site when it was removed.
    let site = test.site_id.map(i64::try_from).transpose()?;
    let needed = !for_first_copies(None, Some(test.id)).await?.is_empty();
    let now = laravel::now().timestamp();
    let copies = Backup::for_work()
        .filter(Backup::server_id.eq(server_id) & Backup::status.eq(BackupStatus::Queued))
        .filter(Backup::start_after.is_null() | Backup::start_after.le(now))
        .filter(db::raw!("NOT (first AND {needed})"))
        .filter(Backup::not_held());
    if copies.exists().await? {
        return Ok(true);
    }
    let program = Backup::query()
        .filter(Backup::id.eq(test.backup_id.unwrap_or_default()))
        .select_column(Backup::database_kind);
    let installing = ServerDatabase::state.eq(ProgramState::Installing);
    let unknown = !ServerDatabase::known_state() & ServerDatabase::kind.is_in(program);
    if ServerDatabase::query()
        .filter(ServerDatabase::server_id.eq(server_id) & (installing | unknown))
        .exists()
        .await?
    {
        return Ok(true);
    }
    let build = SiteBuild::open().filter(SiteBuild::deployment_id.eq(Deployment::id));
    let startable = Server::setup_sites()
        .filter(Site::setup_status.is_in(SetupStatus::KNOWN))
        .select_column(Site::id);
    let deploy = Deployment::query()
        .filter(Deployment::site_id.eq(Site::id) & Deployment::active())
        .filter(
            !(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running])
                & db::exists(build.clone().filter(SiteBuild::server_id.ne(server_id)))),
        )
        // A deploy waiting for a newer panel holds only its own site. A build here still uses the disk.
        .filter(
            Deployment::status.ne(DeploymentStatus::Queued)
                | Deployment::claimed_at.is_not_null()
                | Deployment::claim_id.is_not_null()
                | db::raw!("deployments.site_id = {site}::bigint")
                | ((Deployment::site_id.is_in(startable) | db::exists(build))
                    & Deployment::site_id.is_not_in(SiteRedisChange::deferred_sites())
                    & Deployment::site_id.is_not_in(SitePhpChange::deferred_sites())),
        )
        .filter(
            db::raw!("deployments.site_id = {site}::bigint")
                | Deployment::id.is_not_in(SiteBuild::abandoned().select_column(SiteBuild::deployment_id)),
        );
    // A setup with an unknown status may never end here, and the other sites do not wait for it that long.
    let setups_since = restores::ago(recovery::SETUP_LOST_AFTER_MINUTES.minutes());
    let other_work = db::raw!(
        "(setup_status = 'running' OR (
            setup_status NOT IN ('pending', 'ok', 'failed') AND setup_started_at >= {setups_since}
        ))"
    );
    let here = Site::server_id.eq(server_id) | Site::database_server_id.eq(server_id);
    let redis = Site::id.is_in(SiteRedisChange::holding_server().select_column(SiteRedisChange::site_id));
    // A change here also makes room on the site's database server. A removal elsewhere does neither.
    let current = SitePhpChange::server_id.is_null() | SitePhpChange::server_id.eq(Site::server_id);
    let php = SitePhpChange::query()
        .filter(SitePhpChange::site_id.eq(Site::id) & SitePhpChange::holding_server())
        .filter(SitePhpChange::server_id.eq(server_id) | (current & here.clone()));
    Site::for_work()
        .filter((here & (db::exists(deploy) | other_work | redis)) | db::exists(php))
        .exists()
        .await
}

pub(super) async fn make_way_for_restore(
    remote: &dyn Remote,
    server_id: u64,
    restore: &BackupRestore,
) -> laravel::Result<()> {
    if BackupRestore::query()
        .filter(BackupRestore::id.eq(restore.id) & not_waiting_for_change())
        .exists()
        .await?
    {
        make_way(remote, &[server_id]).await?;
    }
    Ok(())
}

/// Stops the tests on these servers for something that goes first. They wait, and run again. One that cannot be
/// stopped does not keep the others, and the first trouble is returned.
pub async fn make_way(remote: &dyn Remote, server_ids: &[u64]) -> laravel::Result<()> {
    let running = restores::for_work()
        .filter(BackupRestore::server_id.is_in(server_ids) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.ne(RestorePurpose::Keep) & BackupRestore::job_id.is_not_null())
        .get()
        .await?;
    let mut trouble = None;
    for test in running {
        if let Err(error) = Box::pin(stop_for_another(remote, &test)).await {
            tracing::warn!(restore_id = test.id, %error, "could not stop a restore test that makes way");
            trouble.get_or_insert(error);
        }
    }
    trouble.map_or(Ok(()), Err)
}

async fn stop_for_another(remote: &dyn Remote, test: &BackupRestore) -> laravel::Result<()> {
    let (Some(server_id), Some(job)) = (test.server_id, test.job_id) else {
        return Ok(());
    };
    stops(test.id, job, StopCause::Deploy).await?;
    let server = Server::find_or_fail(server_id).await?;
    let ssh = remote.connect(&server).await?;
    let answer = jobs::stop(&ssh, &job.to_string()).await?;
    // One that is already over there keeps its result, also when only a newer agent knows what it means.
    let over = match &answer {
        JobAnswer::Job(status) => match status.state {
            JobState::Succeeded | JobState::Failed => true,
            JobState::Unknown => status.finished_at.is_some(),
            _ => false,
        },
        _ => false,
    };
    if !over {
        // Its record is gone, and what it made may not be.
        if matches!(answer, JobAnswer::Unknown) {
            restore_leftovers::note(test).await?;
        }
        let makes_way = with_job(test.id, job).filter(BackupRestore::stopping.eq(StopCause::Deploy));
        back_in_line(makes_way, test.attempt, Some(laravel::now().timestamp())).await?;
    }
    Ok(())
}

/// Saves who stops the job of a test, before the server is asked. The answer can get lost, and the worker that
/// follows the test can hear of its end first: [`ended`] goes by this. A person's stop is final, so nothing
/// takes it back.
pub(super) async fn stops(id: u64, job: Uuid, cause: StopCause) -> laravel::Result<()> {
    let test = with_job(id, job).filter(BackupRestore::purpose.ne(RestorePurpose::Keep));
    let test = match cause {
        StopCause::Deploy => test.filter(BackupRestore::stopping.is_null()),
        StopCause::Person => test,
    };
    update!(test { stopping: Some(cause) }).await?;
    Ok(())
}

/// This test, unless it is over or its job is another one by now.
fn with_job(id: u64, job: Uuid) -> db::Builder<BackupRestore> {
    restores::for_work()
        .filter(BackupRestore::id.eq(id) & BackupRestore::job_id.eq(Some(job)) & BackupRestore::finished_at.is_null())
}

/// [`make_way`] for a deploy or the setup of a site, on the server of its files and that of its
/// database. It goes on when a test cannot be stopped.
pub async fn make_way_for(remote: &dyn Remote, site: &Site) {
    let servers = [site.server_id, backups::database_server(site)];
    if let Err(error) = Box::pin(make_way(remote, &servers)).await {
        tracing::warn!(site_id = site.id, %error, "could not stop a restore test for a site");
    }
}

/// Puts a test back in line that the server did not take, unless its job is another one by now. When a person
/// stopped it meanwhile, it is over.
pub(super) async fn wait_again(id: u64, job: Uuid, attempt: i16) -> laravel::Result<()> {
    let Some(seen) = with_job(id, job).first().await? else {
        return Ok(());
    };
    db::transaction(async |_| {
        // The end of a test can put the next one in line, and that holds the server and the site.
        if let Some(site_id) = seen.site_id {
            backups::lock_for_backup(&[site_id]).await?;
        }
        let Some(test) = with_job(id, job).lock_for_update().first().await? else {
            return Ok(());
        };
        if test.stopping == Some(StopCause::Person) {
            return Box::pin(ended(test, &stopped_by_a_person())).await;
        }
        back_in_line(with_job(id, job), attempt, test.made_way_at).await
    })
    .await
}

fn stopped_by_a_person() -> End {
    End::Stopped("It was stopped. Nothing was changed.".to_owned())
}

async fn back_in_line(
    test: db::Builder<BackupRestore>,
    attempt: i16,
    made_way_at: Option<Timestamp>,
) -> laravel::Result<()> {
    update!(test {
        status: RestoreStatus::Queued,
        attempt,
        made_way_at,
        job_id: None::<Uuid>,
        stopping: None::<StopCause>,
        claimed_at: None::<Timestamp>,
        sent_at: None::<Timestamp>,
        bytes: None::<i64>,
        error: None::<String>,
        log: Json(Vec::new()),
    })
    .await?;
    Ok(())
}

/// Saves how a test ended, and when the next one runs. Call it with the test locked.
pub(super) async fn ended(mut test: BackupRestore, end: &End) -> laravel::Result<()> {
    let mut stopped = None;
    if let (
        End::Failed(Why {
            fault: Fault::Unsure, ..
        }),
        1,
        Some(job),
    ) = (end, test.attempt, test.job_id)
    {
        if test.stopping != Some(StopCause::Person) {
            return back_in_line(with_job(test.id, job), 2, test.made_way_at).await;
        }
        stopped = Some(stopped_by_a_person());
    }
    let end = stopped.as_ref().unwrap_or(end);
    if let (End::Stopped(_), Some(StopCause::Deploy), Some(job)) = (end, test.stopping, test.job_id) {
        let now = laravel::now().timestamp();
        return back_in_line(with_job(test.id, job), test.attempt, Some(now)).await;
    }
    let log = match end {
        End::Failed(why) if why.help.is_some() => vec![why.line()],
        _ => Vec::new(),
    };
    let (status, reason) = match end {
        End::Done(_) => (RestoreStatus::Passed, None),
        End::Stopped(reason) => (RestoreStatus::Stopped, Some(reason.as_str())),
        End::Failed(why) => {
            let status = match why.fault {
                Fault::Backup | Fault::Unsure => RestoreStatus::Failed,
                Fault::Space => RestoreStatus::Skipped,
                Fault::Other | Fault::Missing => RestoreStatus::NotRun,
            };
            (status, Some(why.text.as_str()))
        }
    };
    let now = laravel::now().timestamp();
    update!(test {
        status,
        error: reason,
        claimed_at: None::<Timestamp>,
        finished_at: Some(now),
        log: Json(log),
    })
    .await?;
    if let End::Done(Some(job)) = end {
        let made = job.restored.unwrap_or_default();
        update!(test {
            bytes: i64::try_from(job.bytes).ok(),
            tables: i32::try_from(made.tables).ok(),
            rows: i64::try_from(made.rows).ok(),
            restored_bytes: i64::try_from(made.bytes).ok(),
            seconds: seconds(job),
            ready_at: Some(now),
        })
        .await?;
        restored(&test).await?;
    } else {
        did_not_pass(&test).await?;
    }
    Box::pin(first_is_next(&test)).await?;
    record(&test).await
}

/// A backup was restored with every table, by a test or by a person. When it is the newest one, it is
/// this week's test.
pub(super) async fn restored(restore: &BackupRestore) -> laravel::Result<()> {
    if let Some(site_id) = restore.site_id
        && opens(site_id, Some(restore.id), None).await?
        && let Some(site) = Site::query().find(site_id).await?
        && let Some(mut plan) = plan_of(site_id).await?
    {
        let next = match plan.every {
            BackupEvery::Off => None,
            _ => Some(next_week(&plan, &site)?),
        };
        update!(plan {
            next_test_at: next,
            test_failing_since: None::<Timestamp>,
        })
        .await?;
    }
    if let Some(backup_id) = restore.backup_id {
        update!(Backup::known().filter(Backup::id.eq(backup_id)) {
            restore_tested_at: Some(laravel::now().timestamp())
        })
        .await?;
    }
    Ok(())
}

/// Whether a restore says that the copies of a site open: this `one`, or any that was ready `since` then. A
/// test does, and so does a person's restore of what was the newest copy. An older copy that opens says
/// nothing about a newer one that did not. The plan and the page both go by this.
async fn opens(site_id: u64, one: Option<u64>, since: Option<Timestamp>) -> laravel::Result<bool> {
    let site = i64::try_from(site_id)?;
    let one = one.map(i64::try_from).transpose()?;
    let found = db::query!(
        "SELECT EXISTS (
            SELECT FROM backup_restores restore WHERE site_id = {site} AND ready_at IS NOT NULL
                AND ({one}::bigint IS NULL OR id = {one}) AND ({since}::timestamptz IS NULL OR ready_at >= {since})
                AND (backup_id IS NULL OR EXISTS (
                    SELECT FROM backups WHERE id = restore.backup_id AND kind = 'database' AND status IN ('succeeded', 'expired')
                ))
                AND (purpose <> 'keep' OR NOT EXISTS (
                    SELECT FROM backups newer WHERE newer.site_id = restore.site_id AND newer.status = 'succeeded' AND newer.kind = 'database'
                        AND newer.started_at > restore.backup_at AND newer.finished_at < restore.created_at
                ))
        )"
    )
    .scalar::<bool>()
    .await?;
    Ok(found.unwrap_or_default())
}

/// Whether the copies open again after this test did not pass. While the schedule is on, its plan says so.
/// One that was turned off and on has forgotten, and the copy is not better for that. `passed` is the
/// newest restore of the site that had every table: only one by a person needs a closer look.
pub async fn settled(
    failed: &BackupRestore,
    plan: Option<&BackupPlan>,
    passed: Option<&BackupRestore>,
) -> laravel::Result<bool> {
    if plan.is_some_and(|plan| plan.every != BackupEvery::Off && plan.test_failing_since.is_some()) {
        return Ok(false);
    }
    match passed.filter(|restore| restore.ready_at >= failed.finished_at) {
        None => Ok(false),
        Some(restore) if restore.purpose.is_test() => Ok(true),
        Some(_) => opens(failed.site_id.unwrap_or_default(), None, failed.finished_at).await,
    }
}

/// The next night tells whether one backup was bad or all are, and whether a server is back. After
/// that it is weekly again: each test reads the whole backup from storage.
async fn did_not_pass(test: &BackupRestore) -> laravel::Result<()> {
    let Some(site) = Site::query().find(test.site_id.unwrap_or_default()).await? else {
        return Ok(());
    };
    let Some(mut plan) = plan_of(site.id).await?.filter(|plan| plan.every != BackupEvery::Off) else {
        return Ok(());
    };
    let now = laravel::now().timestamp();
    let first_failure = test.status == RestoreStatus::Failed && plan.test_failing_since.is_none();
    if first_failure {
        update!(plan {
            test_failing_since: Some(now)
        })
        .await?;
    }
    let not_run = test.status == RestoreStatus::NotRun && test.purpose == RestorePurpose::WeeklyTest;
    if first_failure || not_run {
        update!(plan {
            next_test_at: Some(BackupPlan::next_test_night(&plan.time_zone, site.public_id, now)?)
        })
        .await?;
    }
    Ok(())
}

/// The Diary has every test that a person asked for, and of the weekly ones only a bad backup: 400
/// sites would hide what people did.
async fn record(test: &BackupRestore) -> laravel::Result<()> {
    if test.purpose == RestorePurpose::WeeklyTest && test.status != RestoreStatus::Failed {
        return Ok(());
    }
    let mut meta = json!({ "backup_at": test.backup_at });
    if let Some(reason) = &test.error {
        meta["reason"] = Value::from(reason.as_str());
    }
    create!(AuditLog {
        team_id: test.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "restore.tested",
        target: &test.domain,
        result: match test.status {
            RestoreStatus::Passed => "succeeded",
            RestoreStatus::Failed => "failed",
            _ => "stopped",
        },
        meta: Some(meta),
    })
    .await?;
    Ok(())
}

/// Weekly tests that did not start yet go with their schedule, also one that a worker prepares: it looks
/// again before it sends the job. One that runs may finish.
pub(super) async fn stop_waiting(site_ids: &[u64]) -> laravel::Result<()> {
    let waiting = restores::for_work()
        .filter(BackupRestore::site_id.is_in(site_ids) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.eq(RestorePurpose::WeeklyTest))
        .filter(BackupRestore::job_id.is_null());
    update!(waiting {
        status: RestoreStatus::Stopped,
        error: Some(backup_plans::TURNED_OFF),
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    Ok(())
}

/// A site whose team must hear something about its tests.
#[derive(db::FromRow)]
struct News {
    plan_id: i64,
    team_id: i64,
    site_id: Uuid,
    name: String,
    domain: String,
    reason: Option<String>,
    backup_at: Option<Timestamp>,
    /// Else it passed again.
    failed: bool,
}

async fn news(team: Option<i64>) -> laravel::Result<Vec<News>> {
    db::query!(
        "SELECT plans.id AS plan_id, plans.team_id, sites.public_id AS site_id, sites.name, sites.domain,
            last.error AS reason, last.backup_at, plans.test_failing_since IS NOT NULL AS failed
         FROM backup_plans plans
         JOIN sites ON sites.id = plans.site_id AND sites.removing_at IS NULL
         LEFT JOIN LATERAL (
            -- See `newest_of`.
            SELECT error, backup_at FROM backup_restores
            WHERE site_id BETWEEN plans.site_id AND plans.site_id AND purpose <> 'keep' AND status = 'failed'
            ORDER BY site_id DESC, id DESC LIMIT 1
         ) last ON true
         WHERE plans.every <> 'off' AND ({team}::bigint IS NULL OR plans.team_id = {team})
            AND CASE WHEN plans.test_failing_since IS NOT NULL
                THEN plans.test_failed_told_at IS NULL OR plans.test_failed_told_at < plans.test_failing_since
                ELSE plans.test_failed_told_at IS NOT NULL AND (plans.test_recovered_told_at IS NULL
                    OR plans.test_recovered_told_at < plans.test_failed_told_at)
            END
         ORDER BY sites.domain, plans.id"
    )
    .select_as()
    .await
}

/// Every minute: tells teams once that a backup did not restore, and once that one does again.
pub async fn tell() -> laravel::Result<()> {
    let mut teams: Vec<i64> = news(None).await?.iter().map(|news| news.team_id).collect();
    teams.sort_unstable();
    teams.dedup();
    for team_id in teams {
        if let Err(error) = Box::pin(tell_team(team_id)).await {
            tracing::error!(team_id, %error, "could not tell a team about its restore tests");
        }
    }
    Ok(())
}

/// The messages and the note that they were sent are saved together, as for failed backups.
async fn tell_team(team_id: i64) -> laravel::Result<()> {
    db::transaction(async |_| {
        let team = u64::try_from(team_id)?;
        BackupPlan::query()
            .filter(BackupPlan::team_id.eq(team) & BackupPlan::every.ne(BackupEvery::Off))
            .order_by(BackupPlan::id)
            .lock_for_update()
            .pluck(BackupPlan::id)
            .await?;
        let (failed_at, recovered_at): (Option<Timestamp>, Option<Timestamp>) = db::query!(
            "SELECT max(test_failed_told_at), max(test_recovered_told_at) FROM backup_plans WHERE team_id = {team_id}"
        )
        .select_one_as()
        .await?
        .or_abort(404)?;
        let now = laravel::now().timestamp();
        let recently = laravel::now().minus(TOLD_EVERY_MINUTES.minutes()).timestamp();
        let may = |told: Option<Timestamp>| told.is_none_or(|at| at <= recently);
        let (failed, passed): (Vec<_>, Vec<_>) = news(Some(team_id)).await?.into_iter().partition(|news| news.failed);
        if !failed.is_empty() && may(failed_at) {
            let ids = array(failed.iter().map(|news| news.plan_id));
            db::query!("UPDATE backup_plans SET test_failed_told_at = {now} WHERE id = ANY({ids}::bigint[])")
                .update()
                .await?;
            Box::pin(notify(restore_tests_failed(team, &sites_of(&failed)))).await?;
        }
        if !passed.is_empty() && may(recovered_at) {
            let ids = array(passed.iter().map(|news| news.plan_id));
            db::query!("UPDATE backup_plans SET test_recovered_told_at = {now} WHERE id = ANY({ids}::bigint[])")
                .update()
                .await?;
            Box::pin(notify(restore_tests_passed(team, &sites_of(&passed)))).await?;
        }
        Ok(())
    })
    .await
}

fn sites_of(news: &[News]) -> Vec<FailedBackups> {
    news.iter()
        .map(|news| FailedBackups {
            site: news.site_id,
            name: news.name.clone(),
            domain: news.domain.clone(),
            reason: news.reason.clone(),
            last_good_at: news.backup_at,
        })
        .collect()
}
