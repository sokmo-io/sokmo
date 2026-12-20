//! A site's `.env`: the panel keeps the source copy (encrypted in `sites.environment`) and writes it
//! to `shared/.env` on the server.

use laravel::model::update;
use sokmo_engine::env_write_command;

use crate::models::{Site, environment_key};
use crate::services::commands;
use crate::services::remote::Connection;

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
    let target = site.target()?;
    let mut environment = site
        .environment
        .as_deref()
        .map(String::as_str)
        .unwrap_or_default()
        .to_owned();

    if !has_value(&environment, "APP_KEY") {
        let read = commands::capture(
            &*connection.runner,
            &commands::read_app_key(&target, connection.agent()),
        )
        .await?;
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
            environment = with_key(&environment, "APP_KEY", key.trim());
            update!(site {
                environment: environment.as_str()
            })
            .await?;
        }
    }

    let command = env_write_command(&connection.target, &target, &environment)?;
    let written = commands::capture(&*connection.runner, &command).await?;
    if !written.succeeded {
        return Err(laravel::Error::msg(format!(
            "Writing shared/.env failed with {}: {}",
            written.exit,
            written.last_line()
        )));
    }

    Ok(())
}

fn has_value(environment: &str, key: &str) -> bool {
    environment.lines().any(|line| {
        environment_key(line) == Some(key) && line.split_once('=').is_some_and(|(_, value)| !value.trim().is_empty())
    })
}

pub fn with_key(environment: &str, key: &str, value: &str) -> String {
    let line = format!("{key}={}", quote(value));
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
