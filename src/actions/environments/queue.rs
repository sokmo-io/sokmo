//! Where an app keeps its jobs and the failed ones, as far as its environment says it.

use serde::Serialize;
use sokmo_mcp::{FailedStore, QueueDriver};

use super::super::baseline;
use super::super::database_logins::names_only_the_place;
use super::super::site_redis;
use super::{contents, looks_like_setting, own_database, value_in};
use crate::models::{Runtime, Site};

/// The queue connection of the app, as far as its environment says it.
#[derive(Serialize)]
pub struct Queue {
    /// `None` when only the app can read the value.
    pub connection: Option<String>,
    pub driver: QueueDriver,
    pub default_queue: Option<String>,
    /// The value was saved, and the running app still has the one from before.
    pub waits_for_restart: bool,
    /// The jobs wait in the Redis that Sokmo made for the site, and its page counts them.
    pub in_site_redis: bool,
}

/// A connection usually has the name of its driver. One with another name is the app's own.
pub fn queue(site: &Site) -> Queue {
    let (connection, driver) = queue_in(site, contents(site));
    let default_queue = (driver == QueueDriver::Database
        && site.queues.is_empty()
        && !waits_for_restart(site, &["QUEUE_CONNECTION", "DB_QUEUE"]))
    .then(|| site_redis::App::of(site, Default::default()).database_queue())
    .flatten();
    Queue {
        default_queue,
        connection: connection.filter(|name| looks_like_setting(name)),
        driver,
        waits_for_restart: waits_for_restart(site, &["QUEUE_CONNECTION"]),
        // Until a restart, a new address or prefix says nothing about where the jobs of the running app wait.
        in_site_redis: site_redis::queue_is_there(site)
            && !site.environment_changes.iter().any(|key| key.starts_with("REDIS_")),
    }
}

/// The connection and its driver with this environment, which can be another one than the site has now.
pub(in crate::actions) fn queue_in(site: &Site, environment: &str) -> (Option<String>, QueueDriver) {
    let php = site.runtime == Runtime::Php;
    let connection = match value_in(environment, "QUEUE_CONNECTION", site.runtime) {
        Some(value) if php || !is_blank(value.as_deref()) => value,
        // Go has no other place without a database.
        _ if site.runtime == Runtime::Go && setting(environment, "DATABASE_URL", site.runtime).is_none() => {
            Some("sync".to_owned())
        }
        _ => Some("database".to_owned()),
    };
    let driver = match connection.as_deref() {
        Some("database") => QueueDriver::Database,
        Some("sync") => QueueDriver::Sync,
        Some("sqs") => QueueDriver::Sqs,
        Some("redis") => QueueDriver::Redis,
        Some("deferred") if php => QueueDriver::Deferred,
        Some("background") if php => QueueDriver::Background,
        Some("failover") if php => QueueDriver::Failover,
        Some("beanstalkd") if php => QueueDriver::Beanstalkd,
        Some("discard") if !php => QueueDriver::Discard,
        Some("null" | "(null)") if php => QueueDriver::Discard,
        _ => QueueDriver::Other,
    };
    (connection, driver)
}

/// Whether one of these keys was saved without the running app having it.
pub(super) fn waits_for_restart(site: &Site, keys: &[&str]) -> bool {
    site.environment_changes.iter().any(|key| keys.contains(&key.as_str()))
}

/// What Laravel for Rust and Go take for no value, and Laravel for no text.
pub(in crate::actions) fn is_blank(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        ["", "null", "(null)", "empty", "(empty)"]
            .iter()
            .any(|word| value.eq_ignore_ascii_case(word))
    })
}

/// Like [`value_in`], without a key that is there and says nothing.
fn setting(environment: &str, key: &str, runtime: Runtime) -> Option<Option<String>> {
    value_in(environment, key, runtime).filter(|value| match value.as_deref() {
        Some("") => false,
        value => runtime == Runtime::Php || !is_blank(value),
    })
}

/// With these the app can write to another database than the one in its address, or `failed_jobs` can be another table
/// there. The frameworks, the drivers of PostgreSQL and many a `config/database.php` read them.
const ANOTHER_TABLE: &[&str] = &[
    "DB_WRITE_URL",
    "DB_READ_URL",
    "DB_READ_HOSTS",
    "DB_WRITE_HOST",
    "DB_READ_HOST",
    "DB_HOST_WRITE",
    "DB_HOST_READ",
    "DB_SOCKET",
    "DB_SCHEMA",
    "DB_SEARCH_PATH",
    "DB_PREFIX",
    "DB_TABLE_PREFIX",
    "PGOPTIONS",
    "PGHOSTADDR",
    "PGSERVICE",
    "PGSERVICEFILE",
];

/// With these an app can keep its jobs in another table or database than the one that Sokmo counts.
const ANOTHER_QUEUE: [&str; 2] = ["DB_QUEUE_CONNECTION", "DB_QUEUE_TABLE"];

pub(in crate::actions) fn uses_jobs_table(site: &Site, environment: &str) -> bool {
    ANOTHER_QUEUE
        .iter()
        .all(|key| value_in(environment, key, site.runtime).is_none_or(|value| value.as_deref() == Some("")))
}

/// Whether the app records its failed jobs in the table that Sokmo reads. `queue:retry` and `queue:flush` work in the
/// place that the app uses, so Sokmo runs them only when both are the same.
pub async fn failed_store(site: &Site) -> laravel::Result<FailedStore> {
    Ok(queue_stores(site).await?.1)
}

/// Check the database once for both tables. The app can change either table separately.
pub(in crate::actions) async fn queue_stores(site: &Site) -> laravel::Result<(bool, FailedStore)> {
    const KEYS: &[&str] = &[
        "QUEUE_FAILED_DRIVER",
        "DB_QUEUE_FAILED_TABLE",
        "DB_QUEUE_FAILED_CONNECTION",
        "DATABASE_URL",
        "DB_URL",
        "DB_CONNECTION",
        "DB_HOST",
        "DB_PORT",
        "DB_DATABASE",
    ];
    if !site.uses_program() || waits_for_restart(site, KEYS) || waits_for_restart(site, ANOTHER_TABLE) {
        return Ok((false, FailedStore::Unknown));
    }
    let environment = contents(site);
    let php = site.runtime == Runtime::Php;
    let value = |key| setting(environment, key, site.runtime);
    let driver = match value("QUEUE_FAILED_DRIVER").filter(|_| php) {
        None => FailedStore::Here,
        Some(driver) => match driver.as_deref() {
            Some("database-uuids" | "database") => FailedStore::Here,
            Some("dynamodb" | "file" | "null" | "(null)") => FailedStore::Elsewhere,
            _ => FailedStore::Unknown,
        },
    };
    // Laravel for PHP has the name in `config/queue.php`, where an app can read this key too.
    let table = match value("DB_QUEUE_FAILED_TABLE") {
        None => FailedStore::Here,
        Some(None) => FailedStore::Unknown,
        Some(Some(name)) if name == "failed_jobs" => FailedStore::Here,
        Some(Some(_)) => FailedStore::Elsewhere,
    };
    let connection = match value("DB_QUEUE_FAILED_CONNECTION") {
        None => FailedStore::Here,
        Some(_) => FailedStore::Unknown,
    };
    let database = match writes_to_own_database(site, environment).await? {
        Some(true) => FailedStore::Here,
        Some(false) => FailedStore::Elsewhere,
        None => FailedStore::Unknown,
    };
    let jobs =
        database == FailedStore::Here && !waits_for_restart(site, &ANOTHER_QUEUE) && uses_jobs_table(site, environment);
    let failures = driver
        .prefer_elsewhere_then_unknown(table)
        .prefer_elsewhere_then_unknown(connection)
        .prefer_elsewhere_then_unknown(database);
    Ok((jobs, failures))
}

/// Whether the app writes to the usual tables of its own database. `None` when only the app can tell.
pub(in crate::actions) async fn writes_to_own_database(
    site: &Site,
    environment: &str,
) -> laravel::Result<Option<bool>> {
    let php = site.runtime == Runtime::Php;
    let value = |key| setting(environment, key, site.runtime);
    let own = own_database(site).await?;
    let used = own.as_ref().and_then(|own| own.is_used(environment, site.runtime));
    let usual = |(key, value): (&str, Option<String>)| {
        matches!(key, "DB_SCHEMA" | "DB_SEARCH_PATH") && value.as_deref() == Some("public")
    };
    let moved = ANOTHER_TABLE
        .iter()
        .filter_map(|key| Some((*key, value(key)?)))
        .any(|found| !usual(found))
        // Go takes one of the app's own connections then. For Rust it is only the name of this one.
        || site.runtime == Runtime::Go && value("DB_CONNECTION").is_some()
        // An older Laravel for PHP reads this one and not `DB_URL`.
        || php
            && value("DATABASE_URL").is_some()
            && own.and_then(|own| own.is_in(environment, "DATABASE_URL", site.runtime)) != Some(true)
        || ["DATABASE_URL", "DB_URL"]
            .into_iter()
            .filter_map(|key| value(key)?)
            .any(|address| !names_only_the_place(&address, php));
    Ok(used.filter(|used| !(*used && moved)))
}

/// Whether the app keeps its data in the SQLite file that Sokmo made for it.
pub(in crate::actions) fn uses_own_file(site: &Site, environment: &str) -> bool {
    site.database_file().is_some()
        && value_in(environment, "DB_URL", site.runtime).is_none_or(|url| url.as_deref() == Some(""))
        && baseline::values(site, None)
            .iter()
            .filter(|(key, _)| matches!(*key, "DB_CONNECTION" | "DB_DATABASE" | "DATABASE_URL"))
            .all(|(key, written)| value_in(environment, key, site.runtime).flatten().as_ref() == Some(written))
}
