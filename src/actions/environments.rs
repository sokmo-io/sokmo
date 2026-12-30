//! A site's `.env`: the panel keeps the source copy (encrypted in `sites.environment`) and writes it
//! to `shared/.env` on the server.

mod database_address;
mod queue;
mod way_back;
mod write;

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use laravel::validation::{InvalidInput, invalid};
use regex::Regex;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sokmo_engine::{ENV_KEY_MOVED, ENV_NOT_KNOWN, app_key_command, env_replace_command, env_write_command};
use sokmo_mcp::{EnvKey, EnvType};

use super::database_logins::OwnDatabase;
use super::{baseline, databases};
use crate::jobs::PushEnvironment;
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, KeyChange, Runtime, Server, SetupStatus, Site, SitePolicy,
    SiteStatus, StorageConnection, User, environment_key,
};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::app_key::{self, Given};
use crate::support::dotenv::{self, Names, Reading, quote};
use crate::support::redact::worth_hiding;
use crate::support::writes::{boxed_transaction, once};

pub(crate) use database_address::{all_in_use, before_address, note_address};
use database_address::{with_database_url, with_url};
use queue::waits_for_restart;
pub use queue::{Queue, failed_store, queue};
pub(super) use queue::{is_blank, queue_in, uses_own_file, writes_to_own_database};
pub(crate) use way_back::{close_own_login, open_own_login};
pub(super) use write::{WriteFailure, send};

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
    /// The person knows what the app cannot read any more with another `APP_KEY`. It is the `app_key_revision` that
    /// came with the question, so it counts only for the key that the question was about.
    #[serde(default)]
    pub replace_app_key: Option<Uuid>,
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
    for (key, value) in plain(contents(site), site.runtime) {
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
    plain(contents(site), site.runtime)
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

fn plain(environment: &str, runtime: Runtime) -> impl Iterator<Item = (String, String)> {
    let mut seen = BTreeSet::new();
    environment.lines().filter_map(move |line| {
        let key = environment_key(line).filter(|key| PLAIN_KEYS.contains(key) && seen.insert(*key))?;
        let value = unquote(raw_value(environment, key, runtime)?);
        looks_like_setting(&value).then(|| (key.to_owned(), value))
    })
}

fn looks_like_setting(value: &str) -> bool {
    value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b" ._:/-".contains(&byte))
}

/// Turns the chosen Secret settings into Config without a new value. Only the ones
/// [`plain_settings`] offers; every other secret still needs a new value first.
pub async fn show_settings(user: &User, site: &Site, chosen: &[String]) -> laravel::Result<Vec<String>> {
    let mut site = site.clone();
    let mut shown = Vec::new();
    let runtime = site.runtime;
    modify(&mut site, |current, config| {
        for (key, _) in plain(current, runtime) {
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

pub(super) fn raw_values<'a>(environment: &'a str, key: &str) -> impl DoubleEndedIterator<Item = &'a str> {
    environment
        .lines()
        .filter(move |line| environment_key(line) == Some(key))
        .filter_map(|line| line.split_once('=').map(|(_, raw)| raw))
}

/// PHP-only readers always use the last assignment.
pub(super) fn last_value(environment: &str, key: &str) -> Option<Option<String>> {
    value_in(environment, key, Runtime::Php)
}

pub(super) fn raw_value<'a>(environment: &'a str, key: &str, runtime: Runtime) -> Option<&'a str> {
    sokmo_engine::look::effective(runtime.into(), raw_values(environment, key)).map(str::trim)
}

/// What the app reads for a key: `Some(None)` when it is made of others, which only a loader of `.env` can say.
pub(super) fn value_in(environment: &str, key: &str, runtime: Runtime) -> Option<Option<String>> {
    let mut value = raw_value(environment, key, runtime)?;
    if value.trim_matches('"') == PHP_DATABASE_URL.trim_matches('"') {
        // A loader fills in the newest one above the line.
        let at = value.as_ptr() as usize - environment.as_ptr() as usize;
        value = raw_value(&environment[..at], "DATABASE_URL", Runtime::Php)
            .or_else(|| raw_value(environment, "DATABASE_URL", runtime))?;
    }
    let known = !has_reference(value, true);
    Some(known.then(|| Reading::of(value, |_| None, Names::InBraces).literal))
}

/// Read only the literal line we wrote. A dotenv loader could expand references to other secrets.
pub async fn config_value(user: &User, site: &Site, key: &str) -> laravel::Result<Option<String>> {
    rate_limit::attempt(&format!("environment:reveal:{}", user.id), Limit::per_minute(30)).await??;
    Ok(read_config(
        contents(site),
        &site.environment_config_keys,
        key,
        site.runtime,
    ))
}

fn read_config(environment: &str, config: &[String], key: &str, runtime: Runtime) -> Option<String> {
    if !config.iter().any(|name| name == key) {
        return None;
    }
    raw_value(environment, key, runtime).map(dotenv::shown)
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
        || super::site_changes::running(site.id).await?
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

/// What the changed lines mean for the site's own database and its tunnel, which ended at `tunnel` before. `before` is
/// the site without them.
async fn follow_database(site: &mut Site, before: &Site, tunnel: Option<IpAddr>) -> laravel::Result<()> {
    // One key alone does not say what the app will read.
    if !way_back::keep_or_wait(site, before).await?
        && site.pending_database_url.is_some()
        && (site.setup_status != SetupStatus::Ok || site.database_network.is_none())
    {
        invalid!(key => "Finish database setup before changing DATABASE_URL.");
    }
    super::site_keys::tunnel_may_change(site, tunnel).await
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
        if let Some(reason) = latest.finish_removal() {
            invalid!(key => reason);
        }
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
        let at_first = latest.clone();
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
            let tunnel = Box::pin(databases::tunnel_address(&latest)).await?;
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
                let current = value_in(contents(&latest), "DATABASE_URL", latest.runtime).flatten();
                update!(latest {
                    pending_database_url: Some(current.unwrap_or_default())
                })
                .await?;
            }
            let mut noted = Noted::default();
            let old = contents(&latest).to_owned();
            for input in changes {
                input.check_app_key(&latest)?;
                let known = contents(&latest)
                    .lines()
                    .any(|line| environment_key(line) == Some(input.key.as_str()));
                let secret = !latest.environment_config_keys.contains(&input.key);
                let changed = input.store(&mut latest).await?;
                let secret = (secret, !latest.environment_config_keys.contains(&input.key));
                noted.add(input, known, changed, secret);
                if changed && !keys.contains(&input.key) {
                    keys.push(input.key.clone());
                }
            }
            super::horizon::check_change(&latest, &old)?;
            let Noted { kinds, secrets, types } = noted;
            if storage.is_none() && !kinds.is_empty() {
                let had = format!("{old}\n{}", before(&latest));
                Box::pin(super::storage::check_change(latest.team_id, &had, contents(&latest))).await?;
            }
            // An app that never ran uses nothing yet.
            if !kinds.is_empty() && (ready || latest.current_release_id.is_some()) {
                Box::pin(remember_lines(&mut latest, &old)).await?;
            }
            Box::pin(follow_database(&mut latest, &at_first, tunnel)).await?;
            restart |= at_first.database_switch_open || switches_database(&latest);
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
                    "types": types,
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
pub(super) async fn remember_lines(site: &mut Site, old: &str) -> laravel::Result<()> {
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
        let key = environment_key(line);
        if key == Some(APP_KEY) || key.is_some() && worth_hiding(line, &site.environment_config_keys) {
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

/// What the Diary keeps of one change: names, and never a value.
#[derive(Default)]
struct Noted<'a> {
    kinds: BTreeMap<&'a str, KeyChange>,
    /// Which of the removed ones were Secret. Nothing else says it afterwards.
    secrets: Vec<&'a str>,
    /// Those that became Secret or Config.
    types: Vec<&'a str>,
}

impl<'a> Noted<'a> {
    /// `known`: the key was there before. `secret` is before and now.
    fn add(&mut self, input: &'a UpdateEnvironment, known: bool, changed: bool, secret: (bool, bool)) {
        let key = input.key.as_str();
        if changed {
            self.kinds.insert(key, input.kind_of_change(known));
            if input.remove && secret.0 {
                self.secrets.push(key);
            }
        }
        if known && !input.remove && secret.0 != secret.1 {
            self.types.push(key);
        }
    }
}

impl UpdateEnvironment {
    fn kind_of_change(&self, known: bool) -> KeyChange {
        match (self.remove, known) {
            (true, _) => KeyChange::Removed,
            (false, true) => KeyChange::Changed,
            (false, false) => KeyChange::New,
        }
    }

    /// Another key makes what the app encrypted unreadable, so a key that Sokmo knows goes only when a person says so.
    fn check_app_key(&self, site: &Site) -> laravel::Result<()> {
        let revision = app_key_revision(site);
        if self.key != APP_KEY || self.remove || self.replace_app_key == Some(revision) {
            return Ok(());
        }
        let Some(written) = self.after_the_equals() else {
            return Ok(());
        };
        if knows_another_app_key(site, &written) {
            let question = "Sokmo knows another APP_KEY of this site. Confirm that the new one replaces it.";
            return Err(InvalidInput::new()
                .with("replace_app_key", question)
                .with("app_key_revision", revision.to_string())
                .into());
        }
        Ok(())
    }

    async fn store(&self, site: &mut Site) -> laravel::Result<bool> {
        let mut config = site.environment_config_keys.0.clone();
        let environment = self.apply(contents(site), &mut config, site.runtime)?;
        let changed = environment != contents(site);
        if self.key == APP_KEY && (self.remove || self.replacement().is_some()) {
            update!(site {
                app_key_kept_at: site.app_key_kept_at.filter(|_| self.remove),
                app_key_replaces: self.given_up(site),
                app_key_revision: laravel::str::uuid(),
            })
            .await?;
        }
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

    /// The keys that the server may lose for this one: what [`Self::check_app_key`] asked about, together with those
    /// of a change that did not reach the server yet.
    fn given_up(&self, site: &Site) -> Option<String> {
        let written = self.after_the_equals().filter(|_| !self.remove)?;
        let mut keys: Vec<String> = given_up(site).map(str::to_owned).collect();
        if let Some(known) = known_app_key(site).filter(|_| knows_another_app_key(site, &written)) {
            let known = hash(&known);
            keys.retain(|key| *key != known);
            keys.push(known);
        }
        (!keys.is_empty()).then(|| keys.join(" "))
    }

    /// No key begins or ends with a space, and with one it would be another key.
    fn replacement(&self) -> Option<&str> {
        let value = self.value.as_deref().filter(|v| !v.trim().is_empty())?;
        Some(if self.key == APP_KEY { value.trim() } else { value })
    }

    /// The value as it goes into `.env`.
    fn after_the_equals(&self) -> Option<String> {
        let value = self.replacement()?;
        let written = self.written.as_ref().filter(|_| self.value.as_deref() == Some(value));
        Some(written.cloned().unwrap_or_else(|| quote(value)))
    }

    fn apply(&self, current: &str, config: &mut Vec<String>, runtime: Runtime) -> laravel::Result<String> {
        let key = self.key.as_str();
        let selected = raw_value(current, key, runtime);
        let exists = selected.is_some();
        let readable = config.contains(&self.key);
        if self.remove {
            config.retain(|name| name != key);
            return Ok(without_key(current, key));
        }
        let Some((value, written)) = self.replacement().zip(self.after_the_equals()) else {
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
        let shown = selected
            .filter(|raw| readable && kind == EnvType::Config && self.written.is_none() && dotenv::shown(raw) == value);
        // Another line can use an earlier copy, so all of them stay as they are.
        let twice = raw_values(current, key).nth(1).is_some();
        let broken = runtime == Runtime::Php && raw_values(current, key).any(dotenv::php_multiline);
        if twice && shown.is_some() && !broken {
            return Ok(current.to_owned());
        }
        let Some(line) = self.for_app(current, shown, value, written, runtime) else {
            invalid!(value => format!("{key} ends in a backslash or a double quote, and Laravel for Go can’t read that. Use a value with another last character."));
        };
        Ok(with_line(current, key, &line))
    }

    /// What stands after the `=` in the end. `None` when Laravel for Go cannot read the value.
    fn for_app(
        &self,
        current: &str,
        shown: Option<&str>,
        value: &str,
        mut written: String,
        runtime: Runtime,
    ) -> Option<String> {
        let key = self.key.as_str();
        let above = |name: &str| {
            let keys = current.lines().map(environment_key);
            keys.take_while(|found| *found != Some(key))
                .any(|found| found == Some(name))
        };
        // Somebody saved a line from before as it was, so the app gets what it got.
        if let Some(raw) = shown {
            if raw == value && dotenv::is_for_loader(value, runtime, above) {
                return Some(value.to_owned());
            }
            // An apostrophe leaves no way to show the single quotes around a literal reference.
            if value.contains('\'') && dotenv::literal_reference(raw, value) {
                written = raw.to_owned();
            }
        }
        match runtime {
            Runtime::Php => Some(dotenv::for_php(written)),
            Runtime::Rust => Some(written),
            Runtime::Go => {
                let line = dotenv::for_go(value, written.clone())?;
                // `with_url` writes this one again later, always in the usual form.
                (key != "DATABASE_URL" || line == written).then_some(line)
            }
        }
    }
}

pub(crate) async fn cancel_revoke(site: &mut Site) -> laravel::Result<()> {
    if site.pending_database_url.is_some() && site.database_revoking_at.is_some() {
        databases::cancel_revoke(site).await?;
    }
    Ok(())
}

/// The site's database, with every address where the app can reach it.
pub(super) async fn own_database(site: &Site) -> laravel::Result<Option<OwnDatabase>> {
    let here = site.database_server_id.is_none();
    let host = Server::find(site.database_server_id.unwrap_or(site.server_id)).await?;
    Ok(host.map(|host| OwnDatabase {
        kind: site.database_program(),
        name: site.database_name(),
        addresses: here
            .then_some(Ipv4Addr::LOCALHOST.into())
            .into_iter()
            .chain([host.ip_address])
            .chain(host.private_ip_address)
            .collect(),
    }))
}

/// Whether an app with this `environment` uses the site's database on another server.
async fn uses_own_database(site: &Site, environment: &str) -> laravel::Result<bool> {
    if site.database_server_id.is_none() {
        return Ok(false);
    }
    let Some(own) = own_database(site).await? else {
        return Ok(false);
    };
    let php = site.runtime == Runtime::Php;
    let used = own.is_used(environment, site.runtime);
    // Laravel before 11 reads `DATABASE_URL` without `DB_URL`.
    if used == Some(true) || own.is_in(environment, "DATABASE_URL", site.runtime) == Some(true) {
        return Ok(true);
    }
    let follows = raw_value(environment, "DB_URL", site.runtime)
        .is_some_and(|value| value.trim_matches('"') == PHP_DATABASE_URL.trim_matches('"'));
    if used.is_none() && php && !follows && ["DB_URL", "DB_HOST"].iter().any(|key| php_has_value(environment, key)) {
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
    let environment = with_url(contents(site), &mut config, &value, site.runtime);
    if !uses_own_database(site, &environment).await? {
        return Ok(false);
    }
    let left = site.database_login_open;
    update!(site {
        environment_retired: retired_by(site, &environment),
        environment: environment.as_str(),
        environment_config_keys: config,
        pending_database_url: None::<String>,
        database_switch_open: false,
        database_login_open: false,
    })
    .await?;
    if left {
        // The SSH tunnel leads there again.
        Box::pin(super::site_keys::placement_changed(site)).await?;
    }
    Ok(true)
}

/// Whether the running app has to work with a new `DATABASE_URL` before the old login ends.
pub(crate) fn switches_database(site: &Site) -> bool {
    site.pending_database_url.is_some() && site.current_release_id.is_some()
}

/// What `.env` holds with the new `DATABASE_URL`.
pub(crate) fn with_pending_url(site: &Site) -> String {
    let value = site.pending_database_url.as_deref().map_or("", String::as_str);
    let own = databases::own_authority(site);
    with_database_url(
        contents(site),
        &mut site.environment_config_keys.0.clone(),
        value,
        own.as_deref(),
        site.runtime,
    )
}

/// `environment` as the server has to have it. An app that may use its new database keeps that address.
pub(crate) fn on_server(site: &Site, environment: &str) -> String {
    match site.pending_database_url.as_deref() {
        Some(url) if site.database_switch_open => {
            let own = databases::own_authority(site);
            with_database_url(
                environment,
                &mut site.environment_config_keys.0.clone(),
                url,
                own.as_deref(),
                site.runtime,
            )
        }
        _ => environment.to_owned(),
    }
}

pub(crate) async fn begin_switch(site: &mut Site) -> laravel::Result<()> {
    once(update!(site {
        database_switch_open: true
    }))
    .await?;
    Ok(())
}

/// The app uses the new address now, so nothing may write the old one again.
pub(crate) async fn keep_pending_url(site: &mut Site) -> laravel::Result<()> {
    let value = site.pending_database_url.as_deref().cloned().unwrap_or_default();
    let own = databases::own_authority(site);
    let runtime = site.runtime;
    modify(site, |current, config| {
        Ok(with_database_url(current, config, &value, own.as_deref(), runtime))
    })
    .await?;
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
        // Without an app that has another database, the next setup makes the login again when no answer comes.
        if !latest.database_login_open {
            update!(latest {
                database_login_unsure: true
            })
            .await?;
        }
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
        let mut latest = databases::finish_revoke(&claimed, result.is_ok().then_some(&Default::default())).await?;
        if result.is_ok() {
            let value = claimed
                .pending_database_url
                .as_deref()
                .ok_or_else(|| laravel::abort(409))?;
            let mut config = latest.environment_config_keys.0.clone();
            let own = databases::own_authority(&latest);
            let environment = with_database_url(contents(&latest), &mut config, value, own.as_deref(), latest.runtime);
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

/// Returns the text of the first `.env`. A key that waits for its one write stays out of it, because only [`put`]
/// compares that key with the one on the server.
pub async fn add_baseline(site: &mut Site) -> laravel::Result<String> {
    let defaults = baseline::values(site, None);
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
    let environment = contents(site);
    Ok(if site.app_key_replaces.is_some() {
        without_key(environment, APP_KEY)
    } else {
        environment.to_owned()
    })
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
pub async fn push(connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    // Boxed: every caller (setup, deploy, the environment job) awaits this large future inside
    // its own, and debug builds overflow the worker thread's stack without it.
    Box::pin(put(connection, site, None, whole))
        .await
        .map_err(NotSaved::into_error)
}

/// All that the server has to have now.
pub(crate) fn whole(site: &Site) -> String {
    on_server(site, contents(site))
}

const APP_KEY: &str = "APP_KEY";

pub(crate) fn has_app_key(site: &Site) -> bool {
    app_key(contents(site), site.runtime).is_some()
}

/// The app key in the text of a `.env` that the panel wrote.
fn app_key(environment: &str, runtime: Runtime) -> Option<String> {
    // Not trimmed: the space tells a comment from a value.
    let read = read_app_key(sokmo_engine::look::effective(
        runtime.into(),
        raw_values(environment, APP_KEY),
    )?);
    // Behind an empty first line an app on Rust does not find its key. It is still the one to keep.
    let behind = || raw_values(environment, APP_KEY).find_map(read_app_key);
    read.or_else(|| behind().filter(|_| runtime == Runtime::Rust))
}

/// The panel knows what it meant with a line of its own, also when the loaders of the apps do not agree about it.
fn read_app_key(raw: &str) -> Option<String> {
    match app_key::read(raw) {
        Given::Key(key) => Some(key),
        Given::Nothing => None,
        Given::Unsure => Some(literal(raw)).filter(|key| app_key::is_key(key)),
    }
}

/// The value without its quotes.
fn literal(raw: &str) -> String {
    let raw = raw.trim();
    let single = raw.strip_prefix('\'').and_then(|value| value.strip_suffix('\''));
    single.map_or_else(|| unquote(raw), str::to_owned)
}

/// The lines with a key that the panel had before, the newest last.
fn left_app_keys(site: &Site) -> impl DoubleEndedIterator<Item = &str> {
    let retired = site.environment_retired.as_deref().map_or("", String::as_str);
    before(site)
        .lines()
        .chain(retired.lines())
        .filter(|line| environment_key(line) == Some(APP_KEY))
}

/// A key that was removed here is still on the server.
fn known_app_key(site: &Site) -> Option<String> {
    let left = || {
        left_app_keys(site)
            .rev()
            .find_map(|line| read_app_key(line.split_once('=')?.1))
    };
    app_key(contents(site), site.runtime).or_else(left)
}

/// `written` is what comes after the `=`, so that the key counts which the app will read.
pub(crate) fn knows_another_app_key(site: &Site, written: &str) -> bool {
    known_app_key(site).is_some_and(|known| Some(known) != read_app_key(written))
}

fn given_up(site: &Site) -> impl Iterator<Item = &str> {
    site.app_key_replaces.as_deref().unwrap_or_default().split_whitespace()
}

fn hash(key: &str) -> String {
    hex::encode(Sha256::digest(key))
}

/// A site whose key did not change yet has none of its own.
pub(crate) fn app_key_revision(site: &Site) -> Uuid {
    site.app_key_revision.unwrap_or(site.public_id)
}

pub(crate) fn app_key_saved(site: &Site) -> bool {
    app_key(contents(site), site.runtime).is_some()
}

/// What an app needs to read what it encrypted.
const KEY_LINES: &[&str] = &[APP_KEY, "APP_PREVIOUS_KEYS", "APP_CIPHER"];

/// Where the `APP_KEY` of a site is, with the older keys and the cipher.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppKeyPlace {
    /// In the panel, and as far as Sokmo knows the server has the same.
    Saved,
    /// The panel took the one of the server in place of its own, and nobody decided yet.
    Kept,
    /// The panel has a change of them, and the server may still have the old ones.
    Changing,
    /// The server has the change too, and the app did not restart since.
    Waiting,
    /// In the panel, and one line alone would not give the app the same. See [`whole_line`].
    Unclear,
    /// Only on the server.
    Server,
}

/// `None` before there is a key.
pub(crate) fn app_key_place(site: &Site) -> Option<AppKeyPlace> {
    let live = site.may_be_running();
    let changed = waits_for_restart(site, KEY_LINES);
    let open = site.environment_pending_at.is_some()
        || site.environment_error.is_some()
        || site.setup_status != SetupStatus::Ok;
    if !app_key_saved(site) {
        live.then_some(AppKeyPlace::Server)
    } else if whole_line(site, APP_KEY).is_err() {
        Some(AppKeyPlace::Unclear)
    } else if changed && open {
        // Also before the first release: the migrations of a deploy that failed can have used another key.
        Some(AppKeyPlace::Changing)
    } else if site.app_key_kept_at.is_some() {
        Some(AppKeyPlace::Kept)
    } else if live && changed {
        Some(AppKeyPlace::Waiting)
    } else {
        Some(AppKeyPlace::Saved)
    }
}

/// The line that gives the app this key, letter for letter. `None` when there is no value, and an error that says why
/// one line alone would not give the app the same.
pub(super) fn whole_line(site: &Site, key: &str) -> Result<Option<String>, &'static str> {
    let php = site.runtime == Runtime::Php;
    let mut found: Option<(String, &str)> = None;
    let lines = contents(site).lines().filter_map(app_key::assignment);
    for raw in lines.filter(|(name, _)| *name == key).map(|(_, raw)| raw.trim()) {
        let value = match app_key::read(raw) {
            Given::Key(value) => value,
            // Only a comment.
            _ if raw.starts_with('#') => String::new(),
            _ if has_reference(raw, php) => return Err("points to another value"),
            _ => literal(raw),
        };
        // Laravel for Rust takes the first line, and PHP and Go take the last one, also when it is empty.
        if found.as_ref().is_some_and(|(other, _)| *other != value) {
            return Err("is there twice, with different values");
        }
        found = Some((value, raw));
    }
    let given = found.filter(|(value, _)| !value.is_empty());
    Ok(given.map(|(_, raw)| format!("{key}={raw}")))
}

/// Whether a loader of `.env` puts another value into this one. Laravel for PHP does it only for `${NAME}`, the others
/// also for `$NAME`.
fn has_reference(raw: &str, php: bool) -> bool {
    if dotenv::single_quoted(raw).is_some() {
        return false;
    }
    let mut letters = raw.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\\' => _ = letters.next(),
            '$' if !php || letters.peek() == Some(&'{') => return true,
            _ => {}
        }
    }
    false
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
        if let Err(error) = Box::pin(collect_app_key(connection, &mut site)).await {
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
#[error(
    "Sokmo could not read the APP_KEY in shared/.env, because the server did not answer. So that file was not updated. \
     Retry in a few minutes."
)]
pub(crate) struct NoAnswer;

/// The server has a key, or may have one, and nobody can say which. The number is the one of the line.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NoAppKey {
    #[error("Sokmo could not act as the user of this site.")]
    SiteUser,
    #[error(
        "Sokmo could not read the APP_KEY in shared/.env, so that file was not updated. Check who owns it, then retry."
    )]
    Unreadable,
    #[error("shared/.env is a link. Replace it with the app’s own file, then retry.")]
    Link,
    #[error(
        "The APP_KEY{} in shared/.env is too long to read, so that file was not updated. Shorten its line to APP_KEY=value, then retry.",
        .0.map(|number| format!(" on line {number}")).unwrap_or_default()
    )]
    TooLong(Option<u32>),
    #[error(
        "Sokmo cannot tell which APP_KEY line {0} of shared/.env gives the app, so that file was not updated. Write \
         it there as APP_KEY=value, with nothing behind it, then retry."
    )]
    Unsure(String),
    #[error(
        "The APP_KEY on line {0} of shared/.env differs from an earlier one, so that file was not updated. \
         Keep only the right one as APP_KEY=value, then retry."
    )]
    Several(String),
    #[error(
        "The APP_KEY in shared/.env changed each time Sokmo was about to save that file, so it was not updated. Retry in a \
         few minutes."
    )]
    Moves,
}

/// What a person can read about a failed write. Other errors can echo what is in `.env`.
pub(crate) fn told(error: &laravel::Error) -> Option<String> {
    (error.is::<EnvCutOff>() || error.is::<NoAnswer>() || error.is::<NoAppKey>() || error.is::<WriteFailure>())
        .then(|| error.to_string())
}

/// The lines about `APP_KEY` as they were on the server. They are secret, so nothing prints them.
pub(crate) struct KeyLines(Vec<String>);

/// Asks the server for its `APP_KEY`, and takes one that nobody chose to replace: without it, the app can't read what
/// it encrypted. That key also wins over another one in the panel. Nobody may be there to answer, so the work goes on
/// with it, and the Environment page asks afterwards.
pub(crate) async fn take_app_key(connection: &Connection, site: &mut Site) -> laravel::Result<KeyLines> {
    take(connection, site, false).await
}

/// The same for a panel that has no key yet. One that comes from somewhere else meanwhile stays. Returns whether the
/// panel has the key of the server now.
pub(crate) async fn collect_app_key(connection: &Connection, site: &mut Site) -> laravel::Result<bool> {
    let lines = take(connection, site, true).await?;
    let there = key_in(site, &lines)?;
    Ok(there.is_some_and(|there| app_key(contents(site), site.runtime) == Some(there.key)))
}

async fn take(connection: &Connection, site: &mut Site, collect: bool) -> laravel::Result<KeyLines> {
    for _ in 0..LOOKS {
        let lines = read_key_lines(connection, site).await?;
        let Some(there) = key_in(site, &lines)? else {
            return Ok(lines);
        };
        if app_key(contents(site), site.runtime).as_ref() == Some(&there.key) && site.app_key_replaces.is_none() {
            return Ok(lines);
        }
        // Boxed: a site on two servers comes here in the middle of its setup, deep in the stack.
        let (latest, kept) = Box::pin(boxed_transaction(async || keep_app_key(site, &there).await)).await?;
        *site = latest;
        if kept || collect && app_key_saved(site) {
            return Ok(lines);
        }
    }
    Err(NoAppKey::Moves.into())
}

async fn read_key_lines(connection: &Connection, site: &Site) -> laravel::Result<KeyLines> {
    let command = app_key_command(&site.target()?, !connection.agent());
    let read = commands::capture_data(&*connection.runner, &command)
        .await
        .map_err(|error| -> laravel::Error {
            match error.downcast_ref::<commands::LineTooLong>() {
                Some(line) => NoAppKey::TooLong(line.0).into(),
                None => NoAnswer.into(),
            }
        })?;
    key_lines(read)
}

fn key_lines(read: commands::Captured) -> laravel::Result<KeyLines> {
    match read.code {
        Some(0) => Ok(KeyLines(read.lines)),
        Some(1) => Err(NoAppKey::SiteUser.into()),
        Some(3) => Err(NoAppKey::Link.into()),
        Some(4) => Err(NoAppKey::Unreadable.into()),
        _ => Err(NoAnswer.into()),
    }
}

struct KeyThere {
    key: String,
    /// How the panel writes it after the `=`.
    written: String,
}

/// The one key that these lines give the app.
fn key_in(site: &Site, lines: &KeyLines) -> Result<Option<KeyThere>, NoAppKey> {
    let mut found: Option<KeyThere> = None;
    for line in &lines.0 {
        let numbered = line
            .split_once(':')
            .filter(|(number, _)| number.parse::<u32>().is_ok_and(|n| n > 0 && n.to_string() == *number));
        let (number, line) = numbered.unwrap_or(("?", line));
        let unsure = || NoAppKey::Unsure(number.to_owned());
        let raw = app_key::assigned(line).ok_or_else(unsure)?;
        // The runner replaced letters that it could not read, and the server would never agree.
        let given = if line.contains('\u{fffd}') {
            Given::Unsure
        } else {
            app_key::read(raw)
        };
        let there = match given {
            Given::Nothing => continue,
            Given::Key(key) => KeyThere {
                written: quote(&key),
                key,
            },
            // The panel wrote this line, so it needs no guess, and it stays letter for letter.
            Given::Unsure => {
                let ours = contents(site)
                    .lines()
                    .chain(left_app_keys(site))
                    .any(|known| known.trim() == line.trim());
                let key = read_app_key(raw).filter(|_| ours).ok_or_else(unsure)?;
                KeyThere {
                    key,
                    written: raw.trim().to_owned(),
                }
            }
        };
        if found.as_ref().is_some_and(|other| other.key != there.key) {
            return Err(NoAppKey::Several(number.to_owned()));
        }
        found = Some(there);
    }
    Ok(found)
}

/// `site` is from before the server was asked. When the panel has something newer about the key by now, the answer is
/// too old to say anything, and nothing changes.
async fn keep_app_key(site: &Site, there: &KeyThere) -> laravel::Result<(Site, bool)> {
    let mut latest = Site::query()
        .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if about_app_key(&latest) != about_app_key(site) {
        return Ok((latest, false));
    }
    let ours = app_key(contents(&latest), latest.runtime);
    let same = ours.as_ref() == Some(&there.key);
    let known = hash(&there.key);
    if !same && ours.is_some() && given_up(&latest).any(|key| key == known) {
        return Ok((latest, true));
    }
    // Used up: the server has the new key, or one that nobody agreed to lose.
    if latest.app_key_replaces.is_some() {
        update!(latest {
            app_key_replaces: None::<String>
        })
        .await?;
    }
    if same {
        return Ok((latest, true));
    }
    let mut config = latest.environment_config_keys.0.clone();
    config.retain(|name| name != APP_KEY);
    let environment = with_line(contents(&latest), APP_KEY, &there.written);
    update!(latest {
        environment_retired: retired_by(&latest, &environment),
        environment: environment.as_str(),
        environment_config_keys: config,
        app_key_revision: laravel::str::uuid(),
    })
    .await?;
    if ours.is_none() {
        return Ok((latest, true));
    }
    let mut changes = latest.environment_changes.0.clone();
    changes.retain(|name| name != APP_KEY);
    update!(latest {
        app_key_kept_at: laravel::now(),
        environment_changes: changes,
    })
    .await?;
    create!(AuditLog {
        team_id: latest.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "site.app_key.keep",
        target: &latest.domain,
        result: "succeeded",
    })
    .await?;
    Ok((latest, true))
}

fn about_app_key(site: &Site) -> (Option<Uuid>, Option<&str>) {
    (site.app_key_revision, site.app_key_replaces.as_deref())
}

/// A person agrees with the key that the server has.
pub async fn agree_to_app_key(user: &User, site: &mut Site) -> laravel::Result<()> {
    if site.app_key_kept_at.is_none() {
        return Ok(());
    }
    db::transaction(async |_| {
        update!(site {
            app_key_kept_at: None::<Timestamp>
        })
        .await?;
        AuditLog::for_team(user, site.team_id, "site.app_key.keep", &site.domain, "succeeded", None).await?;
        Ok(())
    })
    .await
}

/// The connection broke while `.env` was on its way. Its text is ours, so it can be shown.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct EnvCutOff(&'static str);

/// Somebody changed the `.env` on the server, and it is still as it was.
#[derive(Debug, thiserror::Error)]
#[error("{ENV_NOT_KNOWN}")]
pub(crate) struct EnvNotKnown;

/// The `APP_KEY` on the server is not the one that Sokmo just read.
#[derive(Debug, thiserror::Error)]
#[error("{ENV_KEY_MOVED}")]
struct KeyMoved;

/// How often a write looks again when somebody else changes the key at the same moment.
const LOOKS: usize = 3;

/// Writes `text` over the key that Sokmo saw, and over no other one. `seen` is from [`take_app_key`], when the caller
/// had a reason to look earlier.
pub(crate) async fn put(
    connection: &Connection,
    site: &mut Site,
    mut seen: Option<KeyLines>,
    text: impl Fn(&Site) -> String,
) -> Result<(), NotSaved> {
    for _ in 0..LOOKS {
        let lines = match seen.take() {
            Some(lines) => lines,
            None => take_app_key(connection, site).await.map_err(NotSaved::Unchanged)?,
        };
        let environment = text(site);
        let target = site.target().map_err(NotSaved::unchanged)?;
        let command =
            env_write_command(&connection.target, &target, &environment, &lines.0).map_err(NotSaved::unchanged)?;
        let allowed = site.app_key_replaces.clone();
        // Somebody changed the key meanwhile, so the next look begins with that one.
        if allowed.is_some() && !use_up(site).await.map_err(NotSaved::Unchanged)? {
            continue;
        }
        let Err(failure) = send(connection, &command).await else {
            return Ok(());
        };
        let NotSaved::Unchanged(error) = &failure else {
            return Err(failure);
        };
        if let Some(allowed) = allowed {
            give_back(site, allowed).await;
        }
        if !error.is::<KeyMoved>() {
            return Err(failure);
        }
    }
    // The page shows the key that is there, also when nothing could be written.
    take_app_key(connection, site).await.map_err(NotSaved::Unchanged)?;
    Err(NotSaved::unchanged(NoAppKey::Moves))
}

/// A permission to replace the key counts for one write, so it is gone before that goes out. When the answer gets
/// lost, or the panel ends, nobody knows whether the server has the new key, and a person who brings the old one back
/// wants that one. Says no when the panel has something newer about the key.
async fn use_up(site: &mut Site) -> laravel::Result<bool> {
    let used = boxed_transaction(async || {
        let mut latest = Site::query().lock_for_update().find_or_fail(site.id).await?;
        if about_app_key(&latest) != about_app_key(site) {
            return Ok(false);
        }
        update!(latest {
            app_key_replaces: None::<String>
        })
        .await?;
        Ok(true)
    })
    .await?;
    if used {
        site.app_key_replaces = None;
    }
    Ok(used)
}

/// The server surely has what it had, so the next try needs no new question.
async fn give_back(site: &mut Site, allowed: String) {
    let given = boxed_transaction(async || {
        let mut latest = Site::query().lock_for_update().find_or_fail(site.id).await?;
        if about_app_key(&latest) != about_app_key(site) {
            return Ok(false);
        }
        update!(latest {
            app_key_replaces: allowed.as_str()
        })
        .await?;
        Ok(true)
    })
    .await;
    match given {
        Ok(true) => site.app_key_replaces = Some(allowed),
        Ok(false) => {}
        // The server's key stays then, and the page asks again.
        Err(error) => tracing::warn!(site_id = site.id, %error, "could not keep the permission to replace the app key"),
    }
}

/// Writes `environment` as it is, but only over one of `known`: anything else fails with [`EnvNotKnown`]. The line of
/// the key can look different there, as long as it gives the app the same one. `seen` is from [`same_app_key`], when the
/// caller had a reason to look earlier. A [`NoAppKey`] says that nothing was written.
pub(crate) async fn replace(
    connection: &Connection,
    site: &Site,
    environment: &str,
    known: &[&str],
    mut seen: Option<KeyLines>,
) -> laravel::Result<()> {
    for _ in 0..LOOKS {
        let lines = match seen.take() {
            Some(lines) => lines,
            None => same_app_key(connection, site, environment).await?,
        };
        let command = env_replace_command(&connection.target, &site.target()?, environment, known, &lines.0)?;
        match send(connection, &command).await {
            // Perhaps only the quotes around the key changed, so the next look compares it again.
            Err(NotSaved::Unchanged(error)) if error.is::<KeyMoved>() => {}
            sent => return sent.map_err(NotSaved::into_error),
        }
    }
    Err(NoAppKey::Moves.into())
}

/// Reads the key on the server. Another one than in `environment` fails with [`EnvNotKnown`].
pub(crate) async fn same_app_key(connection: &Connection, site: &Site, environment: &str) -> laravel::Result<KeyLines> {
    let lines = read_key_lines(connection, site).await?;
    if key_in(site, &lines)?.is_some_and(|there| Some(there.key) != app_key(environment, site.runtime)) {
        return Err(EnvNotKnown.into());
    }
    Ok(lines)
}

pub(crate) enum NotSaved {
    /// The command never ran or the server confirmed that it left the file alone.
    Unchanged(laravel::Error),
    /// The command ended, but the rename may have succeeded.
    Uncertain(laravel::Error),
    /// The command may still be running.
    Lost(laravel::Error),
}

impl NotSaved {
    fn unchanged(error: impl Into<laravel::Error>) -> Self {
        Self::Unchanged(error.into())
    }

    pub(crate) fn into_error(self) -> laravel::Error {
        match self {
            Self::Unchanged(error) | Self::Uncertain(error) | Self::Lost(error) => error,
        }
    }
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
    raw_value(contents(site), "APP_URL", site.runtime)
        .map(unquote)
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

fn php_has_value(environment: &str, key: &str) -> bool {
    raw_value(environment, key, Runtime::Php).is_some_and(|value| !value.is_empty())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_link_or_a_failed_read_calls_for_a_file_repair() {
        for (code, repair) in [(1, false), (2, false), (3, true), (4, true)] {
            let Err(error) = key_lines(commands::Captured {
                succeeded: false,
                lines: vec!["private-output".into()],
                exit: code.to_string(),
                code: Some(code),
                disconnected: false,
                timed_out: false,
            }) else {
                panic!("the read failed");
            };
            assert_eq!(error.is::<NoAnswer>(), code == 2, "exit {code}");
            if code == 1 {
                assert_eq!(
                    told(&error).as_deref(),
                    Some("Sokmo could not act as the user of this site.")
                );
            }
            assert_eq!(
                matches!(error.downcast_ref(), Some(NoAppKey::Link | NoAppKey::Unreadable)),
                repair,
                "exit {code}"
            );
            assert!(!error.to_string().contains("private-output"));
        }
    }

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
        assert_eq!(read_config(environment, &[], "APP_ENV", Runtime::Rust), None);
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
        assert_eq!(read_config(environment, &config, "APP_ENV", Runtime::Rust), None);
        assert_eq!(
            read_config(environment, &config, "REGION", Runtime::Rust).as_deref(),
            Some("west")
        );
        assert_eq!(read_config(environment, &config, "MISSING", Runtime::Rust), None);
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
            replace_app_key: None,
            written: None,
        };
        let legacy = "COLOR=private\n";
        assert!(change.apply(legacy, &mut config, Runtime::Rust).is_err());
        assert!(config.is_empty());
        change.kind = None;
        change.value = Some("new-private".into());
        let replaced = change.apply(legacy, &mut config, Runtime::Rust)?;
        assert!(config.is_empty());
        change.kind = Some("config".into());
        change.value = Some("green".into());
        let public = change.apply(&replaced, &mut config, Runtime::Rust)?;
        assert_eq!(public, "COLOR=green\n");
        assert_eq!(config, ["COLOR"]);
        change.kind = Some("secret".into());
        change.value = None;
        assert_eq!(change.apply(&public, &mut config, Runtime::Rust)?, public);
        assert!(config.is_empty());
        Ok(())
    }

    fn change(key: &str, value: &str) -> UpdateEnvironment {
        UpdateEnvironment {
            key: key.into(),
            value: Some(value.into()),
            kind: None,
            remove: false,
            restart: false,
            replace_app_key: None,
            written: None,
        }
    }

    fn typed(value: &str, current: &str, runtime: Runtime) -> laravel::Result<String> {
        change("TITLE", value).apply(current, &mut vec!["TITLE".into()], runtime)
    }

    #[test]
    fn php_reads_a_literal_with_an_equals_and_quote_and_the_next_line() -> laravel::Result<()> {
        for (input, expected) in [
            (r#"'a="'"#, r#""a=\"""#),
            (r#"'a="${NAME}'"#, r#""a=\"\${NAME}""#),
            (r#"'a="b"'"#, r#"'a="b"'"#),
            (r#"'#a="'"#, r##""#a=\"""##),
            (r#"'#a="b"'"#, r#"'#a="b"'"#),
            (r#"'#a="b\\"'"#, r#"'#a="b\\"'"#),
            (r#"'#a="b\"'"#, r##""#a=\"b\\\"""##),
            (r#"'a="b\"'"#, r#""a=\"b\\\"""#),
        ] {
            let file = format!("NAME=Shop\nTITLE={input}\nBELOW=end\n");
            let saved = typed(input, &file, Runtime::Php)?;
            assert_eq!(saved, format!("NAME=Shop\nTITLE={expected}\nBELOW=end\n"));
            let read = dotenv::read(&saved);
            assert_eq!(read["TITLE"].value.as_deref(), dotenv::single_quoted(input));
            assert_eq!(read["BELOW"].value.as_deref(), Some("end"));
            for runtime in [Runtime::Rust, Runtime::Go] {
                assert_eq!(typed(input, &file, runtime)?, file);
            }
        }
        Ok(())
    }

    #[test]
    fn php_gets_the_same_database_line_while_pending_and_when_saved() -> laravel::Result<()> {
        let current = "DATABASE_URL=old\nBELOW=end\n";
        let value = r#"'postgres://db.example.com/shop?x="'"#;
        for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
            let typed = change("DATABASE_URL", value).apply(current, &mut Vec::new(), runtime)?;
            let pending = with_database_url(current, &mut Vec::new(), value, None, runtime);
            let saved = with_url(current, &mut Vec::new(), value, runtime);
            assert_eq!(pending, typed);
            assert_eq!(saved, typed);
            assert_eq!(typed.contains(value), runtime != Runtime::Php);
        }
        Ok(())
    }

    #[test]
    fn retyping_a_secret_uses_the_new_text() -> laravel::Result<()> {
        for (raw, value) in [(r#""it's \${NAME}""#, "it's ${NAME}"), (r"pa\$word", r"pa\$word")] {
            let current = format!("NAME=Shop\nTITLE={raw}\n");
            for (was_config, kind) in [(false, "secret"), (false, "config"), (true, "secret")] {
                let mut config = if was_config { vec!["TITLE".into()] } else { vec![] };
                let input = UpdateEnvironment {
                    kind: Some(kind.into()),
                    ..change("TITLE", value)
                };
                let saved = input.apply(&current, &mut config, Runtime::Rust)?;
                assert_eq!(saved, with_key(&current, "TITLE", value));
            }
        }
        Ok(())
    }

    #[test]
    fn a_pasted_literal_with_an_apostrophe_stays_literal_on_save() -> laravel::Result<()> {
        let value = "it's ${NAME}";
        let pasted = |expand| UpdateEnvironment {
            written: Some(dotenv::written(value, expand)),
            ..change("TITLE", value)
        };
        for runtime in [Runtime::Rust, Runtime::Go, Runtime::Php] {
            let mut config = vec!["TITLE".into()];
            let saved = pasted(false).apply("NAME=Shop\n", &mut config, runtime)?;
            let shown = read_config(&saved, &config, "TITLE", runtime).unwrap();
            assert_eq!(shown, value);
            let again = typed(&shown, &saved, runtime)?;
            assert_eq!(again, saved, "{runtime:?}");
            let read = dotenvy::from_read_iter(again.as_bytes())
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(read[1].1, value);
            let expanded = pasted(true).apply(&saved, &mut config, runtime)?;
            assert_eq!(expanded, "NAME=Shop\nTITLE=\"it's ${NAME}\"\n");
            assert_eq!(typed(value, &expanded, runtime)?, expanded);
            assert_eq!(
                typed("that's ${NAME}", &saved, runtime)?,
                "NAME=Shop\nTITLE=\"that's ${NAME}\"\n"
            );
        }
        Ok(())
    }

    #[test]
    fn a_line_written_for_the_loader_stays_until_its_text_changes() -> laravel::Result<()> {
        for line in [r"pa\$word", "$NAME/x"] {
            let file = format!("NAME=Shop\nTITLE={line}\n");
            let shown = read_config(&file, &["TITLE".into()], "TITLE", Runtime::Rust).unwrap();
            assert_eq!(typed(&shown, &file, Runtime::Rust)?, file);
            assert_eq!(typed(&shown, &file, Runtime::Go)?, file);
            assert_ne!(typed(&shown, &file, Runtime::Php)?, file);
            assert_ne!(typed(&shown, "NAME=Shop\n", Runtime::Rust)?, file);
        }
        // The key that it names is not above, so the app got nothing for it.
        assert_eq!(
            typed("$NAME", "TITLE=$NAME\nNAME=Shop\n", Runtime::Rust)?,
            "TITLE=\"\\$NAME\"\nNAME=Shop\n"
        );
        assert_eq!(
            typed("pa$word", "TITLE=pa$word\n", Runtime::Rust)?,
            "TITLE=\"pa\\$word\"\n"
        );
        // The browser says that this `\` of a pasted value is part of it.
        let written = r#""pa\\\$word""#;
        let pasted = UpdateEnvironment {
            written: Some(written.into()),
            ..change("TITLE", r"pa\$word")
        };
        let saved = pasted.apply("TITLE=pa\\$word\n", &mut Vec::new(), Runtime::Rust)?;
        assert_eq!(saved, format!("TITLE={written}\n"));
        Ok(())
    }

    #[test]
    fn a_value_that_laravel_for_go_cannot_read_is_not_saved() -> laravel::Result<()> {
        assert_eq!(typed(r"a\", r"TITLE=a\", Runtime::Go)?, "TITLE=a\\\n");
        assert_eq!(typed(r"a\", "", Runtime::Rust)?, "TITLE=\"a\\\\\"\n");
        for value in [r"pa$x\", r"'a\'"] {
            assert!(typed(value, "", Runtime::Go).is_err());
            assert!(typed(value, "", Runtime::Rust).is_ok());
        }
        let address = |url| change("DATABASE_URL", url).apply("", &mut Vec::new(), Runtime::Go);
        assert!(address(r"postgres://shop@db.example.com/shop?x=a\").is_err());
        assert!(address("postgres://shop:a$b@db.example.com/shop").is_ok());
        Ok(())
    }

    #[test]
    fn typed_values_reach_the_app_and_the_config_field_whole() {
        let mut failed = Vec::new();
        for (case, value) in [
            "pa$word",
            "a$",
            "it's",
            r"a\b",
            "my pa$s",
            "$$",
            "$5",
            "${",
            "${bad-name}",
            "${5}",
            "#a",
            "a\tb",
            "`tick`",
            "'part'tail",
            "a # b",
            r"a\n",
            r"a\",
            r#"a"b"#,
            r#""quoted""#,
            " a ",
            r"\$word",
        ]
        .into_iter()
        .enumerate()
        {
            let file = with_key("OTHER=kept\n", "TITLE", value);
            let written = raw_value(&file, "TITLE", Runtime::Rust).unwrap();
            let parsed = dotenvy::from_read_iter(file.as_bytes()).collect::<Result<Vec<_>, _>>();
            if !parsed.is_ok_and(|pairs| pairs.len() == 2 && pairs[1].1 == value) {
                failed.push(case);
            }
            assert_eq!(
                read_config(&file, &["TITLE".into()], "TITLE", Runtime::Rust).as_deref(),
                Some(value)
            );
            assert_eq!(Reading::of(written, |_| None, Names::Both).literal, value);
            assert_eq!(with_key(&file, "TITLE", value), file);
        }
        assert!(failed.is_empty(), "dotenvy failed cases {failed:?}");
    }

    #[test]
    fn typed_references_expand_only_outside_single_quotes() {
        let file = "SOKMO_TEST_TITLE=Shop\n";
        for (value, expected) in [
            ("${SOKMO_TEST_TITLE}", "Shop"),
            ("${SOKMO_TEST_TITLE} for $5", "Shop for $5"),
            ("'${SOKMO_TEST_TITLE} # $5'", "${SOKMO_TEST_TITLE} # $5"),
            (r"'${SOKMO_TEST_TITLE}\'", r"${SOKMO_TEST_TITLE}\"),
        ] {
            let file = with_key(file, "TITLE", value);
            let parsed = dotenvy::from_read_iter(file.as_bytes()).collect::<Result<Vec<_>, _>>();
            assert!(parsed.is_ok_and(|pairs| pairs.len() == 2 && pairs[1].1 == expected));
            assert_eq!(
                read_config(&file, &["TITLE".into()], "TITLE", Runtime::Rust).as_deref(),
                Some(value)
            );
            assert_eq!(
                crate::support::dotenv::read(&file)["TITLE"].value.as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn typed_database_logins_and_app_keys_keep_their_form() {
        let url = databases::socket_url("shop", "example");
        let mut file = "OLD=don't\n# keep this\n".to_owned();
        for (key, value) in [
            ("DATABASE_URL", url.as_str()),
            ("DB_PASSWORD", "sample123"),
            ("APP_KEY", "base64:example+/="),
            ("APP_URL", "https://example.com/?a=1&b=2"),
            ("REDIS_HOST", "/run/redis/redis.sock"),
        ] {
            let next = with_key(&file, key, value);
            assert_eq!(next, format!("{file}{key}={value}\n"));
            file = next;
        }
        assert_eq!(
            app_key(&file, Runtime::Rust),
            app_key("APP_KEY='base64:example+/='\n", Runtime::Rust)
        );
        assert_eq!(
            app_key(&file, Runtime::Rust),
            app_key("APP_KEY=\"base64:example+/=\"\n", Runtime::Rust)
        );
        let password = r"example$part's\end";
        let file = with_key(&file, "DB_PASSWORD", password);
        assert!(file.starts_with("OLD=don't\n# keep this\n"));
        assert_eq!(with_key(&file, "DB_PASSWORD", password), file);
        let repaired = with_key(&file, "OLD", "don't");
        let parsed = dotenvy::from_read_iter(repaired.as_bytes()).collect::<Result<Vec<_>, _>>();
        assert!(parsed.is_ok_and(|pairs| {
            pairs
                .iter()
                .any(|(key, value)| key == "DB_PASSWORD" && value == password)
        }));
    }

    #[test]
    fn config_round_trips_literal_values() {
        for value in [r#"a "quote" and \ slash"#, "one#two", "${APP_KEY}", "a=b", r#"a\\b"#] {
            assert_eq!(unquote(&quote(value)), value);
        }
    }

    #[test]
    fn a_value_with_a_quote_in_front_is_read_whole() {
        let read = |written: &str| Reading::of(written, |_| None, Names::InBraces).literal;
        for value in [
            "'quoted'x",
            "`tick`x",
            "`tick`",
            "'open",
            "'a'b'",
            r"'a\b'x",
            "'",
            "plain",
            "it's",
        ] {
            assert_eq!(read(&quote(value)), value);
        }
        // Somebody wrote the quotes for the loader, and each of them takes them off.
        assert_eq!(quote("'pa$$word'"), "'pa$$word'");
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
        let found: Vec<_> = plain(environment, Runtime::Rust).collect();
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
        assert!(php_has_value("APP_KEY=base64:abc\n", "APP_KEY"));
        assert!(!php_has_value("APP_KEY=\n", "APP_KEY"));
    }

    #[test]
    fn duplicate_keys_show_the_value_the_app_reads() {
        let file = "APP_ENV=first\nAPP_ENV=last\n";
        for (runtime, expected) in [(Runtime::Rust, "first"), (Runtime::Php, "last"), (Runtime::Go, "last")] {
            let settings: Vec<_> = plain(file, runtime).collect();
            assert!(settings.len() == 1 && settings[0].1 == expected, "APP_ENV {runtime:?}");
            let shown = read_config(file, &["APP_ENV".into()], "APP_ENV", runtime);
            assert!(shown.as_deref() == Some(expected), "APP_ENV {runtime:?}");
            assert!(value_in(file, "APP_ENV", runtime).flatten().as_deref() == Some(expected));
        }
    }

    #[test]
    fn duplicate_keys_keep_a_literal_when_saving_the_displayed_text() -> laravel::Result<()> {
        let file = "TITLE=old\nNAME=shop\nTITLE=$NAME\n";
        assert_eq!(typed("$NAME", file, Runtime::Go)?, file);
        let file = "REGION=west\nHOST=${REGION}.example.com\nREGION=east\n";
        let mut config = vec!["REGION".to_owned()];
        let region = change("REGION", "east");
        assert_eq!(region.apply(file, &mut config, Runtime::Go)?, file);
        // Another value goes into both.
        let region = change("REGION", "north");
        let north = file.replace("west", "north").replace("east", "north");
        assert_eq!(region.apply(file, &mut config, Runtime::Go)?, north);
        let literal = r#"TITLE="it's \${NAME}""#;
        for runtime in [Runtime::Go, Runtime::Php] {
            let file = format!("NAME=shop\nTITLE=old\n{literal}\n");
            let saved = typed("it's ${NAME}", &file, runtime)?;
            assert_eq!(saved, file);
        }
        Ok(())
    }

    #[test]
    fn the_address_goes_with_database_url_only_when_the_app_reads_it_from_there() {
        let follows = "DB_URL=\"${DATABASE_URL}\"\n";
        let own = "DB_URL=postgres://shop@db.example.com/shop\n";
        for (rest, left) in [
            (follows.to_owned(), String::new()),
            (format!("{own}{follows}"), String::new()),
            (format!("{follows}{own}"), format!("{follows}{own}")),
            (format!("{follows}DB_URL=${{DATABASE_URL}}\n"), String::new()),
        ] {
            let file = format!("DATABASE_URL=postgres://shop@db.example.com/shop\n{rest}");
            assert_eq!(with_url(&file, &mut Vec::new(), "", Runtime::Php), left);
        }
    }

    #[test]
    fn a_reference_to_the_address_takes_the_line_above_it() {
        let file = "DATABASE_URL=one\nDB_URL=\"${DATABASE_URL}\"\nDATABASE_URL=two\n";
        assert_eq!(value_in(file, "DB_URL", Runtime::Php), Some(Some("one".into())));
        let below = "DB_URL=${DATABASE_URL}\nDATABASE_URL=two\n";
        assert_eq!(value_in(below, "DB_URL", Runtime::Php), Some(Some("two".into())));
    }

    #[test]
    fn an_empty_first_app_key_hides_no_key_and_its_comment_is_none() {
        for first in ["", " # run key:generate"] {
            let file = format!("APP_KEY={first}\nAPP_KEY=base64:example+/=\n");
            assert_eq!(app_key(&file, Runtime::Rust).as_deref(), Some("base64:example+/="));
        }
        assert_eq!(app_key("APP_KEY=base64:example+/=\nAPP_KEY=\n", Runtime::Php), None);
    }

    #[test]
    fn duplicate_keys_are_selected_before_checking_that_a_setting_is_plain() {
        for (runtime, file) in [
            (Runtime::Rust, "APP_NAME=${OTHER}\nAPP_NAME=shop\n"),
            (Runtime::Php, "APP_NAME=shop\nAPP_NAME=${OTHER}\n"),
            (Runtime::Go, "APP_NAME=shop\nAPP_NAME=${OTHER}\n"),
        ] {
            assert!(plain(file, runtime).next().is_none());
            assert!(read_config(file, &[], "APP_NAME", runtime).is_none());
            assert!(value_in(file, "APP_NAME", runtime) == Some(None));
        }
    }
}
