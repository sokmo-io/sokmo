//! Gives a site its settings for Redis, or the old ones back. What will be written is saved first, together with what
//! it replaces, so another worker can write the same again or undo it.

use laravel::db::Json;
use laravel::model::update;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use sokmo_engine::DeployOptions;

use super::super::environments;
use super::lines::{self, Before};
use super::live::Live;
use super::settings::Setting;
use super::{App, AppNeeds, wrote};
use crate::jobs::{Applied, PushEnvironment};
use crate::models::{RedisChangeKind, RedisChangeState, RedisStep, Site, SiteRedisChange, environment_key};
use crate::services::remote::Remote;
use crate::support::writes::boxed_transaction;

/// What a step of a change writes.
pub(super) enum Write {
    New(Vec<Setting>),
    /// The lines that the change replaced.
    Back,
}

/// Both rows, for a change that is still at this step. The site is locked first, as decision 0030 says.
async fn locked(change: &SiteRedisChange) -> laravel::Result<Option<(Site, SiteRedisChange)>> {
    let Some(site) = Site::query().lock_for_update().find(change.site_id).await? else {
        return Ok(None);
    };
    let row = SiteRedisChange::known_open()
        .filter(SiteRedisChange::id.eq(change.id) & SiteRedisChange::step.eq(change.step))
        .lock_for_update()
        .first()
        .await?;
    Ok(row.map(|row| (site, row)))
}

/// Saves the new settings in the panel, and that the server has to get them.
async fn save(change: &SiteRedisChange, write: &Write, was_up: bool) -> laravel::Result<Option<Uuid>> {
    boxed_transaction(async || {
        let Some((mut site, mut change)) = locked(change).await? else {
            return Ok(None);
        };
        if let Some(id) = change.environment_id {
            return again(site, &change, id).await;
        }
        let old = environments::contents(&site).to_owned();
        let known = |key: &str| old.lines().any(|line| environment_key(line) == Some(key));
        let mut config = site.environment_config_keys.0.clone();
        let before = match write {
            Write::New(settings) => Before::new(&old, settings),
            Write::Back => Before::of(&change)?,
        };
        let text = match write {
            Write::New(settings) => {
                // A key that was a secret of the person stays one, because the old value comes back after a failure.
                let news = settings.iter().filter(|set| set.new.is_some() && !known(set.key));
                for set in news.filter(|set| !set.new_hidden) {
                    if !config.iter().any(|name| name == set.key) {
                        config.push(set.key.to_owned());
                    }
                }
                lines::written(&old, settings)
            }
            Write::Back => before.put_back(&old),
        };
        let told = match write {
            Write::New(settings) => wrote::told(settings),
            Write::Back => Vec::new(),
        };
        update!(site {
            environment_retired: environments::retired_by(&site, &text),
            environment: text.as_str(),
            environment_config_keys: config,
        })
        .await?;
        let runs = Live::of(&site) != Live::Nothing;
        let mut names = before.keys.clone();
        if runs {
            Box::pin(environments::remember_lines(&mut site, &old)).await?;
        } else {
            // What waits for the first deploy goes on waiting for it.
            let waits = site.environment_changes.iter().filter(|key| !before.keys.contains(key));
            names.extend(waits.cloned());
        }
        let id = laravel::str::uuid();
        update!(site {
            environment_id: id,
            environment_pending_at: laravel::now(),
            environment_claimed: false,
            environment_restart: runs,
            environment_error: None::<String>,
            environment_changes: names,
        })
        .await?;
        update!(change {
            state: RedisChangeState::Running,
            environment_id: Some(id),
            before: Some(serde_json::to_string(&before)?),
            wrote: Json(told),
            was_up: was_up || change.was_up,
        })
        .await?;
        Ok(Some(id))
    })
    .await
}

/// A worker died after the settings were saved. The same write and restart once more do no harm.
async fn again(mut site: Site, change: &SiteRedisChange, id: Uuid) -> laravel::Result<Option<Uuid>> {
    if site.environment_id != Some(id) {
        return Ok(None);
    }
    let names = Before::of(change)?.keys;
    update!(site {
        environment_pending_at: laravel::now(),
        environment_claimed: false,
        environment_restart: Live::of(&site) != Live::Nothing,
        environment_error: None::<String>,
        environment_changes: names,
    })
    .await?;
    Ok(Some(id))
}

/// Writes the settings to the server and starts the site again with them. `None` when this change is no longer the one
/// that may do it.
pub(super) async fn apply(
    remote: &dyn Remote,
    options: &DeployOptions,
    change: &SiteRedisChange,
    write: &Write,
    was_up: bool,
) -> laravel::Result<Option<Applied>> {
    let Some(environment_id) = Box::pin(save(change, write, was_up)).await? else {
        return Ok(None);
    };
    let push = PushEnvironment {
        site_id: change.site_id,
        environment_id,
    };
    Box::pin(push.run(remote, options)).await
}

/// The settings of the site as they were before the change.
pub(super) fn before(site: &Site, change: &SiteRedisChange) -> laravel::Result<String> {
    Ok(Before::of(change)?.put_back(environments::contents(site)))
}

/// Begins the way back: from here on, also a new worker only puts the old lines back.
pub(super) async fn turn_back(change: &SiteRedisChange, reason: &str) -> laravel::Result<()> {
    let mine = SiteRedisChange::known_open()
        .filter(SiteRedisChange::id.eq(change.id) & SiteRedisChange::step.eq(RedisStep::Environment));
    update!(mine {
        step: RedisStep::Undo,
        environment_id: None::<Uuid>,
        error: Some(reason),
    })
    .await?;
    Ok(())
}

/// The site has left Redis, so the server may remove it now.
pub(super) async fn go_to_server(change: &SiteRedisChange) -> laravel::Result<()> {
    let mine = SiteRedisChange::known_open()
        .filter(SiteRedisChange::id.eq(change.id) & SiteRedisChange::step.eq(RedisStep::Environment));
    update!(mine {
        step: RedisStep::Server,
        state: RedisChangeState::Queued,
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
        error: None::<String>,
    })
    .await?;
    Ok(())
}

/// The settings that did not work. The site has them until the old ones are saved, so they are worked out again.
pub(super) async fn tried(site: &Site, change: &SiteRedisChange) -> laravel::Result<String> {
    let old = before(site, change)?;
    let settings = Box::pin(wanted(site, &old, change)).await?;
    Ok(lines::written(&old, &settings))
}

/// What a change wants in the end, for a site with this environment.
pub(super) async fn wanted(site: &Site, environment: &str, change: &SiteRedisChange) -> laravel::Result<Vec<Setting>> {
    let app = App::with(site, environment, AppNeeds::of(site).await?);
    let Json(places) = change.places;
    Ok(match change.kind {
        RedisChangeKind::Remove => app.without_redis(),
        _ => app.with_redis(places),
    })
}
