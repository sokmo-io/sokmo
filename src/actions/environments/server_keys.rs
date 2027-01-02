use laravel::model::{create, update};
use laravel::time::{Dates, ToSpan};
use sokmo_engine::app_key_command;

use super::{
    APP_KEY, EnvNotKnown, KeyLines, LOOKS, NoAnswer, NoAppKey, about_app_key, app_key, app_key_saved, contents,
    given_up, hash, left_app_keys, read_app_key, retired_by, with_line,
};
use crate::models::{ActorType, AuditLog, Server, Site};
use crate::services::commands;
use crate::services::remote::Connection;
use crate::support::app_key::Given;
use crate::support::dotenv::quote;
use crate::support::writes::boxed_transaction;

/// Takes the key of each live site that the panel has none of. A deploy does this too, but some sites are
/// deployed once and then left alone. The rest waits for the next upkeep when the connection broke or the
/// server is slow, because other upkeep comes after this.
pub async fn take_app_keys(connection: &Connection, server: &Server) -> laravel::Result<()> {
    let sites = Site::for_work()
        .filter(Site::id.is_not_in(crate::models::SiteMove::sites()))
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

pub(super) fn key_lines(read: commands::Captured) -> laravel::Result<KeyLines> {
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
    let mut latest = Site::for_work()
        .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    crate::actions::site_move::check(&latest, "app_key").await?;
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

/// Reads the key on the server. Another one than in `environment` fails with [`EnvNotKnown`].
pub(crate) async fn same_app_key(connection: &Connection, site: &Site, environment: &str) -> laravel::Result<KeyLines> {
    let lines = read_key_lines(connection, site).await?;
    if key_in(site, &lines)?.is_some_and(|there| Some(there.key) != app_key(environment, site.runtime)) {
        return Err(EnvNotKnown.into());
    }
    Ok(lines)
}
