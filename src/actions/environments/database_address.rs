//! A setup can give a live site another address of its own database. The running app has the old one until it restarts,
//! so the change waits in `environment_changes`, like one that a person saved without a restart. `database_address_new`
//! tells the two apart, and only its own makes setup request an additional restart.

use laravel::model::update;
use laravel::validation::invalid;

use super::{
    MYSQL_AUTHORITY, PHP_DATABASE_URL, contents, raw_value, remember_lines, with_authority_of, with_line, without_key,
};
use crate::actions::database_logins::OwnDatabase;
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

/// A missing address means removal. One with a reference must stay put, as must text that `with_url` would expand.
pub(super) fn for_retry(site: &Site) -> Option<String> {
    if !site.database_login_open || site.pending_database_url.is_some() || site.release_unknown() {
        return None;
    }
    let raw = raw_value(contents(site), "DATABASE_URL", site.runtime);
    if raw.is_some_and(|raw| super::has_reference(raw, site.runtime == Runtime::Php)) {
        return None;
    }
    super::value_in(contents(site), "DATABASE_URL", site.runtime)
        .unwrap_or_else(|| Some(String::new()))
        .filter(|url| !url.contains("${"))
}

/// A reference in the login alone leaves the destination known.
fn target_in(raw: &str) -> Option<String> {
    let value = dotenv::Reading::of(raw, |_| None, dotenv::Names::InBraces).literal;
    let (scheme, rest) = value.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let place = &rest[authority.rfind('@')? + 1..];
    let target = format!("{scheme}://{place}");
    (!super::has_reference(&target, true)).then_some(target)
}

/// Before closing a login, check whether an indirect address still leads to the site's own database.
pub(super) fn check_target(own: &OwnDatabase, environment: &str, runtime: Runtime) -> laravel::Result<bool> {
    if super::value_in(environment, "DATABASE_URL", runtime) != Some(None) {
        return Ok(false);
    }
    let target = raw_value(environment, "DATABASE_URL", runtime).and_then(target_in);
    match target.and_then(|url| own.is_in(&format!("DATABASE_URL={url}"), "DATABASE_URL", runtime)) {
        Some(ours) => Ok(ours),
        None => {
            invalid!(key => "Sokmo cannot tell which database the app uses. Write the whole address in DATABASE_URL first.")
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_indirect_password_leaves_the_database_known() {
        let own = OwnDatabase {
            kind: sokmo_engine::database::DatabaseKind::Postgresql,
            name: "shop".into(),
            addresses: vec!["192.0.2.5".parse().unwrap()],
        };
        let check = |place| {
            let file = format!(r#"DATABASE_URL="postgres://shop:${{PASS}}@{place}" # primary"#);
            check_target(&own, &file, Runtime::Rust)
        };
        assert!(check("192.0.2.5/shop").unwrap());
        assert!(!check("db.example.com/shop").unwrap());
        assert!(check("${HOST}/shop").is_err());
        assert!(check("192.0.2.5/shop?host=${HOST}@other").is_err());
    }
}
