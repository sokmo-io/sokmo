use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use super::backups::{Coverage, KeyState, OldServer};
use crate::actions::{backup_retention, backups, restores};
use crate::http::resources::{BackupRow, RestoreState};
use crate::models::{
    Backup, BackupEvery, BackupKeyPolicy, BackupPlan, BackupRestore, BackupStatus, Site, SitePolicy, StorageConnection,
    StorageOption, TeamRole, User, team_access,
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
    /// Old backups stay for now, because new ones do not work.
    keeps_old: bool,
}

/// The Backups tab of a site.
#[derive(Serialize)]
pub struct SiteBackups {
    rows: Vec<BackupRow>,
    /// How many there are in all.
    total: u64,
    /// The restored database beside the site's, or why there is none.
    restore: Option<RestoreState>,
    /// `None` when it never had a schedule.
    plan: Option<PlanState>,
    /// The newest backup that is complete, also when it is too old to be in `rows`.
    last_good: Option<BackupRow>,
    backup_key: Option<KeyState>,
    can_download_key: bool,
    /// The connections to choose from. The first one is what the site used last.
    storage: Vec<StorageOption>,
    can_start: bool,
    can_manage: bool,
    /// No backup can run before this server is on the Sokmo agent.
    needs_agent: Option<OldServer>,
}

impl SiteBackups {
    /// `None` for a site without a database.
    pub async fn load(site: &Site, user: &User) -> laravel::Result<Option<Self>> {
        if site.database == "none" {
            return Ok(None);
        }
        let of_site = || {
            Backup::query()
                .filter(Backup::site_id.eq(site.id))
                .with((Backup::site, Backup::storage_connection))
                .order_by(Backup::id.desc())
        };
        let recent = of_site().limit(SHOWN).get().await?;
        let good = of_site()
            .filter(Backup::status.eq(BackupStatus::Succeeded))
            .first()
            .await?;
        let plan = BackupPlan::query()
            .filter(BackupPlan::site_id.eq(site.id))
            .with(BackupPlan::storage_connection)
            .first()
            .await?;
        let last_good_at = good.as_ref().and_then(|backup| backup.finished_at);
        let mut storage = StorageConnection::options(site.team_id).await?;
        let used = recent
            .iter()
            .find_map(|backup| backup.storage_connection.as_ref())
            .map(|connection| connection.public_id);
        storage.sort_by_key(|option| Some(option.id) != used);
        let plan = plan.map(|plan| {
            let connection = plan.storage_connection.as_ref();
            PlanState {
                state: Coverage::of(plan.every, plan.failing_since, plan.turned_on_at, last_good_at),
                failing: plan.failing_since.is_some(),
                keeps_old: backup_retention::paused(plan.failing_since, last_good_at),
                every: plan.every,
                keep_days: plan.keep_days,
                storage: connection.map(|connection| connection.public_id),
                storage_name: connection.map(|connection| connection.name.clone()),
                time_zone: plan.time_zone.clone(),
                next_run_at: plan.next_run_at,
                turned_on_by: plan.turned_on_by.clone(),
            }
        });
        let restore = match restores::shown(site).await? {
            Some(mut restore) => {
                restore.load(BackupRestore::backup).await?;
                Some(RestoreState::of(&restore, restores::deploys_since(&restore).await?))
            }
            None => None,
        };
        Ok(Some(Self {
            plan,
            restore,
            total: Backup::query().filter(Backup::site_id.eq(site.id)).count().await?,
            rows: recent.iter().map(BackupRow::from).collect(),
            last_good: good.as_ref().map(BackupRow::from),
            backup_key: KeyState::of(site.team_id).await?,
            can_download_key: user.can(BackupKeyPolicy::download, ()).await?,
            storage,
            needs_agent: Box::pin(OldServer::of(site)).await?,
            can_start: user.can(SitePolicy::deploy, site).await?,
            can_manage: team_access(user, site.team_id, TeamRole::can_manage).await?.allowed(),
        }))
    }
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
