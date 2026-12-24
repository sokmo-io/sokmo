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

use super::databases::no_backups;
use super::restores::{End, Fault, Why, seconds};
use super::status_report::array;
use super::{backup_plans, backups};
use crate::models::{
    ActorType, AuditLog, Backup, BackupEvery, BackupPlan, BackupRestore, BackupStatus, RestorePurpose, RestoreStatus,
    Server, ServerDatabase, SetupStatus, Site, User,
};
use crate::notifications::{FailedBackups, notify, restore_tests_failed, restore_tests_passed};
use crate::services::jobs;
use crate::services::remote::Remote;

/// A test that has not begun so long after its time does not begin at all: the night is over.
const START_WITHIN_HOURS: i64 = 4;

/// A restore so shortly before the weekly test counts as that test.
const COUNTS_FOR_DAYS: i64 = 3;

/// Sites of one team share a message, as for failed backups.
const TOLD_EVERY_MINUTES: i64 = 60;

/// Every minute: puts the tests that are due in line.
pub async fn start_due() -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let due = BackupPlan::query()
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
        let Some(site) = locked(site_id)
            .await?
            .filter(|site| no_backups(site, "tests").is_none())
        else {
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

/// Tests the site's newest backup now, also when the site has no schedule.
pub async fn start_now(user: &User, site: &Site) -> laravel::Result<()> {
    let restore = db::transaction(async |_| {
        let site = locked(site.id).await?.or_abort(404)?;
        if let Some(reason) = no_backups(&site, "restore tests") {
            invalid!(test => reason);
        }
        let Some(backup) = newest(&site).await? else {
            invalid!(test => "There is no complete backup to test yet.");
        };
        if site.setup_status != SetupStatus::Ok || !site.databases().exists().await? {
            invalid!(test => "Finish the site setup first.");
        }
        let server = Box::pin(Server::find_or_fail(backups::database_server(&site))).await?;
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
    let site = Site::query()
        .filter(Site::id.eq(site_id))
        .lock_for_update()
        .first()
        .await?;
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
async fn open(site: &Site) -> laravel::Result<bool> {
    BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.ne(RestorePurpose::Keep))
        .exists()
        .await
}

/// The newest complete backup, locked so its file is not deleted while a test gets in line.
async fn newest(site: &Site) -> laravel::Result<Option<Backup>> {
    Backup::query()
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

/// Why this server cannot test a backup: MySQL does not read a dump of a newer version.
pub async fn refused(server: &Server, backup: &Backup) -> laravel::Result<Option<String>> {
    if backup.program() != DatabaseKind::Mysql {
        return Ok(None);
    }
    let here = ServerDatabase::on(server.id).await?;
    let older = here.is_some_and(|here| backup.newer_than(Some(&here.version)));
    Ok(older.then(|| JobProblem::OlderPostgres.message_for(DatabaseKind::Mysql).to_owned()))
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
    restore.purpose.is_test()
        && restore.job_id.is_none()
        && restore.attempt == 1
        && restore.planned_at.unwrap_or(restore.created_at)
            <= laravel::now().minus(START_WITHIN_HOURS.hours()).timestamp()
}

pub(super) fn never_started() -> Why {
    format!("It could not start within {START_WITHIN_HOURS} hours. The server was busy, or Sokmo's queue was stopped.")
        .into()
}

/// Whether something on this server goes before a test: a restore that a person asked for, a backup
/// whose time has come, a deploy, a change or removal of a PHP version, or a site that is being set up.
pub(super) async fn in_the_way(server_id: u64) -> laravel::Result<bool> {
    let server = i64::try_from(server_id)?;
    let now = laravel::now().timestamp();
    let (found,): (bool,) = db::query!(
        "SELECT EXISTS (
                SELECT FROM backup_restores WHERE server_id = {server} AND finished_at IS NULL AND purpose = 'keep'
                    AND status NOT IN ('ready', 'live')
            ) OR EXISTS (
                SELECT FROM backups WHERE server_id = {server} AND status = 'queued'
                    AND (start_after IS NULL OR start_after <= {now})
            ) OR EXISTS (
                SELECT FROM sites WHERE (server_id = {server} OR database_server_id = {server})
                    AND (setup_status = 'running' OR EXISTS (
                        SELECT FROM deployments WHERE site_id = sites.id AND status IN ('queued', 'running')
                    ) OR EXISTS (
                        SELECT FROM site_php_changes WHERE site_id = sites.id
                            AND (state IN ('queued', 'running') OR leftover IN ('queued', 'removing'))
                    ))
            )"
    )
    .select_one_as()
    .await?
    .or_abort(500)?;
    Ok(found)
}

/// Stops the tests on these servers for something that goes first. They wait, and run again.
pub async fn make_way(remote: &dyn Remote, server_ids: &[u64]) -> laravel::Result<()> {
    let running = BackupRestore::query()
        .filter(BackupRestore::server_id.is_in(server_ids) & BackupRestore::finished_at.is_null())
        .filter(BackupRestore::purpose.ne(RestorePurpose::Keep) & BackupRestore::job_id.is_not_null())
        .get()
        .await?;
    for test in running {
        let (Some(server_id), Some(job)) = (test.server_id, test.job_id) else {
            continue;
        };
        let server = Server::find_or_fail(server_id).await?;
        let ssh = remote.connect(&server).await?;
        let answer = jobs::stop(&ssh, &job.to_string()).await?;
        // One that is already over there keeps its result.
        let over =
            matches!(&answer, JobAnswer::Job(status) if matches!(status.state, JobState::Succeeded | JobState::Failed));
        if !over {
            wait_again(test.id, job, test.attempt).await?;
        }
    }
    Ok(())
}

/// [`make_way`] for a deploy or the setup of a site, on the server of its files and that of its
/// database. It goes on when a test cannot be stopped.
pub async fn make_way_for(remote: &dyn Remote, site: &Site) {
    let servers = [site.server_id, backups::database_server(site)];
    if let Err(error) = Box::pin(make_way(remote, &servers)).await {
        tracing::warn!(site_id = site.id, %error, "could not stop a restore test for a site");
    }
}

/// Puts a test back in line, unless its job is another one by now.
pub(super) async fn wait_again(id: u64, job: Uuid, attempt: i16) -> laravel::Result<()> {
    let same = BackupRestore::query()
        .filter(BackupRestore::id.eq(id) & BackupRestore::job_id.eq(Some(job)) & BackupRestore::finished_at.is_null());
    update!(same {
        status: RestoreStatus::Queued,
        attempt,
        job_id: None::<Uuid>,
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
    if let (
        End::Failed(Why {
            fault: Fault::Unsure, ..
        }),
        1,
        Some(job),
    ) = (end, test.attempt, test.job_id)
    {
        return wait_again(test.id, job, 2).await;
    }
    let (status, reason) = match end {
        End::Done(_) => (RestoreStatus::Passed, None),
        End::Stopped(reason) => (RestoreStatus::Stopped, Some(reason.as_str())),
        End::Failed(why) => {
            let status = match why.fault {
                Fault::Backup | Fault::Unsure => RestoreStatus::Failed,
                Fault::Space => RestoreStatus::Skipped,
                Fault::Other => RestoreStatus::NotRun,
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
        log: Json(Vec::new()),
    })
    .await?;
    if let End::Done(job) = end {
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
    record(&test).await
}

/// A backup was restored with every table, by a test or by a person. When it is the newest one, it is
/// this week's test.
pub(super) async fn restored(restore: &BackupRestore) -> laravel::Result<()> {
    if let Some(site_id) = restore.site_id
        && (restore.purpose.is_test() || was_newest(restore, site_id).await?)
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
        update!(Backup::query().filter(Backup::id.eq(backup_id)) {
            restore_tested_at: Some(laravel::now().timestamp())
        })
        .await?;
    }
    Ok(())
}

async fn was_newest(restore: &BackupRestore, site_id: u64) -> laravel::Result<bool> {
    let newer = Backup::query()
        .filter(Backup::site_id.eq(site_id) & Backup::status.eq(BackupStatus::Succeeded))
        .filter(Backup::started_at.gt(restore.backup_at) & Backup::finished_at.lt(restore.created_at))
        .exists()
        .await?;
    Ok(!newer)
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
    let waiting = BackupRestore::query()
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
            SELECT error, backup_at FROM backup_restores
            WHERE site_id = plans.site_id AND purpose <> 'keep' AND status = 'failed' ORDER BY id DESC LIMIT 1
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
