//! The Redis of a site: who may have one, and how a change of it begins. [`steps`] does the work.
//!
//! The app can use it for anything. Sokmo itself only sets where the cache, the queue and the sessions are, so a Redis
//! with none of the three is as good as any other.

mod doubt;
mod environment;
mod full;
mod lines;
mod link;
mod live;
mod new_site;
mod on_server;
mod room;
mod settings;
mod steps;
mod waiting;
mod wrote;

use laravel::db::Json;
use laravel::model::create;
use laravel::validation::invalid;
use serde_json::json;
use sokmo_engine::redis::REDIS_AGENT;

use super::php_versions::{agent_refusal, at_work, away};
use super::site_protection::live_code;
use super::{baseline, environments, horizon};
use crate::jobs::ChangeSiteRedis;
use crate::models::{
    AuditLog, RedisChangeKind, RedisPlaces, RedisStep, Server, SetupStatus, Site, SiteAppReading, SiteRedis,
    SiteRedisChange, User, Why,
};
use crate::services::remote::Remote;
use crate::support::writes::boxed_transaction;

pub use doubt::note_all;
pub(crate) use full::Fullness;
pub use full::watch;
use live::Live;
pub use new_site::{Offer, after_setup, plan};
pub use room::{Room, kept_free};
pub use settings::{App, AppNeeds, Setting, Unfit};
pub use steps::advance;
pub use waiting::{Waiting, now as waiting, status};
pub use wrote::wrote;

impl<'a> App<'a> {
    pub fn of(site: &'a Site, needs: AppNeeds) -> Self {
        Self::with(site, environments::contents(site), needs)
    }

    /// The same site with another environment, such as the one from before a change.
    fn with(site: &'a Site, environment: &'a str, needs: AppNeeds) -> Self {
        Self {
            runtime: site.runtime,
            site_id: site.id,
            slug: &site.slug,
            environment,
            config: &site.environment_config_keys,
            usual: baseline::values(site, None),
            needs,
        }
    }
}

impl AppNeeds {
    /// From what is known about the code that is live. The last reading can be of a deploy that failed, and that says
    /// nothing about the app that runs. Whether that one has Horizon stays beside the site.
    pub async fn of(site: &Site) -> laravel::Result<Self> {
        let Live::Release(live) = Live::of(site) else {
            return Ok(Self::default());
        };
        let read =
            SiteAppReading::first_where(SiteAppReading::site_id.eq(site.id) & SiteAppReading::release_id.eq(live))
                .await?;
        let facts = read.map(|read| read.facts.0);
        Ok(Self {
            horizon: live_code(site)
                .and_then(|code| code.horizon)
                .or(facts.as_ref().map(|facts| facts.horizon)),
            built_with_redis: facts.and_then(|facts| facts.built_with_redis),
        })
    }
}

/// What the site keeps in a Redis now, by its settings.
pub fn places(site: &Site) -> RedisPlaces {
    App::of(site, AppNeeds::default()).places()
}

/// Whether the app reaches the Redis that Sokmo made for it.
pub fn is_connected(site: &Site) -> bool {
    App::of(site, AppNeeds::default()).is_connected()
}

/// Whether the jobs of a site go to the Redis that Sokmo made for it, as far as its settings say it.
pub(in crate::actions) fn queue_is_there(site: &Site) -> bool {
    queue_would_be_there(site, environments::contents(site))
}

/// The same with this environment.
pub(super) fn queue_would_be_there(site: &Site, environment: &str) -> bool {
    let app = App::with(site, environment, AppNeeds::default());
    app.places().queue && app.is_connected() && !app.names_own_queue_connection()
}

/// The places that a person wants to change. The others stay as they are at that moment, also when somebody else moved
/// them after the page was shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moves {
    pub cache: Option<bool>,
    pub queue: Option<bool>,
    pub sessions: Option<bool>,
}

impl Moves {
    fn on(self, now: RedisPlaces) -> RedisPlaces {
        RedisPlaces {
            cache: self.cache.unwrap_or(now.cache),
            queue: self.queue.unwrap_or(now.queue),
            sessions: self.sessions.unwrap_or(now.sessions),
        }
    }
}

impl From<RedisPlaces> for Moves {
    fn from(all: RedisPlaces) -> Self {
        Self {
            cache: Some(all.cache),
            queue: Some(all.queue),
            sessions: Some(all.sessions),
        }
    }
}

/// What a person asks for.
#[derive(Clone, Debug)]
pub enum Wish {
    Add {
        /// The one that the page showed with a setup that was cut off. `None` for a site without a Redis.
        unfinished: Option<u64>,
        limit: u32,
        places: Moves,
        /// The settings of theirs that the page named, and that get another value.
        replaces: Vec<String>,
    },
    Limit {
        /// The Redis that the page showed. Somebody can have removed it since, and added another one.
        redis: u64,
        limit: u32,
    },
    Move {
        redis: u64,
        places: Moves,
        replaces: Vec<String>,
    },
    Remove {
        redis: u64,
    },
}

impl Wish {
    fn kind(&self) -> RedisChangeKind {
        match self {
            Self::Add { .. } => RedisChangeKind::Add,
            Self::Limit { .. } => RedisChangeKind::Limit,
            Self::Move { .. } => RedisChangeKind::Move,
            Self::Remove { .. } => RedisChangeKind::Remove,
        }
    }

    /// The Redis that it is about, when there is one already.
    fn redis(&self) -> Option<u64> {
        match self {
            Self::Add { unfinished, .. } => *unfinished,
            Self::Limit { redis, .. } | Self::Move { redis, .. } | Self::Remove { redis } => Some(*redis),
        }
    }

    fn limit(&self) -> Option<u32> {
        match self {
            Self::Add { limit, .. } | Self::Limit { limit, .. } => Some(*limit),
            Self::Move { .. } | Self::Remove { .. } => None,
        }
    }

    /// What is in Redis afterwards.
    fn places(&self, now: RedisPlaces) -> RedisPlaces {
        match self {
            Self::Add { places, .. } | Self::Move { places, .. } => places.on(now),
            Self::Limit { .. } => now,
            Self::Remove { .. } => RedisPlaces::default(),
        }
    }

    fn replaces(&self) -> &[String] {
        match self {
            Self::Add { replaces, .. } | Self::Move { replaces, .. } => replaces,
            Self::Limit { .. } | Self::Remove { .. } => &[],
        }
    }
}

impl RedisChangeKind {
    /// Its name in the Diary.
    pub fn action(self) -> laravel::Result<&'static str> {
        Ok(match self {
            Self::Add => "site.redis.add",
            Self::Limit => "site.redis.limit",
            Self::Move => "site.redis.move",
            Self::Remove => "site.redis.remove",
            Self::Unknown => return Err(laravel::Error::msg("Unknown Redis change. Update Sokmo to read it.")),
        })
    }
}

/// Why this server cannot give a site a Redis, whatever the site is.
pub fn old_agent(server: &Server) -> Option<String> {
    agent_refusal(server, "Redis needs", REDIS_AGENT)
}

/// Whether the queue leaves the place where it is now. Adding leads it away from another Redis too, and a removal
/// leaves that one alone.
fn queue_moves(site: &Site, kind: RedisChangeKind, to: RedisPlaces) -> bool {
    let now = places(site);
    match kind {
        RedisChangeKind::Limit | RedisChangeKind::Unknown => false,
        RedisChangeKind::Remove => now.queue && is_connected(site),
        RedisChangeKind::Add | RedisChangeKind::Move => now.queue != to.queue || (now.queue && !is_connected(site)),
    }
}

/// Why nothing of this site can change now, whatever a person asks for.
pub async fn held(site: &Site, server: &Server) -> laravel::Result<Option<String>> {
    if let Some(reason) = old_agent(server).or_else(|| away(server)) {
        return Ok(Some(reason));
    }
    if let Some(reason) = site.finish_removal() {
        return Ok(Some(reason.into()));
    }
    if site.setup_status != SetupStatus::Ok {
        return Ok(Some("Finish the setup of this site first.".into()));
    }
    if site.environment_error.is_some() {
        return Ok(Some(
            "The last change on the page Environment did not work. Repair it there first.".into(),
        ));
    }
    // Without an app nothing waits: the first deploy starts it with all of them.
    if !site.environment_changes.0.is_empty() && Live::of(site) != Live::Nothing {
        return Ok(Some(
            "Some settings on the page Environment are not in use yet. Restart the app there first.".into(),
        ));
    }
    Box::pin(at_work(server, site)).await
}

/// Why this wish cannot come true, apart from work that is running.
async fn refusal(
    site: &Site,
    server: &Server,
    has: Option<&SiteRedis>,
    wish: &Wish,
) -> laravel::Result<Option<String>> {
    let had = has.map_or(0, |redis| redis.limit_mb.unsigned_abs());
    if has.is_some_and(|has| wish.redis().is_some_and(|seen| seen != has.id)) {
        return Ok(Some(
            "This is another Redis than the one that your page showed. Nothing was changed. Look at the page again, \
             and decide then."
                .into(),
        ));
    }
    if has.is_some_and(|has| has.unsure) {
        return Ok(Some(format!(
            "Sokmo does not know yet how the last change of this Redis ended, because {} did not say it. Try again in \
             a minute.",
            server.name
        )));
    }
    let to = wish.places(places(site));
    match (wish, has) {
        (Wish::Add { .. }, Some(has)) if has.ever_ran() => {
            return Ok(Some(format!("{} has a Redis already.", site.name)));
        }
        (Wish::Add { unfinished: None, .. }, Some(_)) => {
            return Ok(Some(format!(
                "The setup of Redis for {} is not finished. Look at the page again, and finish it there.",
                site.name
            )));
        }
        (
            Wish::Add {
                unfinished: Some(_), ..
            },
            None,
        ) => {
            return Ok(Some(
                "The Redis that your page showed is no longer there. Nothing was changed. Look at the page again."
                    .into(),
            ));
        }
        (Wish::Limit { .. } | Wish::Move { .. } | Wish::Remove { .. }, None) => {
            return Ok(Some(format!("{} has no Redis.", site.name)));
        }
        (Wish::Limit { limit, .. }, Some(_)) if *limit == had => {
            return Ok(Some(format!("Redis has this limit already: {had} MB.")));
        }
        (Wish::Move { .. }, Some(_)) if to == places(site) && is_connected(site) => {
            return Ok(Some("The site keeps everything there already.".into()));
        }
        _ => {}
    }
    // The limit is nothing that the app has to know.
    if !matches!(wish, Wish::Limit { .. })
        && let Some(reason) = Live::of(site).refusal()
    {
        return Ok(Some(reason));
    }
    let queue_goes = match wish {
        Wish::Remove { .. } => true,
        Wish::Move { .. } => places(site).queue && !to.queue,
        Wish::Add { .. } | Wish::Limit { .. } => false,
    };
    if queue_goes && let Some(reason) = horizon::keeps_redis(site) {
        return Ok(Some(reason));
    }
    if matches!(wish, Wish::Remove { .. })
        && let Some(reason) = still_leads(site)
    {
        return Ok(Some(reason));
    }
    if matches!(wish, Wish::Remove { .. })
        && is_connected(site)
        && let Some(reason) = App::of(site, AppNeeds::of(site).await?).queue_blocked(false)
    {
        return Ok(Some(reason.into()));
    }
    // The agent takes every smaller limit, also when the others have too much by now.
    if let Some(limit) = wish.limit().filter(|limit| *limit > had)
        && let Some(reason) = Room::beside(server, site.id).await?.refusal(&server.name, limit)
    {
        return Ok(Some(reason));
    }
    Ok(if matches!(wish, Wish::Add { .. } | Wish::Move { .. }) {
        settings_refusal(site, AppNeeds::of(site).await?, wish, to)
    } else {
        None
    })
}

/// Why the settings of the app keep these places out of Redis.
fn settings_refusal(site: &Site, needs: AppNeeds, wish: &Wish, to: RedisPlaces) -> Option<String> {
    let app = App::of(site, needs);
    if let Some(reason) = app.cannot_have(to) {
        return Some(reason.into());
    }
    // The page leaves the queue out then, and the workers can have changed since it was shown.
    let finishes = matches!(
        wish,
        Wish::Add {
            unfinished: Some(_),
            ..
        }
    );
    if finishes && to.queue && !places(site).queue && app.unwatched(true, &site.queues).is_some() {
        return Some(
            "The workers of this site do not look at the queue that its new jobs would go to in Redis, so the jobs \
             would wait. Nothing was changed. Look at the page again."
                .into(),
        );
    }
    let unseen: Vec<&str> = app
        .with_redis(to)
        .into_iter()
        .filter(|setting| setting.why == Some(Why::YourValue))
        .map(|setting| setting.key)
        .filter(|key| !wish.replaces().iter().any(|seen| seen == key))
        .collect();
    if !unseen.is_empty() {
        return Some(format!(
            "You set {} yourself, and Redis needs another value there. Nothing was changed. Look at the page \
             again and agree to it first.",
            unseen.join(", ")
        ));
    }
    None
}

/// Why Redis cannot go: a setting may lead to it that Sokmo would leave as it is.
fn still_leads(site: &Site) -> Option<String> {
    let app = App::of(site, AppNeeds::default());
    let keys = app.still_leads();
    (!keys.is_empty()).then(|| {
        format!(
            "{} on the page Environment may still lead to this Redis, and Sokmo cannot tell what the app does with it. \
             Take it out there, or set it to another place, and then remove Redis.",
            keys.join(", ")
        )
    })
}

/// Saves what a person asks for, and sends it. Nothing is on the server when this returns.
pub async fn start(remote: &dyn Remote, user: &User, site: &Site, wish: Wish) -> laravel::Result<SiteRedisChange> {
    // The server can take seconds to answer, so its questions come before the locks. The change counts again.
    super::site_move::check(site, "redis").await?;
    doubt::settle(remote, site, &Server::find_or_fail(site.server_id).await?).await?;
    if queue_moves(site, wish.kind(), wish.places(places(site))) {
        let server = Server::find_or_fail(site.server_id).await?;
        if away(&server).is_none()
            && let Some(reason) = Box::pin(waiting(remote, site, &server)).await.keeps()
        {
            invalid!(redis => reason);
        }
    }
    let change = boxed_transaction(async || {
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let site = site.lock_for_work(server.team_id).await?;
        if let Some(reason) = Box::pin(held(&site, &server)).await? {
            invalid!(redis => reason);
        }
        if SiteRedisChange::open()
            .filter(SiteRedisChange::site_id.eq(site.id))
            .exists()
            .await?
        {
            invalid!(redis => format!("Sokmo adds the Redis that you chose for {} by itself.", site.name));
        }
        let has = SiteRedis::of(site.id).await?;
        if let Some(reason) = Box::pin(refusal(&site, &server, has.as_ref(), &wish)).await? {
            invalid!(redis => reason);
        }
        let kind = wish.kind();
        let to = wish.places(places(&site));
        let change = create!(SiteRedisChange {
            site_id: site.id,
            actor: &user.name,
            kind,
            limit_mb: wish.limit().and_then(|limit| i32::try_from(limit).ok()),
            places: Json(to),
            replaces: Json(wish.replaces().to_vec()),
            step: match wish {
                Wish::Add { .. } | Wish::Limit { .. } => RedisStep::Server,
                // The site leaves Redis first. Only then may the server take it away.
                Wish::Move { .. } | Wish::Remove { .. } => RedisStep::Environment,
            },
        })
        .await?;
        let meta = match wish {
            Wish::Add { limit, .. } => json!({ "limit": limit, "places": to }),
            Wish::Limit { limit, .. } => {
                json!({ "from": has.map(|redis| redis.limit_mb), "limit": limit })
            }
            Wish::Move { .. } => json!({ "places": to }),
            Wish::Remove { .. } => json!({}),
        };
        AuditLog::for_team(user, site.team_id, kind.action()?, &site.domain, "started", Some(meta)).await?;
        Ok(change)
    })
    .await?;
    dispatch(change.id).await;
    Ok(change)
}

/// The minute's check sends it too, so a queue that is down only delays it.
async fn dispatch(change_id: u64) {
    if let Err(error) = (ChangeSiteRedis { change_id }).dispatch().await {
        tracing::warn!(change_id, %error, "could not queue the change of a Redis");
    }
}

/// Every minute: goes on with the changes that a worker left, and asks what is there where nobody knows it.
pub async fn move_along() -> laravel::Result<()> {
    for change_id in SiteRedisChange::known_open()
        .filter(SiteRedisChange::site_id.is_in(Server::site_ids()))
        .filter(SiteRedisChange::site_id.is_in(Site::work_ids()))
        .pluck(SiteRedisChange::id)
        .await?
    {
        (ChangeSiteRedis { change_id }).dispatch().await?;
    }
    let remote = laravel::resolve::<dyn Remote>().await?;
    Box::pin(doubt::settle_all(&*remote)).await
}
