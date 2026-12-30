//! A setup can give a live site another address of its own database. The running app has the old one until it restarts,
//! so the change waits in `environment_changes`, like one that a person saved without a restart. `database_address_new`
//! tells the two apart, and only its own makes setup request an additional restart.

use laravel::model::update;

use super::{MYSQL_AUTHORITY, contents, last_line, remember_lines};
use crate::models::Site;

/// Server care may have collected the app key since setup began. Keep this row locked through note_address.
pub(crate) async fn before_address(site: &mut Site) -> laravel::Result<String> {
    *site = Site::query().lock_for_update().find_or_fail(site.id).await?;
    Ok(contents(site).to_owned())
}

/// Call it in the transaction that saves the address. `old` is the environment before that.
pub(crate) async fn note_address(site: &mut Site, old: &str) -> laravel::Result<()> {
    // An app that never ran reads it at its first deploy.
    if !site.may_be_running() {
        return Ok(());
    }
    let changed: Vec<String> = [
        "DATABASE_URL",
        "DB_HOST",
        "DB_PASSWORD",
        "DB_URL",
        "DB_USERNAME",
        MYSQL_AUTHORITY,
    ]
    .into_iter()
    .filter(|key| last_line(old, key) != last_line(contents(site), key))
    .map(str::to_owned)
    .collect();
    if changed.is_empty() {
        return Ok(());
    }
    Box::pin(remember_lines(site, old)).await?;
    let mut keys = site.environment_changes.0.clone();
    // While a change to another database failed, that key means its retry and keeps other keys from being saved.
    let retry = |key: &String| key == "DATABASE_URL" && site.pending_database_url.is_some();
    keys.extend(
        changed
            .into_iter()
            .filter(|key| !site.environment_changes.contains(key) && !retry(key)),
    );
    update!(site {
        environment_id: site.environment_id.unwrap_or_else(laravel::str::uuid),
        // A change that failed is tried again with the restart that it asked for.
        environment_restart: site.environment_restart && site.environment_error.is_some(),
        environment_changes: keys,
        database_address_new: true,
    })
    .await?;
    Ok(())
}

/// The app started with everything that is saved. A change that failed is still for a person to end. `checked`: the
/// app answered after that. The page says so of an applied change, so without a check it says nothing.
pub(crate) async fn all_in_use(site: &mut Site, checked: bool) -> laravel::Result<()> {
    if site.environment_status() == Some("saved") {
        update!(site {
            database_address_new: false,
            environment_id: site.environment_id.filter(|_| checked),
            environment_restart: true,
            environment_changes: Vec::<String>::new(),
            environment_before: None::<String>,
        })
        .await?;
    } else if site.database_address_new {
        update!(site {
            database_address_new: false
        })
        .await?;
    }
    Ok(())
}
