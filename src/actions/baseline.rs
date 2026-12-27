//! The settings that Sokmo gives an app without being asked.

use url::Url;

use super::{databases, environments};
use crate::models::{Runtime, Site};

/// The `.env` every new site starts with (`ops/templates/README.md`). Keys the owner already set
/// are kept.
pub fn values(site: &Site, database_url: Option<&str>) -> Vec<(&'static str, String)> {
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

/// The keys that still have the value from Sokmo. One that a person changed is not among them.
pub async fn kept(site: &Site) -> laravel::Result<Vec<&'static str>> {
    let value = |key: &str| environments::last_value(environments::contents(site), key).flatten();
    let mut filled: Vec<_> = values(site, None)
        .into_iter()
        .filter(|(key, written)| value(key).as_ref() == Some(written))
        .map(|(key, _)| key)
        .collect();
    if !site.uses_program() {
        return Ok(filled);
    }
    let Some(own) = environments::own_database(site).await? else {
        return Ok(filled);
    };
    // Another login leads to the same database too, and is not the one from Sokmo.
    let login = |key: &str| {
        let url = Url::parse(&value(key)?).ok()?;
        Some(url.username() == own.name && databases::made_here(url.password()?))
    };
    let php = site.runtime == Runtime::Php;
    let environment = environments::contents(site);
    filled.extend(
        ["DATABASE_URL", "DB_URL"]
            .into_iter()
            .filter(|key| own.is_in(environment, key, php) == Some(true) && login(key) == Some(true)),
    );
    Ok(filled)
}
