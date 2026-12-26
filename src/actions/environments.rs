//! A site's `.env`: the panel keeps the source copy (encrypted in `sites.environment`) and writes it
//! to `shared/.env` on the server.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::LazyLock;

use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::time::ToSpan;
use laravel::validation::invalid;
use regex::Regex;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::{ENV_NOT_KNOWN, ENV_NOT_REPLACED, RemoteCommand, env_replace_command, env_write_command};
use sokmo_mcp::{EnvKey, EnvType};

use super::database_logins::OwnDatabase;
use super::databases;
use crate::jobs::PushEnvironment;
use crate::models::{
    AuditLog, Deployment, DeploymentStatus, KeyChange, Runtime, Server, SetupStatus, Site, SitePolicy, SiteStatus,
    StorageConnection, User, environment_key,
};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::redact::worth_hiding;
use crate::support::writes::{boxed_transaction, once};

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct UpdateEnvironment {
    #[validate(required, max_length(128), regex(r"\A[A-Z_][A-Z0-9_]*\z").message("Use capital letters, digits and underscores, like ORDER_EXPORT_BUCKET."))]
    pub key: String,
    #[validate(max_length(4096), not_regex(r"[\x00\n\x0B\x0C\r\x{85}\x{2028}\x{2029}]").message("A value must fit on one line."))]
    pub value: Option<String>,
    #[serde(rename = "type")]
    #[validate(regex(r"\A(config|secret)\z"))]
    pub kind: Option<String>,
    #[serde(default)]
    pub remove: bool,
    #[serde(default)]
    pub restart: bool,
    /// How `value` is written after the `=`, when it came from a pasted `.env`.
    #[serde(skip)]
    pub written: Option<String>,
}

/// Settings that only pick a mode or a driver. A Config value of these is shown without a look in
/// the Diary, as long as it also looks like a setting.
const PLAIN_KEYS: &[&str] = &[
    "APP_NAME",
    "APP_ENV",
    "APP_DEBUG",
    "APP_URL",
    "APP_LOCALE",
    "APP_TIMEZONE",
    "LOG_CHANNEL",
    "LOG_LEVEL",
    "DB_CONNECTION",
    "CACHE_STORE",
    "QUEUE_CONNECTION",
    "SESSION_DRIVER",
    "SESSION_LIFETIME",
    "BROADCAST_CONNECTION",
    "FILESYSTEM_DISK",
    "MAIL_MAILER",
];

/// The site's settings that need no hiding, for the people who may change them.
#[derive(Default, Serialize)]
pub struct PlainSettings {
    pub values: BTreeMap<String, String>,
    /// Marked Secret, and could be shown. Only a person decides that.
    pub hidden: Vec<String>,
}

pub fn plain_settings(site: &Site) -> PlainSettings {
    let mut settings = PlainSettings::default();
    for (key, value) in plain(contents(site)) {
        if site.environment_config_keys.contains(&key) {
            settings.values.insert(key, value);
        } else {
            settings.hidden.push(key);
        }
    }
    settings
}

/// One setting that is no secret, whatever the file calls it.
pub fn plain_value(site: &Site, name: &str) -> Option<String> {
    plain(contents(site))
        .filter(|(key, _)| key == name)
        .last()
        .map(|(_, value)| value)
}

fn plain(environment: &str) -> impl Iterator<Item = (String, String)> {
    environment.lines().filter_map(|line| {
        let key = environment_key(line).filter(|key| PLAIN_KEYS.contains(key))?;
        let value = unquote(line.split_once('=')?.1);
        let setting = value.len() <= 100
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b" ._:/-".contains(&byte));
        setting.then(|| (key.to_owned(), value))
    })
}

/// Turns the chosen Secret settings into Config without a new value. Only the ones
/// [`plain_settings`] offers; every other secret still needs a new value first.
pub async fn show_settings(user: &User, site: &Site, chosen: &[String]) -> laravel::Result<Vec<String>> {
    let mut site = site.clone();
    let mut shown = Vec::new();
    modify(&mut site, |current, config| {
        for (key, _) in plain(current) {
            if chosen.contains(&key) && !config.contains(&key) {
                config.push(key.clone());
                shown.push(key);
            }
        }
        Ok(current.to_owned())
    })
    .await?;
    if !shown.is_empty() {
        AuditLog::for_team(
            user,
            site.team_id,
            "environment.show",
            &site.domain,
            "succeeded",
            Some(json!({"key": diary_keys(&shown)})),
        )
        .await?;
    }
    Ok(shown)
}

/// The names for one line of the Diary: a pasted `.env` can hold a hundred.
pub(crate) fn diary_keys<S: AsRef<str>>(keys: &[S]) -> String {
    const NAMED: usize = 8;
    let names: Vec<&str> = keys.iter().take(NAMED).map(AsRef::as_ref).collect();
    match keys.len().saturating_sub(NAMED) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

/// What services give out for the browser, although its name sounds like a secret. Always whole parts of a name. The page
/// has the same lists in `envSecrets.ts`.
static MADE_FOR_BROWSER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "^VITE_(.+_)?((PUBLIC|PUBLISHABLE|MAPS?|MAPBOX|MAPTILER)(_.+)?|ANON_KEY|SITE_?KEY|CLIENT_ID|AUTH_DOMAIN\
         |(PUSHER|REVERB)_APP_KEY|STRIPE_KEY|FIREBASE_API_KEY|SENTRY_DSN\
         |(ALGOLIA|MEILISEARCH|TYPESENSE)_SEARCH_(API_)?KEY|POSTHOG_KEY)$",
    )
    .expect("the pattern is valid")
});
/// Takes a name off the ones above, such as `VITE_MAPS_SERVER_KEY`.
static NOT_FOR_BROWSER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "SECRET|PASSW|_PASS(_|$)|PRIVATE|CREDENTIAL|AUTH_TOKEN\
         |_(NON|NOT|PERSONAL|ADMIN|SERVER|SERVICE|MANAGEMENT)(_|$)",
    )
    .expect("the pattern is valid")
});

/// Whether a service made it for the browser. A value that begins like `sk_live_` is what the service calls secret.
fn made_for_browser(name: &str, value: &str) -> bool {
    let secret = ["sk", "rk"].iter().any(|word| {
        value
            .trim()
            .strip_prefix(word)
            .is_some_and(|rest| rest.starts_with(['.', '_', '-']))
    });
    !secret && MADE_FOR_BROWSER.is_match(name) && !NOT_FOR_BROWSER.is_match(name)
}

pub fn default_type(key: &str, value: &str) -> EnvType {
    let name = key.to_ascii_uppercase();
    let sensitive = [
        "KEY",
        "SECRET",
        "TOKEN",
        "PASSWORD",
        "PASS",
        "PASSWD",
        "PRIVATE",
        "CREDENTIAL",
        "AUTH",
        "SALT",
        "DSN",
    ];
    let credentials = name.ends_with("_URL")
        && value.split("://").skip(1).any(|rest| {
            rest.split(['/', '?', '#'])
                .next()
                .is_some_and(|authority| authority.contains('@'))
        });
    let sounds_secret =
        sensitive.iter().any(|word| name.contains(word)) || matches!(name.as_str(), "DATABASE_URL" | "REDIS_URL");
    if credentials || (sounds_secret && !made_for_browser(&name, value)) {
        EnvType::Secret
    } else {
        EnvType::Config
    }
}

pub fn keys(site: &Site) -> Vec<EnvKey> {
    site.environment_keys()
        .into_iter()
        .map(|key| metadata(key, &site.environment_config_keys))
        .collect()
}

pub fn metadata(key: String, config: &[String]) -> EnvKey {
    let kind = if config.contains(&key) {
        EnvType::Config
    } else {
        EnvType::Secret
    };
    EnvKey { key, kind }
}

pub(crate) fn contents(site: &Site) -> &str {
    site.environment.as_deref().map(String::as_str).unwrap_or_default()
}

pub fn database_queue(site: &Site) -> bool {
    // Nor can Sokmo look into the file of a SQLite database.
    if !site.uses_program() {
        return false;
    }
    last_line(contents(site), "QUEUE_CONNECTION").is_none_or(|value| unquote(value) == "database")
}

fn last_line<'a>(environment: &'a str, key: &str) -> Option<&'a str> {
    let line = environment
        .lines()
        .rev()
        .find(|line| environment_key(line) == Some(key))?;
    line.split_once('=').map(|(_, value)| value.trim())
}

/// What the app reads for a key: `Some(None)` when it is made of others, which only a loader of `.env` can say.
pub(super) fn last_value(environment: &str, key: &str) -> Option<Option<String>> {
    let mut value = last_line(environment, key)?;
    if value.trim_matches('"') == PHP_DATABASE_URL.trim_matches('"') {
        value = last_line(environment, "DATABASE_URL")?;
    }
    let single = value.strip_prefix('\'').and_then(|value| value.strip_suffix('\''));
    Some(match single {
        Some(value) => Some(value.to_owned()),
        None => (!value.contains("${")).then(|| unquote(value)),
    })
}

/// Read only the literal line we wrote. A dotenv loader could expand references to other secrets.
pub async fn config_value(user: &User, site: &Site, key: &str) -> laravel::Result<Option<String>> {
    rate_limit::attempt(&format!("environment:reveal:{}", user.id), Limit::per_minute(30)).await??;
    Ok(read_config(contents(site), &site.environment_config_keys, key))
}

fn read_config(environment: &str, config: &[String], key: &str) -> Option<String> {
    if !config.iter().any(|name| name == key) {
        return None;
    }
    environment
        .lines()
        .find(|line| environment_key(line) == Some(key))
        .and_then(|line| line.split_once('='))
        .map(|(_, raw)| unquote(raw))
}

pub(crate) fn unquote(raw: &str) -> String {
    match raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(inner) => {
            let mut value = String::with_capacity(inner.len());
            let mut letters = inner.chars();
            while let Some(letter) = letters.next() {
                match (letter, letter == '\\') {
                    (_, true) => match letters.next() {
                        Some('n') => value.push('\n'),
                        Some(escaped @ ('"' | '\\' | '$')) => value.push(escaped),
                        other => value.extend(Some('\\').into_iter().chain(other)),
                    },
                    (letter, false) => value.push(letter),
                }
            }
            value
        }
        None => raw.to_owned(),
    }
}

// Setup, push and both interactive writers must change the ciphertext and allowlist together.
async fn modify(
    site: &mut Site,
    change: impl FnOnce(&str, &mut Vec<String>) -> laravel::Result<String>,
) -> laravel::Result<()> {
    // Boxed: a site on two servers comes here in the middle of its setup, deep in the stack.
    *site = Box::pin(boxed_transaction(async || {
        let mut latest = Site::query()
            .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let mut config = latest.environment_config_keys.0.clone();
        let environment = change(contents(&latest), &mut config)?;
        update!(latest {
            environment_retired: retired_by(&latest, &environment),
            environment: environment.as_str(),
            environment_config_keys: config,
        })
        .await?;
        Ok(latest)
    }))
    .await?;
    Ok(())
}

pub(crate) async fn busy(site: &Site) -> laravel::Result<bool> {
    Ok(site.removing()
        || site.setup_status == SetupStatus::Running
        || site.status == SiteStatus::Deploying
        || super::php_versions::changing(site.id).await?
        || site
            .deployments()
            .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
            .exists()
            .await?)
}

/// Saves every change or none. Without changes, a retry uses the last saved input, including its
/// restart choice, and a standalone restart reapplies the saved file without asking for its values.
pub async fn save(user: &User, site: &Site, changes: &[UpdateEnvironment]) -> laravel::Result<Site> {
    save_checked(user, site, changes, None).await
}

/// The same for the keys of storage, once it is sure that the site may have it.
pub async fn save_storage(
    user: &User,
    site: &Site,
    changes: &[UpdateEnvironment],
    storage: &StorageConnection,
) -> laravel::Result<Site> {
    save_checked(user, site, changes, Some(storage)).await
}

async fn save_checked(
    user: &User,
    site: &Site,
    changes: &[UpdateEnvironment],
    storage: Option<&StorageConnection>,
) -> laravel::Result<Site> {
    let environment_id = laravel::str::uuid();
    let job = || PushEnvironment {
        site_id: site.id,
        environment_id,
    };
    // Boxed: with the request around it, the future would be too large for the stack of a worker.
    let result = Box::pin(boxed_transaction(async || {
        let mut latest = databases::lock_placement(site).await?;
        if latest.environment_claimed || latest.revoking_database() {
            invalid!(key => "Wait for the current environment update to finish.");
        }
        if busy(&latest).await? {
            invalid!(key => "Wait for deployment, setup or removal to finish.");
        }
        if let Some(reason) = Box::pin(super::tuning::address_waits(latest.id)).await? {
            invalid!(key => reason);
        }
        if let Some(storage) = storage {
            Box::pin(super::storage::check_for_site(storage)).await?;
        }
        let ready = latest.setup_status == SetupStatus::Ok;
        let uncertain = latest.database_switch_open;
        let mut restart = if changes.is_empty() {
            latest.environment_error.is_none() || latest.environment_restart || switches_database(&latest)
        } else {
            changes.iter().any(|input| input.restart)
        };
        if restart && (!ready || latest.current_release_id.is_none()) {
            invalid!(key => "Deploy the site before restarting it.");
        }
        let mut keys = latest.environment_changes.0.clone();
        if !changes.is_empty() {
            if latest.pending_database_url.is_some()
                && latest.environment_error.is_some()
                && changes.iter().any(|input| input.key != "DATABASE_URL")
            {
                if keys.iter().any(|key| key == "DATABASE_URL") {
                    invalid!(key => "Retry the failed DATABASE_URL change or replace it before editing another key.");
                }
                // The old address is back in the app, so the failed change is over.
                update!(latest {
                    pending_database_url: None::<String>
                })
                .await?;
            }
            // The app left the site's own database before, and this update closes the login that is still open.
            if ready && latest.database_login_open && latest.pending_database_url.is_none() && !latest.release_unknown()
            {
                let current = last_value(contents(&latest), "DATABASE_URL").flatten();
                update!(latest {
                    pending_database_url: Some(current.unwrap_or_default())
                })
                .await?;
            }
            let mut kinds = BTreeMap::new();
            // Which of the removed ones were Secret. Nothing else says it afterwards.
            let mut secrets = Vec::new();
            let old = contents(&latest).to_owned();
            for input in changes {
                let known = contents(&latest)
                    .lines()
                    .any(|line| environment_key(line) == Some(input.key.as_str()));
                let secret = !latest.environment_config_keys.contains(&input.key);
                let changed = input.store(&mut latest).await?;
                if changed {
                    kinds.insert(input.key.as_str(), input.kind_of_change(known));
                    if input.remove && secret {
                        secrets.push(input.key.as_str());
                    }
                }
                if changed && !keys.contains(&input.key) {
                    keys.push(input.key.clone());
                }
            }
            if storage.is_none() && !kinds.is_empty() {
                let had = format!("{old}\n{}", before(&latest));
                Box::pin(super::storage::check_change(latest.team_id, &had, contents(&latest))).await?;
            }
            // An app that never ran uses nothing yet.
            if !kinds.is_empty() && (ready || latest.current_release_id.is_some()) {
                Box::pin(remember_lines(&mut latest, &old)).await?;
            }
            // One key alone does not say what the app will read.
            if !keep_own_database(&mut latest).await?
                && latest.pending_database_url.is_some()
                && (!ready || latest.database_network.is_none())
            {
                invalid!(key => "Finish database setup before changing DATABASE_URL.");
            }
            restart |= uncertain || switches_database(&latest);
            let queue = ready
                && changes
                    .iter()
                    .any(|input| input.remove || input.replacement().is_some());
            let names: Vec<&str> = changes.iter().map(|input| input.key.as_str()).collect();
            let names = diary_keys(&names);
            let removed = changes.iter().all(|input| input.remove);
            AuditLog::for_team(
                user,
                latest.team_id,
                "env.update",
                &latest.domain,
                if queue { "queued" } else { "succeeded" },
                Some(json!({
                    "site_id": latest.id, "key":names, "kinds": kinds, "removed":removed, "removed_secrets": secrets,
                    "restart":queue && restart, "restarted":false,
                })),
            )
            .await?;
            if !queue {
                // Its next setup or deploy brings them to the server.
                if !ready && latest.current_release_id.is_some() && !kinds.is_empty() {
                    update!(latest {
                        environment_id,
                        environment_restart: false,
                        environment_changes: keys,
                    })
                    .await?;
                }
                return Ok(latest);
            }
        } else {
            if latest.environment_error.is_some() {
                user.authorize(SitePolicy::update, &latest).await?;
            }
            if !ready || latest.environment_pending_at.is_some() {
                invalid!(key => "Wait for setup or the current environment update to finish.");
            }
            if latest.pending_database_url.is_some() && !keys.iter().any(|key| key == "DATABASE_URL") {
                keys.push("DATABASE_URL".to_owned());
                let same = contents(&latest).to_owned();
                Box::pin(remember_lines(&mut latest, &same)).await?;
            }
            AuditLog::for_team(
                user,
                latest.team_id,
                "env.update",
                &latest.domain,
                "queued",
                Some(json!({
                    "site_id": latest.id, "keys":keys, "key": diary_keys(&keys), "restart":restart, "restarted":false,
                })),
            )
            .await?;
        }
        // Something runs, and there is no way to try the new address on it.
        if latest.pending_database_url.is_some() && latest.release_unknown() {
            invalid!(key => "Sokmo does not know which release is live. Deploy the site before changing DATABASE_URL.");
        }
        if restart && !super::sites::may_restart(user).await? {
            invalid!(key => "Too many restarts. Try again in a minute.");
        }
        update!(latest {
            environment_id,
            environment_pending_at: laravel::now(),
            environment_claimed: false,
            environment_restart: restart,
            environment_error: None::<String>,
            environment_changes: keys,
        })
        .await?;
        job().dispatch().await?;
        Ok(latest)
    }))
    .await;
    if let Err(error) = &result
        && error.is::<db::AfterCommitError>()
    {
        Box::pin(job().dispatch_failed()).await?;
        invalid!(key => "Could not queue the update. Check the queue and retry.");
    }
    result
}

fn before(site: &Site) -> &str {
    site.environment_before.as_deref().map_or("", String::as_str)
}

/// Keeps the lines of `old` that are not in the environment any more. What earlier changes took out stays,
/// because none of them is in use yet. Call it before the change is in `environment_changes`: nothing kept
/// beside a change means that Sokmo did not see its start.
async fn remember_lines(site: &mut Site, old: &str) -> laravel::Result<()> {
    let first = site.environment_before.is_none();
    if first && !site.environment_changes.0.is_empty() {
        return Ok(());
    }
    let mut before = before(site).to_owned();
    let mut found = first;
    for line in old.lines() {
        let known = |text: &str| text.lines().any(|other| other == line);
        if environment_key(line).is_some() && !known(contents(site)) && !known(&before) {
            before.push_str(line);
            before.push('\n');
            found = true;
        }
    }
    if found {
        update!(site {
            environment_before: Some(before)
        })
        .await?;
    }
    Ok(())
}

/// How many old lines stay known: a whole pasted `.env` of 200 keys, twice.
const MOST_RETIRED: usize = 400;
const MOST_RETIRED_BYTES: usize = 256 * 1024;

/// The secret lines that `environment` had, with those that the new one drops. See [`Site::environment_retired`].
pub fn retired_by(site: &Site, environment: &str) -> Option<String> {
    let kept: BTreeSet<&str> = environment.lines().collect();
    with_retired(site, contents(site).lines().filter(|line| !kept.contains(line)))
}

fn with_retired<'a>(site: &Site, gone: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let old = site
        .environment_retired
        .as_deref()
        .map(String::as_str)
        .unwrap_or_default();
    let mut lines: Vec<&str> = old.lines().collect();
    for line in gone {
        if environment_key(line).is_some() && worth_hiding(line, &site.environment_config_keys) {
            lines.retain(|known| *known != line);
            lines.push(line);
        }
    }
    let mut room = MOST_RETIRED_BYTES;
    let newest = lines.iter().rev().take(MOST_RETIRED).take_while(|line| {
        let fits = line.len() < room;
        room = room.saturating_sub(line.len() + 1);
        fits
    });
    let first = lines.len() - newest.count();
    (first < lines.len()).then(|| lines[first..].join("\n"))
}

impl UpdateEnvironment {
    fn kind_of_change(&self, known: bool) -> KeyChange {
        match (self.remove, known) {
            (true, _) => KeyChange::Removed,
            (false, true) => KeyChange::Changed,
            (false, false) => KeyChange::New,
        }
    }

    async fn store(&self, site: &mut Site) -> laravel::Result<bool> {
        let mut config = site.environment_config_keys.0.clone();
        let environment = self.apply(contents(site), &mut config)?;
        let changed = environment != contents(site);
        if self.key == "DATABASE_URL" && site.database_server_id.is_some() {
            let replacement = if changed {
                let value = (!self.remove).then(|| self.replacement()).flatten();
                Some(value.unwrap_or_default().to_owned())
            } else {
                // The app has this address already, and the old login is still to close.
                let pending = site.pending_database_url.as_deref().cloned();
                pending.filter(|_| with_pending_url(site) == environment)
            };
            // The app is tried with it, and can print it also when that fails.
            let tried = replacement.as_deref().map(|value| format!("DATABASE_URL={value}"));
            update!(site {
                environment_retired: with_retired(site, tried.as_deref()),
                database_switch_open: site.database_switch_open && replacement.is_some(),
                pending_database_url: replacement,
            })
            .await?;
        } else {
            update!(site {
                environment_retired: retired_by(site, &environment),
                environment: environment.as_str(),
                environment_config_keys: config,
            })
            .await?;
        }
        Ok(changed)
    }

    fn replacement(&self) -> Option<&str> {
        self.value.as_deref().filter(|v| !v.trim().is_empty())
    }

    fn apply(&self, current: &str, config: &mut Vec<String>) -> laravel::Result<String> {
        let key = self.key.as_str();
        let exists = current.lines().any(|line| environment_key(line) == Some(key));
        let readable = config.contains(&self.key);
        if self.remove {
            config.retain(|name| name != key);
            return Ok(without_key(current, key));
        }
        let Some(value) = self.replacement() else {
            if exists && readable && self.kind.as_deref() == Some("secret") {
                config.retain(|name| name != key);
                return Ok(current.to_owned());
            }
            invalid!(value => "Enter a new value.");
        };
        let kind = match self.kind.as_deref() {
            Some("config") => EnvType::Config,
            Some("secret") => EnvType::Secret,
            Some(_) => invalid!("type" => "Choose Config or Secret."),
            None if exists && !readable => EnvType::Secret,
            None => default_type(key, value),
        };
        config.retain(|name| name != key);
        if kind == EnvType::Config {
            config.push(self.key.clone());
        }
        Ok(match &self.written {
            Some(written) => with_line(current, key, written),
            None => with_key(current, key, value),
        })
    }
}

pub(crate) async fn cancel_revoke(site: &mut Site) -> laravel::Result<()> {
    if site.pending_database_url.is_some() && site.database_revoking_at.is_some() {
        databases::cancel_revoke(site).await?;
    }
    Ok(())
}

/// Whether an app with this `environment` uses the site's database on another server.
async fn uses_own_database(site: &Site, environment: &str) -> laravel::Result<bool> {
    let Some(id) = site.database_server_id else {
        return Ok(false);
    };
    let Some(host) = Server::find(id).await? else {
        return Ok(false);
    };
    let own = OwnDatabase {
        kind: site.database_program(),
        name: site.database_name(),
        addresses: std::iter::once(host.ip_address)
            .chain(host.private_ip_address)
            .collect(),
    };
    let php = site.runtime == Runtime::Php;
    let used = own.is_used(environment, php);
    // Laravel before 11 reads `DATABASE_URL` without `DB_URL`.
    if used == Some(true) || own.is_in(environment, "DATABASE_URL", php) == Some(true) {
        return Ok(true);
    }
    let follows = last_line(environment, "DB_URL")
        .is_some_and(|value| value.trim_matches('"') == PHP_DATABASE_URL.trim_matches('"'));
    if used.is_none() && php && !follows && ["DB_URL", "DB_HOST"].iter().any(|key| has_value(environment, key)) {
        invalid!(key => "Sokmo cannot tell which database the app uses. Write the whole address in DB_URL first.");
    }
    Ok(false)
}

/// A new `DATABASE_URL` is a key like the others while something in the environment still leads to the
/// site's own database. Then no login ends. The caller holds the lock of the site.
async fn keep_own_database(site: &mut Site) -> laravel::Result<bool> {
    let Some(value) = site.pending_database_url.as_deref().cloned() else {
        return Ok(false);
    };
    let mut config = site.environment_config_keys.0.clone();
    let environment = with_url(contents(site), &mut config, &value);
    if !uses_own_database(site, &environment).await? {
        return Ok(false);
    }
    update!(site {
        environment_retired: retired_by(site, &environment),
        environment: environment.as_str(),
        environment_config_keys: config,
        pending_database_url: None::<String>,
        database_switch_open: false,
        database_login_open: false,
    })
    .await?;
    Ok(true)
}

/// Whether the running app has to work with a new `DATABASE_URL` before the old login ends.
pub(crate) fn switches_database(site: &Site) -> bool {
    site.pending_database_url.is_some() && site.current_release_id.is_some()
}

/// The environment with the address of another database. Doing it twice changes nothing.
fn with_database_url(environment: &str, config: &mut Vec<String>, value: &str) -> String {
    let changed = with_url(environment, config, value);
    // The other database has another authority, or none. With the same address it is already the right one.
    if changed == environment || !config.iter().any(|key| key == MYSQL_AUTHORITY) {
        return changed;
    }
    config.retain(|key| key != MYSQL_AUTHORITY);
    without_key(&changed, MYSQL_AUTHORITY)
}

fn with_url(environment: &str, config: &mut Vec<String>, value: &str) -> String {
    let mut environment = if value.is_empty() {
        without_key(environment, "DATABASE_URL")
    } else {
        with_key(environment, "DATABASE_URL", value)
    };
    config.retain(|key| key != "DATABASE_URL");
    // It would refer to nothing.
    let reference = format!("DB_URL={PHP_DATABASE_URL}");
    if value.is_empty() && environment.lines().any(|line| line == reference) {
        environment = without_key(&environment, "DB_URL");
        config.retain(|key| key != "DB_URL");
    }
    environment
}

/// What `.env` holds with the new `DATABASE_URL`.
pub(crate) fn with_pending_url(site: &Site) -> String {
    let value = site.pending_database_url.as_deref().map_or("", String::as_str);
    with_database_url(contents(site), &mut site.environment_config_keys.0.clone(), value)
}

/// `environment` as the server has to have it. An app that may use its new database keeps that address.
pub(crate) fn on_server(site: &Site, environment: &str) -> String {
    match site.pending_database_url.as_deref() {
        Some(url) if site.database_switch_open => {
            with_database_url(environment, &mut site.environment_config_keys.0.clone(), url)
        }
        _ => environment.to_owned(),
    }
}

pub(crate) async fn set_switch_open(site: &mut Site, open: bool) -> laravel::Result<()> {
    once(update!(site {
        database_switch_open: open
    }))
    .await?;
    Ok(())
}

/// The app uses the new address now, so nothing may write the old one again.
pub(crate) async fn keep_pending_url(site: &mut Site) -> laravel::Result<()> {
    let value = site.pending_database_url.as_deref().cloned().unwrap_or_default();
    modify(site, |current, config| Ok(with_database_url(current, config, &value))).await?;
    once(update!(site {
        database_switch_open: false,
        database_login_open: true,
    }))
    .await?;
    Ok(())
}

pub(crate) async fn replace_database_url(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    let (claimed, host) = boxed_transaction(async || {
        let mut latest = databases::lock_placement(site).await?;
        // Asked again: it was saved before the app started, and perhaps by an older panel.
        if keep_own_database(&mut latest).await? {
            return Ok((latest, None));
        }
        let host = databases::begin_revoke(&mut latest).await?;
        Ok((latest, Some(host)))
    })
    .await?;
    let Some(host) = host else {
        *site = claimed;
        return Ok(());
    };
    let result = async {
        let connection = remote.connect(&host).await?;
        if claimed.ssh_keys_version > claimed.ssh_keys_synced_version {
            super::site_keys::sync(remote, &claimed).await?;
        }
        databases::revoke(&connection, claimed.database_identity()).await
    }
    .await;
    *site = boxed_transaction(async || {
        let mut latest = databases::finish_revoke(&claimed, result.is_ok()).await?;
        if result.is_ok() {
            let value = claimed
                .pending_database_url
                .as_deref()
                .ok_or_else(|| laravel::abort(409))?;
            let mut config = latest.environment_config_keys.0.clone();
            let environment = with_database_url(contents(&latest), &mut config, value);
            update!(latest {
                database: "none",
                database_server_id: None::<u64>,
                environment_retired: retired_by(&latest, &environment),
                environment: environment.as_str(),
                environment_config_keys: config,
                pending_database_url: None::<String>,
            })
            .await?;
        }
        Ok(latest)
    })
    .await?;
    result
}

pub async fn add_baseline(site: &mut Site) -> laravel::Result<String> {
    let defaults = baseline(site, None);
    modify(site, |current, config| {
        config.retain(|key| current.lines().any(|line| environment_key(line) == Some(key)));
        // The defaults Sokmo writes are settings, not secrets: show them as Config so the owner
        // can read them. A key the owner had already set keeps the type they gave it.
        let present: Vec<&str> = current.lines().filter_map(environment_key).collect();
        for (key, _) in &defaults {
            if !present.contains(key) && !config.iter().any(|known| known == key) {
                config.push((*key).to_owned());
            }
        }
        Ok(with_missing(current, &defaults))
    })
    .await?;
    Ok(contents(site).to_owned())
}

/// Laravel PHP reads `DB_URL`. As a reference the password stays in one line, so a change of it reaches
/// both. The app's loader only knows the lines above, so it comes after `DATABASE_URL`.
const PHP_DATABASE_URL: &str = r#""${DATABASE_URL}""#;

/// The whole line, as [`set_address`] writes it.
pub(super) const PHP_ADDRESS_LINE: &str = r#"DB_URL="${DATABASE_URL}""#;

/// `config/database.php` of Laravel gives it to PHP as the authority that a server must have.
const MYSQL_AUTHORITY: &str = "MYSQL_ATTR_SSL_CA";

pub async fn set_database_url(site: &mut Site, url: &str) -> laravel::Result<()> {
    set_address(site, "DATABASE_URL", url).await
}

/// Writes the address of the site's own database into `key`.
pub(super) async fn set_address(site: &mut Site, key: &str, url: &str) -> laravel::Result<()> {
    let php = site.runtime == Runtime::Php;
    modify(site, |current, config| {
        config.retain(|name| name != key);
        let mut environment = with_key(current, key, url);
        if php {
            environment = with_authority_of(url, environment, config);
        }
        if !php || environment.lines().any(|line| environment_key(line) == Some("DB_URL")) {
            return Ok(environment);
        }
        config.push("DB_URL".to_owned());
        Ok(with_line(&environment, "DB_URL", PHP_DATABASE_URL))
    })
    .await
}

/// PHP reads the authority of MySQL and MariaDB from a line of its own and not from the address.
fn with_authority_of(url: &str, environment: String, config: &mut Vec<String>) -> String {
    let authority = ["mysql://", "mariadb://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .and_then(|url| url.split(['?', '&']).find_map(|option| option.strip_prefix("ssl-ca=")));
    let known = config.iter().any(|name| name == MYSQL_AUTHORITY);
    config.retain(|name| name != MYSQL_AUTHORITY);
    if let Some(file) = authority {
        config.push(MYSQL_AUTHORITY.to_owned());
        with_key(&environment, MYSQL_AUTHORITY, file)
    } else if known {
        without_key(&environment, MYSQL_AUTHORITY)
    } else {
        environment
    }
}

/// Writes the login of the site's own database into the keys that Laravel PHP reads without a `DB_URL`. `url` is the
/// same login as an address.
pub(super) async fn set_parts(site: &mut Site, address: IpAddr, password: &str, url: &str) -> laravel::Result<()> {
    let (host, name) = (address.to_string(), site.database_name());
    modify(site, |current, config| {
        let mut environment = current.to_owned();
        for (key, value) in [
            ("DB_HOST", host.as_str()),
            ("DB_USERNAME", &name),
            ("DB_PASSWORD", password),
        ] {
            if last_value(&environment, key).flatten().as_deref() != Some(value) {
                environment = with_key(&environment, key, value);
            }
        }
        config.retain(|key| key != "DB_PASSWORD");
        Ok(with_authority_of(url, environment, config))
    })
    .await
}

/// The `.env` every new site starts with (`ops/templates/README.md`). Keys the owner already set
/// are kept.
pub fn baseline(site: &Site, database_url: Option<&str>) -> Vec<(&'static str, String)> {
    let mut values = vec![
        ("APP_ENV", "production".to_owned()),
        ("APP_DEBUG", "false".to_owned()),
        ("APP_URL", format!("https://{}", site.domain)),
        ("LOG_CHANNEL", "stderr".to_owned()),
        ("CACHE_STORE", "database".to_owned()),
        ("QUEUE_CONNECTION", "database".to_owned()),
        ("SESSION_DRIVER", "database".to_owned()),
    ];
    let php = site.runtime == Runtime::Php;
    if site.database == "none" {
        values.retain(|(key, _)| !matches!(*key, "CACHE_STORE" | "QUEUE_CONNECTION" | "SESSION_DRIVER"));
        if php {
            // Laravel PHP itself falls back to a SQLite file that no release has.
            values.extend([
                ("CACHE_STORE", "file".to_owned()),
                ("QUEUE_CONNECTION", "sync".to_owned()),
                ("SESSION_DRIVER", "file".to_owned()),
            ]);
        }
        return values;
    }
    if let Some(file) = site.database_file() {
        // The whole path: every release has a folder of its own, and the file is in none of them.
        match site.runtime {
            Runtime::Php => values.extend([("DB_CONNECTION", "sqlite".to_owned()), ("DB_DATABASE", file)]),
            Runtime::Rust => values.push(("DATABASE_URL", format!("sqlite://{file}?mode=rwc"))),
            Runtime::Go => values.push(("DATABASE_URL", format!("sqlite://{file}"))),
        }
        return values;
    }
    if php {
        values.push(("DB_CONNECTION", site.database_program().connection().to_owned()));
    }
    if let Some(url) = database_url {
        values.push(("DATABASE_URL", url.to_owned()));
    }
    values
}

/// Adds each key the environment does not have yet.
pub fn with_missing(environment: &str, values: &[(&str, String)]) -> String {
    let present: Vec<&str> = environment.lines().filter_map(environment_key).collect();
    let mut environment = environment.to_owned();
    for (key, value) in values {
        if !present.contains(key) {
            environment = with_key(&environment, key, value);
        }
    }
    environment
}

/// Writes the site's `.env` to `shared/.env` (mode 600, as the site's own user).
///
/// The first deploy generates `APP_KEY` on the server, where the panel's copy does not have it. So
/// before writing, a copy without `APP_KEY` first takes the server's: writing without it would make
/// the next deploy generate a new key, and the app could no longer read what it encrypted.
pub async fn push(connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    // Boxed: every caller (setup, deploy, the environment job) awaits this large future inside
    // its own, and debug builds overflow the worker thread's stack without it.
    Box::pin(push_inner(connection, site)).await
}

async fn push_inner(connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    take_app_key(connection, site).await?;
    write(connection, site, &on_server(site, contents(site))).await
}

pub(crate) fn app_key_saved(site: &Site) -> bool {
    has_value(contents(site), "APP_KEY")
}

/// Whether the panel holds another key than the server, or may: its last change did not finish yet.
pub(crate) fn app_key_changing(site: &Site) -> bool {
    app_key_saved(site)
        && (site.environment_pending_at.is_some()
            || site.environment_error.is_some()
            || site.setup_status != SetupStatus::Ok)
        && site.environment_changes.0.iter().any(|key| key == "APP_KEY")
}

/// Takes the key of each live site that the panel has none of. A deploy does this too, but some sites are
/// deployed once and then left alone. The rest waits for the next upkeep when the connection broke or the
/// server is slow, because other upkeep comes after this.
pub async fn take_app_keys(connection: &Connection, server: &Server) -> laravel::Result<()> {
    let sites = Site::query()
        .filter(Site::server_id.eq(server.id) & Site::current_release_id.is_not_null())
        .order_by(Site::id)
        .get()
        .await?;
    let end = laravel::now().plus(TAKE_KEYS_MINUTES.minutes());
    for mut site in sites {
        if site.removing() || app_key_saved(&site) {
            continue;
        }
        if laravel::now() > end {
            break;
        }
        if let Err(error) = Box::pin(take_app_key(connection, &mut site)).await {
            tracing::warn!(site_id = site.id, %error, "could not save the app key");
            if error.is::<NoAnswer>() {
                break;
            }
        }
    }
    Ok(())
}

const TAKE_KEYS_MINUTES: i64 = 5;

/// The connection broke, or ssh gave up on the server.
#[derive(Debug, thiserror::Error)]
#[error("The server did not answer. The environment was left unchanged.")]
pub(crate) struct NoAnswer;

pub(crate) async fn take_app_key(connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    if !app_key_saved(site) {
        let read = commands::capture(
            &*connection.runner,
            &commands::read_app_key(&site.target()?, connection.agent()),
        )
        .await
        .map_err(|error| {
            if error.is::<sokmo_engine::RunnerError>() {
                NoAnswer.into()
            } else {
                error
            }
        })?;
        if read.disconnected {
            return Err(NoAnswer.into());
        }
        if !read.succeeded {
            return Err(laravel::Error::msg(
                "Could not read APP_KEY. The environment was left unchanged.",
            ));
        }
        let key = read
            .lines
            .iter()
            .rev()
            .find_map(|line| line.strip_prefix("APP_KEY="))
            .filter(|key| !key.trim().is_empty());
        if let Some(key) = key {
            modify(site, |current, config| {
                if has_value(current, "APP_KEY") {
                    return Ok(current.to_owned());
                }
                config.retain(|name| name != "APP_KEY");
                Ok(with_key(current, "APP_KEY", key.trim()))
            })
            .await?;
        }
    }
    Ok(())
}

/// The connection broke while `.env` was on its way. Its text is ours, so it can be shown.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct EnvCutOff(&'static str);

/// Somebody changed the `.env` on the server, and it is still as it was.
#[derive(Debug, thiserror::Error)]
#[error("{ENV_NOT_KNOWN}")]
pub(crate) struct EnvNotKnown;

/// Writes `environment` as it is, so [`take_app_key`] comes first.
pub(crate) async fn write(connection: &Connection, site: &Site, environment: &str) -> laravel::Result<()> {
    let command = env_write_command(&connection.target, &site.target()?, environment)?;
    send(connection, &command).await
}

/// The same, but only over one of `known`: anything else fails with [`EnvNotKnown`].
pub(crate) async fn replace(
    connection: &Connection,
    site: &Site,
    environment: &str,
    known: &[&str],
) -> laravel::Result<()> {
    let command = env_replace_command(&connection.target, &site.target()?, environment, known)?;
    send(connection, &command).await
}

async fn send(connection: &Connection, command: &RemoteCommand) -> laravel::Result<()> {
    let written = commands::capture(&*connection.runner, command).await?;
    let says = |words: &str| !written.succeeded && written.lines.iter().any(|line| line == words);
    if says(ENV_NOT_KNOWN) {
        return Err(EnvNotKnown.into());
    }
    if written.disconnected {
        return Err(EnvCutOff(
            "The connection to the server broke while saving. Its .env is whole: the old one, or the new one already. \
             Retry to be sure.",
        )
        .into());
    }
    if says(ENV_NOT_REPLACED) {
        return Err(EnvCutOff(ENV_NOT_REPLACED).into());
    }
    if !written.succeeded {
        return Err(laravel::Error::msg(format!(
            "Writing shared/.env failed with {}: {}",
            written.exit,
            written.last_line()
        )));
    }

    Ok(())
}

/// The scheme and what comes before the host, the host, and the rest.
fn split_host(url: &str) -> Option<(&str, &str, &str)> {
    let start = url.find("://")? + 3;
    let end = url[start..]
        .find(['/', ':', '?', '#'])
        .map_or(url.len(), |at| start + at);
    (end > start && !url[start..].contains('@')).then(|| (&url[..start], &url[start..end], &url[end..]))
}

fn app_url(site: &Site) -> Option<String> {
    contents(site)
        .lines()
        .rev()
        .find(|line| environment_key(line) == Some("APP_URL"))
        .and_then(|line| line.split_once('='))
        .map(|(_, value)| unquote(value.trim()))
        .filter(|value| !value.is_empty())
}

/// The host in the saved `APP_URL`.
pub(crate) fn app_url_host(site: &Site) -> Option<String> {
    let url = app_url(site)?;
    Some(
        split_host(&url)
            .map_or(url.as_str(), |(_, host, _)| host)
            .to_ascii_lowercase(),
    )
}

/// The site's `.env` with `host` in `APP_URL`. Its path stays.
pub(crate) fn with_app_url_host(site: &Site, host: &str) -> String {
    let url = app_url(site).as_deref().and_then(split_host).map_or_else(
        || format!("https://{host}"),
        |(before, _, after)| format!("{before}{host}{after}"),
    );
    with_key(contents(site), "APP_URL", &url)
}

fn has_value(environment: &str, key: &str) -> bool {
    environment.lines().any(|line| {
        environment_key(line) == Some(key) && line.split_once('=').is_some_and(|(_, value)| !value.trim().is_empty())
    })
}

pub fn with_key(environment: &str, key: &str, value: &str) -> String {
    with_line(environment, key, &quote(value))
}

fn with_line(environment: &str, key: &str, written: &str) -> String {
    let line = format!("{key}={written}");
    let mut replaced = false;

    let mut lines: Vec<String> = environment
        .lines()
        .map(|existing| {
            if environment_key(existing) == Some(key) {
                replaced = true;
                line.clone()
            } else {
                existing.to_owned()
            }
        })
        .collect();

    if !replaced {
        lines.push(line);
    }

    lines.join("\n") + "\n"
}

pub fn without_key(environment: &str, key: &str) -> String {
    let lines: Vec<&str> = environment
        .lines()
        .filter(|line| environment_key(line) != Some(key))
        .collect();

    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}

/// Quotes values with spaces or `#` so the app's dotenv parser reads them whole...
fn quote(value: &str) -> String {
    if value.contains([' ', '#', '"']) {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_names_and_credential_urls_default_to_secret() {
        for key in [
            "APP_KEY",
            "key_id",
            "api_SeCreT",
            "TOKEN",
            "PASSWORD",
            "DB_PASS",
            "passwd",
            "PRIVATE",
            "CREDENTIALS",
            "auth",
            "SALT",
            "SENTRY_DSN",
            "database_url",
            "REDIS_URL",
        ] {
            assert_eq!(default_type(key, "test"), EnvType::Secret, "{key}");
        }
        for url in ["https://me:p%40ss@host", "redis://:pass@host", "https://user@host"] {
            assert_eq!(default_type("proxy_url", url), EnvType::Secret);
        }
        assert_eq!(default_type("APP_URL", "https://example.test/@team"), EnvType::Config);
        assert_eq!(default_type("APP_ENV", "production"), EnvType::Config);
    }

    /// The page has the same list, and its test reads the same file.
    #[test]
    fn a_key_that_a_service_made_for_the_browser_is_no_secret() {
        let names: BTreeMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../tests/fixtures/browser-names.json")).unwrap();
        for (list, kind) in [("public", EnvType::Config), ("private", EnvType::Secret)] {
            for name in &names[list] {
                assert_eq!(default_type(&format!("VITE_{name}"), "abc"), kind, "{name}");
                if kind == EnvType::Config && name.contains("KEY") {
                    assert_eq!(
                        default_type(name, "abc"),
                        EnvType::Secret,
                        "{name} is not for the browser"
                    );
                }
            }
        }
        // What the services themselves call secret.
        for value in ["sk_live_1", "rk_live_1", "sk.1"] {
            assert_eq!(default_type("VITE_STRIPE_KEY", value), EnvType::Secret);
            assert_eq!(default_type("VITE_MAPBOX_TOKEN", value), EnvType::Secret);
        }
    }

    #[test]
    fn the_allowlist_controls_listing_and_literal_reveals() {
        let environment = "APP_ENV=private\nREGION=west\n";
        assert_eq!(read_config(environment, &[], "APP_ENV"), None);
        let config = vec!["REGION".to_owned()];
        let keys = environment
            .lines()
            .filter_map(environment_key)
            .map(|key| metadata(key.into(), &config))
            .collect();
        let list = sokmo_mcp::EnvList { keys };
        assert_eq!(
            serde_json::json!(list),
            serde_json::json!({"keys": [
                {"key":"APP_ENV","type":"secret"}, {"key":"REGION","type":"config"}
            ]})
        );
        assert_eq!(read_config(environment, &config, "APP_ENV"), None);
        assert_eq!(read_config(environment, &config, "REGION").as_deref(), Some("west"));
        assert_eq!(read_config(environment, &config, "MISSING"), None);
    }

    #[test]
    fn changing_access_never_exposes_the_previous_secret() -> laravel::Result<()> {
        let mut config = Vec::new();
        let mut change = UpdateEnvironment {
            key: "COLOR".into(),
            value: None,
            kind: Some("config".into()),
            remove: false,
            restart: false,
            written: None,
        };
        let legacy = "COLOR=private\n";
        assert!(change.apply(legacy, &mut config).is_err());
        assert!(config.is_empty());
        change.kind = None;
        change.value = Some("new-private".into());
        let replaced = change.apply(legacy, &mut config)?;
        assert!(config.is_empty());
        change.kind = Some("config".into());
        change.value = Some("green".into());
        let public = change.apply(&replaced, &mut config)?;
        assert_eq!(public, "COLOR=green\n");
        assert_eq!(config, ["COLOR"]);
        change.kind = Some("secret".into());
        change.value = None;
        assert_eq!(change.apply(&public, &mut config)?, public);
        assert!(config.is_empty());
        Ok(())
    }

    #[test]
    fn config_round_trips_literal_values() {
        for value in [r#"a "quote" and \ slash"#, "one#two", "${APP_KEY}", "a=b", r#"a\\b"#] {
            assert_eq!(unquote(&quote(value)), value);
        }
    }

    #[test]
    fn only_the_host_of_a_url_is_split_off() {
        assert_eq!(
            split_host("https://shop.example.com"),
            Some(("https://", "shop.example.com", ""))
        );
        assert_eq!(
            split_host("http://shop.example.com:8080/app?x=1"),
            Some(("http://", "shop.example.com", ":8080/app?x=1"))
        );
        for odd in ["", "shop.example.com", "https://", "https://me:pass@shop.example.com"] {
            assert_eq!(split_host(odd), None, "{odd}");
        }
    }

    #[test]
    fn only_settings_that_look_like_settings_are_plain() {
        let environment = "APP_ENV=production\nAPP_NAME=\"Acme Shop\"\nSTRIPE_KEY=sk\nAPP_URL=https://me:pass@shop.test\n\
                           LOG_LEVEL=\nMAIL_MAILER=\"a#b\"\n";
        let found: Vec<_> = plain(environment).collect();
        assert_eq!(
            found,
            [("APP_ENV", "production"), ("APP_NAME", "Acme Shop"), ("LOG_LEVEL", "")]
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
        );
    }

    #[test]
    fn the_diary_names_a_few_keys_and_counts_the_rest() {
        assert_eq!(diary_keys(&["A", "B"]), "A, B");
        let many: Vec<String> = (1..=11).map(|n| format!("K{n}")).collect();
        assert_eq!(diary_keys(&many), "K1, K2, K3, K4, K5, K6, K7, K8 and 3 more");
    }

    #[test]
    fn missing_keys_are_added_and_set_keys_kept() {
        let environment = with_missing(
            "APP_DEBUG=true\nSTRIPE_KEY=sk\n",
            &[("APP_ENV", "production".to_owned()), ("APP_DEBUG", "false".to_owned())],
        );
        assert_eq!(environment, "APP_DEBUG=true\nSTRIPE_KEY=sk\nAPP_ENV=production\n");
        assert!(has_value("APP_KEY=base64:abc\n", "APP_KEY"));
        assert!(!has_value("APP_KEY=\n", "APP_KEY"));
    }
}
