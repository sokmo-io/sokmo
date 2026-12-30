use std::time::Duration;

use laravel::db;
use laravel::prelude::*;

use super::{SWITCHES_WITHIN_HOURS, ago};
use crate::actions::deployments::SiteBusy;
use crate::models::{BackupRestore, RestoreStatus, Site};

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
