//! A setup can give a live site another address of its own database. The running app has the old one until it restarts,
//! so the change waits in `environment_changes`, like one that a person saved without a restart. `database_address_new`
//! tells the two apart, and only its own makes setup request an additional restart.

use laravel::model::update;

use super::{
    MYSQL_AUTHORITY, PHP_DATABASE_URL, contents, raw_value, remember_lines, with_authority_of, with_line, without_key,
};
use crate::models::{Runtime, Site};
use crate::support::dotenv;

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
    .filter(|key| raw_value(old, key, site.runtime) != raw_value(contents(site), key, site.runtime))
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

/// The environment with another address and the site's own authority, if any. Doing it twice changes nothing.
pub(super) fn with_database_url(
    environment: &str,
    config: &mut Vec<String>,
    value: &str,
    own_authority: Option<&str>,
    runtime: Runtime,
) -> String {
    let changed = with_url(environment, config, value, runtime);
    // The app comes back to its own database, and the line went when it left.
    if changed != environment && own_authority.is_some_and(|file| value.contains(&format!("ssl-ca={file}"))) {
        return with_authority_of(value, changed, config);
    }
    // The other database has another authority, or none. With the same address it is already the right one.
    if changed == environment || !config.iter().any(|key| key == MYSQL_AUTHORITY) {
        return changed;
    }
    config.retain(|key| key != MYSQL_AUTHORITY);
    without_key(&changed, MYSQL_AUTHORITY)
}

pub(super) fn with_url(environment: &str, config: &mut Vec<String>, value: &str, runtime: Runtime) -> String {
    let mut environment = if value.is_empty() {
        without_key(environment, "DATABASE_URL")
    } else {
        let line = dotenv::quote(value);
        let line = if runtime == Runtime::Php {
            dotenv::for_php(line)
        } else {
            line
        };
        with_line(environment, "DATABASE_URL", &line)
    };
    config.retain(|key| key != "DATABASE_URL");
    // It would refer to nothing.
    let follows = raw_value(&environment, "DB_URL", runtime)
        .is_some_and(|raw| raw.trim_matches('"') == PHP_DATABASE_URL.trim_matches('"'));
    if value.is_empty() && follows {
        environment = without_key(&environment, "DB_URL");
        config.retain(|key| key != "DB_URL");
    }
    environment
}
