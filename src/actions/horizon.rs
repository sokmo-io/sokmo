//! Laravel Horizon in the place of a site's queue workers: who can have it, and how it is. The agent does the rest
//! (`docs/decisions/0041-horizon.md`). Usual workers are the default, and an app without Horizon never hears of it.

use laravel::cache;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde::Serialize;
use sokmo_engine::horizon::{HorizonStatus, Runs};

use super::environments;
use super::site_redis::{self, AppNeeds};
use crate::models::{Server, Site, SiteRedis};
use crate::services::remote::Remote;

/// What a site needs first, in the order in which a person can get it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// The agent of its server is too old.
    Agent,
    Redis,
    /// The jobs go to another place than the Redis of the site.
    Queue,
}

async fn missing(site: &Site, server: &Server) -> laravel::Result<Option<Missing>> {
    if site_redis::old_agent(server).is_some() {
        return Ok(Some(Missing::Agent));
    }
    if !SiteRedis::of(site.id)
        .await?
        .is_some_and(|redis| redis.ever_ran() && !redis.unsure)
    {
        return Ok(Some(Missing::Redis));
    }
    Ok((!site_redis::queue_is_there(site)).then_some(Missing::Queue))
}

/// Why this site cannot have Horizon now. The way back to the usual workers is always open.
pub async fn refusal(site: &Site, server: &Server) -> laravel::Result<Option<String>> {
    let known = AppNeeds::of(site).await?.horizon;
    if known != Some(true) {
        let reason = if known.is_none() {
            "Sokmo has not read the code of the live release yet, so it cannot tell whether the app has Horizon. Try \
             again in a minute, or deploy the site."
        } else {
            "The live release of this app has no laravel/horizon in its composer.json. Add the package and deploy first."
        };
        return Ok(Some(reason.into()));
    }
    let reason = match missing(site, server).await? {
        Some(Missing::Agent) => site_redis::old_agent(server),
        Some(Missing::Redis) => Some(format!("Horizon needs Redis, and {} has no Redis yet.", site.name)),
        Some(Missing::Queue) => Some("Horizon does only jobs in Redis. Move the queue to Redis first.".into()),
        None if !site.environment_changes.0.is_empty() => {
            Some("Some settings on the page Environment are not in use yet. Restart the app there first.".into())
        }
        None => None,
    };
    Ok(reason)
}

/// Why the queue has to stay in the Redis of the site. Without it Horizon would only fail and start again, and nobody
/// would do the jobs.
pub(super) fn keeps_redis(site: &Site) -> Option<String> {
    if site.horizon {
        return Some(
            "Horizon does the jobs of this site, and it needs the queue in Redis. Choose the usual workers in Settings \
             first."
                .into(),
        );
    }
    site.horizon_there.then(|| {
        "Horizon can still run on the server, because the change to the usual workers is not there yet. Try again when \
         it is."
            .into()
    })
}

/// A change of the environment must not take the queue away from Horizon either. `old` is the environment before it.
pub(super) fn check_change(site: &Site, old: &str) -> laravel::Result<()> {
    let leaves = site_redis::queue_would_be_there(site, old) && !site_redis::queue_is_there(site);
    match keeps_redis(site).filter(|_| leaves) {
        // The second one is for a caller that has no fields.
        Some(reason) => Err(InvalidInput::new()
            .with("key", reason.clone())
            .with("horizon", reason)
            .into()),
        None => Ok(()),
    }
}

/// The choice between Horizon and the usual workers.
#[derive(Serialize)]
pub struct HorizonChoice {
    /// The live release has it. `None` when nobody read that release yet.
    in_app: Option<bool>,
    missing: Option<Missing>,
}

impl HorizonChoice {
    /// The site comes with its server. `None` when there is nothing to choose.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let in_app = AppNeeds::of(site).await?.horizon;
        if in_app != Some(true) && !site.horizon {
            return Ok(None);
        }
        Ok(Some(Self {
            in_app,
            missing: missing(site, &site.server).await?,
        }))
    }
}

/// Without its Redis, Horizon cannot work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RedisState {
    Answers,
    /// It can only be busy.
    Silent,
    Stopped,
}

/// How Horizon is now, as its server says it.
#[derive(Serialize)]
pub struct HorizonNow {
    redis: RedisState,
    /// The server has Horizon for this site. After a failed setup that can be another one than the choice.
    there: bool,
    #[serde(flatten)]
    status: HorizonStatus,
    /// Nobody did a job for a minute, so it does not only start.
    quiet: bool,
    /// The part of `config/horizon.php` that it takes. `None`: the settings of the site do not say it.
    app_env: Option<String>,
    /// The app does not have its new `APP_ENV` yet.
    app_env_waits: bool,
}

const APP_ENV: &str = "APP_ENV";

/// For this long nothing may run, such as after a deploy.
const STARTS: i64 = 60;

impl HorizonNow {
    /// The site comes with its server. `None` when it has no Horizon, or when the server does not say it.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if !(site.horizon || site.horizon_there) || site_redis::old_agent(&site.server).is_some() {
            return Ok(None);
        }
        let remote = laravel::resolve::<dyn Remote>().await?;
        let Ok(redis) = site_redis::status(&*remote, site, &site.server).await else {
            return Ok(None);
        };
        let there = redis.horizon.is_some();
        if !there && !site.horizon {
            return Ok(None);
        }
        let status = redis.horizon.unwrap_or_default();
        let app_env_waits = site.environment_changes.iter().any(|key| key == APP_ENV);
        Ok(Some(Self {
            redis: match (redis.running, redis.stopped) {
                (true, _) => RedisState::Answers,
                (false, false) => RedisState::Silent,
                (false, true) => RedisState::Stopped,
            },
            there,
            quiet: there && is_quiet(site, &status).await?,
            app_env: app_env(site).filter(|_| !app_env_waits),
            app_env_waits,
            status,
        }))
    }
}

/// Only when everybody who sees the site may read it.
fn app_env(site: &Site) -> Option<String> {
    let readable = site.environment_config_keys.iter().any(|key| key == APP_ENV);
    environments::last_value(environments::contents(site), APP_ENV)
        .flatten()
        .filter(|_| readable)
}

/// The page asks a few times a minute, and each look keeps the time of the first one that saw nothing. After a longer
/// break it begins again, because nobody knows what was between.
async fn is_quiet(site: &Site, status: &HorizonStatus) -> laravel::Result<bool> {
    let key = format!("site:horizon-quiet:{}", site.public_id);
    let works = match status.runs {
        Runs::Horizon => status.processes > 0,
        Runs::UsualWorker => true,
        Runs::Nothing => false,
    };
    if works {
        cache::forget(&key).await?;
        return Ok(false);
    }
    let now = laravel::now().timestamp().as_second();
    let since = cache::get::<i64>(&key).await?.unwrap_or(now);
    cache::put(&key, since, 2.minutes()).await?;
    Ok(now - since >= STARTS)
}
