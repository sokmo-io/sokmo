use std::time::Duration;

use laravel::db;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::time::Timestamp;
use sokmo_engine::deploy::keys;

use super::{SWITCHES_WITHIN_HOURS, ago};
use crate::actions::deploy_changes::Migrations;
use crate::actions::deployments::SiteBusy;
use crate::models::{BackupRestore, Deployment, DeploymentStatus, DeploymentStep, RestoreStatus, Site, StepStatus};

/// How long a deploy that has begun waits for a switch.
const WAIT_MINUTES: i64 = 2;

/// Even an ended job can leave the names in doubt. Migrations need a known destination.
fn unresolved(site: &Site) -> db::Builder<BackupRestore> {
    BackupRestore::known()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::status.is_in(RestoreStatus::SWITCHES))
}

/// Whether a switch holds up a new deploy, including when the last check got no answer.
pub async fn switching(site: &Site) -> laravel::Result<bool> {
    Ok(BackupRestore::unknown_on(site).exists().await? || unresolved(site).exists().await?)
}

pub(crate) fn overdue_switch(restore: &BackupRestore) -> bool {
    RestoreStatus::SWITCHES.contains(&restore.status)
        && restore
            .sent_at
            .is_some_and(|sent| sent <= ago(SWITCHES_WITHIN_HOURS.hours()))
}

/// The same, with the words for the person who asked. A switch of a few seconds is no reason to look at PostgreSQL.
pub async fn held_by_switch(site: &Site) -> laravel::Result<Option<SiteBusy>> {
    if BackupRestore::unknown_on(site).exists().await? {
        return Ok(Some(SiteBusy::RestoreUnknown));
    }
    let restore = unresolved(site).first().await?;
    Ok(restore.map(|restore| {
        if overdue_switch(&restore) || restore.unseen_switch() || restore.unsure_switch() {
            SiteBusy::SwitchUnknown
        } else {
            SiteBusy::Switch
        }
    }))
}

/// A deploy waits while the site's database changes its name, which takes seconds. Returns whether that
/// is over.
pub async fn wait_for_switch(site: &Site) -> laravel::Result<bool> {
    let until = laravel::now().plus(WAIT_MINUTES.minutes());
    // Even before the first check after a long outage, age alone cannot clear a deploy to run migrations.
    loop {
        if BackupRestore::unknown_on(site).exists().await? {
            return Ok(false);
        }
        let Some(restore) = unresolved(site).first().await? else {
            return Ok(true);
        };
        if overdue_switch(&restore) || restore.unsure_switch() || laravel::now() >= until {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// A successful migration step can also mean there was nothing to run. Only the output tells us.
pub(super) async fn after_switch(restore: &BackupRestore, switched: Timestamp) -> laravel::Result<bool> {
    let Some(site_id) = restore.site_id else {
        return Ok(false);
    };
    if restore.status == RestoreStatus::Returning || restore.unsure() {
        return Ok(false);
    }
    let mut on_copy = Deployment::started_at.gt(switched) & Deployment::finished_at.gt(switched);
    if let (Some(from), Some(until)) = (restore.away_from, restore.away_until) {
        on_copy |= Deployment::started_at.gt(from) & Deployment::finished_at.le(until);
    }
    let caught_up = Deployment::query()
        .filter(Deployment::site_id.eq(site_id) & Deployment::status.eq(DeploymentStatus::Succeeded))
        .filter(on_copy)
        .has_where(
            Deployment::steps,
            DeploymentStep::key.eq(keys::MIGRATE) & DeploymentStep::status.eq(StepStatus::Ok),
        )
        .order_by(Deployment::finished_at.desc())
        .value(Deployment::finished_at)
        .await?
        .flatten();

    let from = match caught_up {
        Some(at) if at > switched => return Ok(false),
        Some(_) => restore.away_until.unwrap_or(restore.backup_at),
        None => restore.backup_at,
    };
    missed_migrations(site_id, from, switched).await
}

/// Any release counts: a later one needs the migrations of those before it. After a rollback, the reminder asks for one
/// deploy too many, which harms nothing.
async fn missed_migrations(site_id: u64, from: Timestamp, switched: Timestamp) -> laravel::Result<bool> {
    let legacy = DeploymentStep::started_at.is_null() & Deployment::started_at.gt(from);
    let before = Deployment::query()
        .filter(Deployment::id.eq(DeploymentStep::deployment_id) & Deployment::site_id.eq(site_id))
        .filter(Deployment::status.is_in([
            DeploymentStatus::Succeeded,
            DeploymentStatus::Failed,
            DeploymentStatus::RolledBack,
        ]))
        .filter(Deployment::finished_at.gt(from) & Deployment::finished_at.lt(switched))
        .filter(DeploymentStep::started_at.gt(from) | legacy);
    // Every line that `Migrations` counts has one of these. Most deploys run no migration and are not read.
    let ran = DeploymentStep::output.like("%Migrating%")
        | DeploymentStep::output.like("% ran.%")
        | DeploymentStep::output.like("%DONE%");
    let mut steps = DeploymentStep::query()
        .filter(db::exists(before) & DeploymentStep::key.eq(keys::MIGRATE) & ran)
        .filter(DeploymentStep::status.is_in([StepStatus::Ok, StepStatus::Failed]))
        .limit(64)
        .lazy_by_id_desc(8);
    while let Some(step) = steps.try_next().await? {
        if Migrations::of(&[step]).count > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}
