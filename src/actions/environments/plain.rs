use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::model::update;
use serde::Serialize;
use serde_json::json;

use super::{contents, diary_keys, raw_value, unquote};
use crate::models::{AuditLog, Runtime, Site, User, environment_key};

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

pub(super) fn plain(environment: &str, runtime: Runtime) -> impl Iterator<Item = (String, String)> {
    let mut seen = BTreeSet::new();
    environment.lines().filter_map(move |line| {
        let key = environment_key(line).filter(|key| PLAIN_KEYS.contains(key) && seen.insert(*key))?;
        let value = unquote(raw_value(environment, key, runtime)?);
        looks_like_setting(&value).then(|| (key.to_owned(), value))
    })
}

pub(super) fn looks_like_setting(value: &str) -> bool {
    value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b" ._:/-".contains(&byte))
}

/// Turns the chosen Secret settings into Config without a new value. Only the ones
/// [`plain_settings`] offers; every other secret still needs a new value first.
pub async fn show_settings(user: &User, site: &Site, chosen: &[String]) -> laravel::Result<Vec<String>> {
    let shown = db::transaction(async |_| {
        let mut site = site.lock_for_work(site.team_id).await?;
        crate::actions::site_move::check(&site, "keys").await?;
        let mut shown = plain_settings(&site).hidden;
        shown.retain(|key| chosen.contains(key));
        if !shown.is_empty() {
            let mut config = site.environment_config_keys.0.clone();
            config.extend_from_slice(&shown);
            update!(site {
                environment_config_keys: config
            })
            .await?;
        }
        Ok(shown)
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
