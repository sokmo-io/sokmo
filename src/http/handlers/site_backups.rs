use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use super::backup_nights::{self, Night};
use super::backups::KeyState;
use super::restore_tests::RestoreTests;
use crate::actions::backup_coverage::{Coverage, Of, OldServer, SiteCoverage};
use crate::actions::backup_retention::WaitsFor;
use crate::actions::environments::AppKeyPlace;
use crate::actions::{backup_plans, backup_retention, backups, environments, restore_leftovers, restores};
use crate::http::resources::{BackupRow, METRICS_FRESH_SECONDS, RestoreState};
use crate::models::{
    Backup, BackupEvery, BackupPlan, BackupRestore, BackupStatus, LeftoverReason, RestoreLeftover, RestoreStatus,
    Server, Site, SitePolicy, SiteRedis, StorageOption, TeamRole, User, newest_of,
};

const SHOWN: u64 = 100;

/// A site's schedule, also when it is off: the form starts from the last choice.
#[derive(Serialize)]
pub struct PlanState {
    every: BackupEvery,
    keep_days: i16,
    storage: Option<Uuid>,
    storage_name: Option<String>,
    time_zone: String,
    next_run_at: Option<Timestamp>,
    turned_on_by: Option<String>,
    state: Coverage,
    failing: bool,
    /// Why, in the place where the schedule sends its backups.
    failing_because: Option<String>,
    /// Old backups stay for now, until this works again.
    keeps_old: Option<WaitsFor>,
}

/// The disk that the database is on, from the last reading of its server.
#[derive(Serialize)]
pub struct Disk {
    server: String,
    total: i64,
    free: i64,
    read_at: Timestamp,
    /// The reading is too old to say how full the disk is now.
    old: bool,
}

impl Disk {
    async fn of(server: Server) -> laravel::Result<Option<Self>> {
        let mut servers = [server];
        Server::load_latest_metric(&mut servers).await?;
        let [server] = servers;
        let unreachable = server.unreachable_since().is_some();
        Ok(server.latest_metric.as_ref().and_then(|metric| {
            let age = metric.captured_at.diff_in_seconds(&laravel::now().timestamp());
            Some(Self {
                server: server.name.clone(),
                total: metric.root_total_bytes?,
                free: metric.root_free_bytes?,
                read_at: metric.captured_at,
                old: unreachable || age > METRICS_FRESH_SECONDS,
            })
        }))
    }
}

/// A database with a temporary name that a restore or a test may have left.
#[derive(Serialize)]
pub struct Leftover {
    name: String,
    /// `None`: the database of the site has moved to another server since then.
    server: Option<String>,
    reason: Option<LeftoverReason>,
}

impl Leftover {
    fn on(server: &Server, left: &RestoreLeftover) -> Self {
        Self {
            name: left.name(),
            server: (server.id == left.server_id).then(|| server.name.clone()),
            reason: left.reason,
        }
    }
}

/// The Backups tab of a site.
#[derive(Serialize)]
pub struct SiteBackups {
    rows: Vec<BackupRow>,
    /// How many there are in all.
    total: u64,
    /// The last 14 nights, oldest first.
    nights: Vec<Night>,
    tests: RestoreTests,
    /// `None` when its server never sent a reading.
    disk: Option<Disk>,
    /// The restored database beside the site's, or why there is none.
    restore: Option<RestoreState>,
    /// What a restore or a test left on the server, and that the server did not remove yet.
    leftovers: Vec<Leftover>,
    /// The database now in use missed migrations of the live release.
    deploy_again: bool,
    /// Says so when the app uses another database than the one in the backups.
    other_database: Option<String>,
    /// `None` when it never had a schedule.
    plan: Option<PlanState>,
    /// The newest backup that is complete, also when it is too old to be in `rows`.
    last_good: Option<BackupRow>,
    backup_key: Option<KeyState>,
    can_download_key: bool,
    /// The repository of the code, which no backup has to hold.
    code: String,
    /// Who has the `APP_KEY`, or `None` before there is one.
    app_key: Option<AppKeyPlace>,
    /// The connections to choose from. The first one is what the site used last.
    storage: Vec<StorageOption>,
    can_start: bool,
    can_manage: bool,
    /// No backup can run before this server is on the Sokmo agent.
    needs_agent: Option<OldServer>,
}

impl SiteBackups {
    /// `None` for a site without a database.
    /// The site comes with its server.
    pub async fn load(site: &Site, role: TeamRole) -> laravel::Result<Option<Self>> {
        if !site.uses_program() {
            return Ok(None);
        }
        let of_site = |rows| newest_of(rows, Backup::site_id, site.id);
        let recent = of_site(Backup::query()).limit(SHOWN).get().await?;
        let good = match recent
            .iter()
            .find(|backup| backup.known_status() == BackupStatus::Succeeded)
        {
            Some(backup) => Some(backup.clone()),
            None => {
                of_site(Backup::known())
                    .filter(Backup::status.eq(BackupStatus::Succeeded))
                    .first()
                    .await?
            }
        };
        let plan = BackupPlan::query()
            .filter(BackupPlan::site_id.eq(site.id))
            .first()
            .await?;
        let last_good_at = good.as_ref().and_then(|backup| backup.started_at);
        let mut storage = StorageOption::for_site(site.team_id).await?;
        let used = recent.iter().find_map(|backup| backup.storage_connection_id);
        storage.sort_by_key(|option| Some(option.key) != used);
        let nights = backup_nights::of_site(site, plan.as_ref()).await?;
        let server = match backups::database_server(site) {
            id if id == site.server_id => Server::clone(&site.server),
            id => Server::find_or_fail(id).await?,
        };
        let tests = RestoreTests::load(site, &server, good.as_ref(), plan.as_ref()).await?;
        let other_database = SiteCoverage::load(Of::Site(site.id))
            .await?
            .pop()
            .filter(|coverage| coverage.other_database)
            .and_then(|coverage| coverage.reason);
        let last_planned_at = match &plan {
            Some(plan) => backup_plans::last_good_of(site, plan, &recent).await?,
            None => None,
        };
        let failing_because = match &plan {
            Some(plan) => backup_plans::failing_because(site, plan).await?,
            None => None,
        };
        let plan = plan.map(|plan| {
            let connection = storage
                .iter()
                .find(|option| Some(option.key) == plan.storage_connection_id);
            PlanState {
                state: if other_database.is_some() {
                    Coverage::Problem
                } else {
                    Coverage::of(plan.every, plan.failing_since, plan.turned_on_at, last_good_at)
                },
                failing: plan.failing_since.is_some(),
                failing_because,
                keeps_old: backup_retention::paused(&plan, last_planned_at),
                every: plan.every,
                keep_days: plan.keep_days,
                storage: connection.map(|connection| connection.id),
                storage_name: connection.map(|connection| connection.name.clone()),
                time_zone: plan.time_zone.clone(),
                // One that is due may wait for the backup that is on its way.
                next_run_at: plan.next_run_at.filter(|at| *at > laravel::now().timestamp()),
                turned_on_by: plan.turned_on_by.clone(),
            }
        });
        let asked_for = restores::asked_for(site).await?;
        let deploy_again = !tests.unknown_restore && restores::site_misses_deploy(&asked_for).await?;
        // The database may have grown since an old backup, and only a restore has measured it.
        let live_bytes = tests.live.max(restores::live(&asked_for)).map(|(_, bytes)| bytes);
        // The last good one comes at the end, so that both are one question.
        let listed: Vec<Backup> = recent.iter().chain(&good).cloned().collect();
        let mut rows = BackupRow::for_site(&listed, site, &storage).await?;
        let mut last_good = good.as_ref().and_then(|_| rows.pop());
        for row in rows.iter_mut().chain(&mut last_good) {
            row.silent_server = server.silent_name();
            row.room_needed = row
                .bytes
                .map(|bytes| restores::room_needed(site.database_program(), bytes, live_bytes));
        }
        Ok(Some(Self {
            other_database,
            plan,
            nights,
            tests,
            restore: shown_restore(site, &server, &asked_for, deploy_again, role.can_manage()).await?,
            leftovers: restore_leftovers::of_site(site)
                .await?
                .iter()
                .map(|left| Leftover::on(&server, left))
                .collect(),
            deploy_again,
            total: Backup::query().filter(Backup::site_id.eq(site.id)).count().await?,
            rows,
            last_good,
            backup_key: KeyState::of(site.team_id).await?,
            can_download_key: role == TeamRole::Owner,
            code: site.repository.clone(),
            app_key: environments::app_key_place(site),
            storage,
            needs_agent: OldServer::from_server(&server),
            disk: Disk::of(server).await?,
            can_start: role.can_deploy(),
            can_manage: role.can_manage(),
        }))
    }
}

async fn shown_restore(
    site: &Site,
    server: &Server,
    asked_for: &[BackupRestore],
    deploy_again: bool,
    can_manage: bool,
) -> laravel::Result<Option<RestoreState>> {
    let Some(mut restore) = restores::shown(asked_for) else {
        return Ok(None);
    };
    restore.load(BackupRestore::backup).await?;
    let has_redis = restore.status.phase() == RestoreStatus::Ready
        && SiteRedis::of(site.id)
            .await?
            .is_some_and(|redis| redis.ever_ran() && !redis.unsure);
    let mut state = RestoreState::of(
        &restore,
        site,
        server,
        restores::deploys_since(&restore).await?,
        deploy_again && restores::deploy_again(&restore).await?,
        has_redis,
    );
    if restore.status == RestoreStatus::Missing && restore.server_id == Some(server.id) {
        state.missing(server, can_manage).await?;
    }
    Ok(Some(state))
}

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct NewBackup {
    /// The storage connection the backup goes to.
    #[validate(required)]
    pub storage: Uuid,
}

/// Backs up the site's database now.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewBackup>,
) -> laravel::Result<Redirect> {
    Box::pin(backups::request(&user, &site, input.storage)).await?;
    inertia::flash(
        "started",
        format!("Backing up {}. The Backups tab shows when it is done.", site.name),
    )?;

    Ok(Redirect::back())
}
