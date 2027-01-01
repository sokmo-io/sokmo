//! A Redis that somebody chose together with a new site. The site is set up first, and then the same change adds it as
//! on the page of a site. When that fails, the site works without one, and its page says why.

use std::collections::HashMap;

use laravel::db::Json;
use laravel::model::{create, update};
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::redis::{self, LEAST_LIMIT};

use super::super::environments;
use super::live::Live;
use super::settings::{CACHE, QUEUE, SESSIONS};
use super::{App, AppNeeds, Room, Wish, dispatch, held, old_agent, refusal, room, waiting};
use crate::models::{
    AuditLog, RedisChangeKind, RedisNote, RedisPlaces, RedisStep, Server, ServerStatus, SetupStatus, Site,
    SiteRedisChange, User,
};
use crate::services::remote::Remote;
use crate::support::writes::boxed_transaction;

/// The queue of a new site begins there too, unless it has jobs from elsewhere. Sign-ins stay where a full Redis cannot drop them.
const PLACES: RedisPlaces = RedisPlaces {
    cache: true,
    queue: true,
    sessions: false,
};

/// What is known about the memory of a server.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Memory {
    Enough,
    /// So little that Sokmo does not suggest a Redis there.
    Small,
    /// Nobody has read it yet, so Sokmo suggests nothing.
    Unknown,
}

impl Memory {
    fn of(room: &Room) -> Self {
        match room.memory {
            Some(..1500) => Self::Small,
            Some(_) => Self::Enough,
            None => Self::Unknown,
        }
    }
}

/// What the form of a new site says about the Redis on a server.
#[derive(Debug, Serialize)]
pub struct Offer {
    limit_mb: Option<u32>,
    /// Why a site there cannot have one now.
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal: Option<String>,
    memory: Memory,
    /// What the PHP sites there leave free for every Redis, in MiB.
    #[serde(skip)]
    pub kept_free: u64,
    /// What they leave free for this one.
    kept_mb: Option<u64>,
    /// Why one more PHP site is too much there with this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php_full: Option<String>,
}

impl Offer {
    fn new(server: &Server, room: &Room, kept_free: u64) -> Self {
        Self {
            limit_mb: room.suggested(),
            refusal: cannot(server, room),
            memory: Memory::of(room),
            kept_free,
            kept_mb: room.suggested().map(redis::kept_free),
            php_full: None,
        }
    }

    /// What the PHP sites leave free for every Redis, together with this one.
    pub fn kept_with_this(&self) -> u64 {
        self.kept_free + self.kept_mb.unwrap_or_default()
    }

    /// For each server, by its ID. They come with their latest readings.
    pub async fn of_all(servers: &[Server]) -> laravel::Result<HashMap<u64, Self>> {
        let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
        let others = room::limits_on(&ids).await?;
        let offer = |server: &Server| {
            let bytes = server.latest_metric.as_ref().and_then(|metric| metric.mem_total_bytes);
            let memory = bytes.and_then(|bytes| u64::try_from(bytes / (1024 * 1024)).ok());
            let limits = others.get(&server.id).map_or(&[][..], Vec::as_slice);
            let room = Room::new(memory, limits.iter().map(|limit| u64::from(*limit)).sum());
            let kept_free = limits.iter().map(|limit| redis::kept_free(*limit)).sum();
            (server.id, Self::new(server, &room, kept_free))
        };
        Ok(servers.iter().map(offer).collect())
    }
}

/// A server that is still being set up gets the newest agent, and nobody has read its memory yet.
fn cannot(server: &Server, room: &Room) -> Option<String> {
    let agent = || old_agent(server).filter(|_| server.known_status() == ServerStatus::Ready);
    agent().or_else(|| match room.suggested() {
        Some(_) => None,
        None => room.refusal(&server.name, LEAST_LIMIT),
    })
}

/// Saves the wish with the new site, with the limit that its form showed and never a larger one. The caller holds the
/// lock of the server, so the room stays free for it.
pub async fn plan(user: &User, site: &Site, server: &Server, limit: u32) -> laravel::Result<()> {
    let room = Room::beside(server, site.id).await?;
    if let Some(reason) = cannot(server, &room) {
        invalid!(redis => reason);
    }
    if !room.holds(limit) {
        invalid!(redis => format!(
            "{} has room for a Redis of {} MB now, and not {limit} MB as this form showed. Nothing was created. Look at \
             it again, then create the site.",
            server.name,
            room.suggested().unwrap_or(LEAST_LIMIT)
        ));
    }
    create!(SiteRedisChange {
        site_id: site.id,
        actor: &user.name,
        kind: RedisChangeKind::Add,
        limit_mb: i32::try_from(limit).ok(),
        places: Json(PLACES),
        replaces: Json(Vec::new()),
        step: RedisStep::Setup,
    })
    .await?;
    let meta = json!({ "limit": limit, "places": PLACES });
    let action = RedisChangeKind::Add.action()?;
    AuditLog::for_team(user, site.team_id, action, &site.domain, "started", Some(meta)).await?;
    Ok(())
}

/// Sends what waited for the setup, whose end it does not change. The minute's check does it too.
pub async fn after_setup(site_id: u64) {
    let waits = SiteRedisChange::known_open()
        .filter(SiteRedisChange::site_id.eq(site_id) & SiteRedisChange::step.eq(RedisStep::Setup))
        .value(SiteRedisChange::id)
        .await;
    match waits {
        Ok(Some(change_id)) => dispatch(change_id).await,
        Ok(None) => {}
        Err(error) => tracing::warn!(site_id, %error, "could not look for a Redis that waits for the setup"),
    }
}

/// Where the site keeps things then. A setting that somebody pasted since stays as it is, whatever it says.
fn kept(app: &App<'_>, wished: RedisPlaces) -> RedisPlaces {
    let now = app.places();
    RedisPlaces {
        cache: now.cache || (wished.cache && !app.is_theirs(CACHE)),
        queue: now.queue || (wished.queue && !app.is_theirs(QUEUE)),
        sessions: now.sessions || (wished.sessions && !app.is_theirs(SESSIONS)),
    }
}

/// Names what stays out, because the settings that somebody pasted say so. The page moves only a queue that it can
/// count, so another one has its own words, in `queue_stays`.
fn left_out(app: &App<'_>, wished: RedisPlaces, queue_stays: Option<&str>) -> Option<String> {
    let places = kept(app, wished);
    let queue_out = wished.queue && !places.queue;
    let keys: Vec<&str> = [
        (wished.cache && !places.cache, CACHE),
        (queue_out && queue_stays.is_none(), QUEUE),
    ]
    .into_iter()
    .filter_map(|(out, key)| out.then_some(key))
    .collect();
    let yours = (!keys.is_empty()).then(|| {
        format!(
            "You set {} yourself, so Sokmo left {} as {}. You can move {} to Redis on this page.",
            keys.join(" and "),
            if keys.len() == 1 { "it" } else { "them" },
            if keys.len() == 1 { "it is" } else { "they are" },
            if keys.len() == 1 { "it" } else { "them" },
        )
    });
    let texts: Vec<&str> = yours
        .as_deref()
        .into_iter()
        .chain(queue_stays.filter(|_| queue_out))
        .collect();
    (!texts.is_empty()).then(|| texts.join(" "))
}

/// How a look at a waiting change ends.
pub(super) enum Turn {
    Wait(Option<String>),
    No(String),
    Go,
}

/// Lets the change begin when the site is set up and nothing else works on it.
pub(super) async fn begin(remote: &dyn Remote, change: &SiteRedisChange) -> laravel::Result<Turn> {
    let seen = Site::find_or_fail(change.site_id).await?;
    if seen.setup_status != SetupStatus::Ok {
        return Ok(Turn::Wait(None));
    }
    // The server can take seconds to answer, so its question comes before the locks. A database of somebody else can
    // have jobs before the first deploy.
    let server = Server::find_or_fail(seen.server_id).await?;
    let queue_stays = Box::pin(waiting(remote, &seen, &server)).await.stays();
    boxed_transaction(async || {
        let site = Site::find_or_fail(change.site_id).await?;
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let site = Site::query()
            .filter(Site::id.eq(site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // The answer about the queue was for other settings. The next look asks again.
        if site.setup_status != SetupStatus::Ok || environments::contents(&site) != environments::contents(&seen) {
            return Ok(Turn::Wait(None));
        }
        if let Some(reason) = old_agent(&server) {
            return Ok(Turn::No(reason));
        }
        if let Some(reason) = Box::pin(held(&site, &server)).await? {
            return Ok(Turn::Wait(Some(reason)));
        }
        // A first deploy that was cut off. Sokmo finds out what runs, or the next deploy says it.
        if let Some(reason) = Live::of(&site).refusal() {
            return Ok(Turn::Wait(Some(reason)));
        }
        let app = App::of(&site, AppNeeds::of(&site).await?);
        let stays = app.queue_elsewhere().or_else(|| app.queue_blocked(true));
        let queue_stays = stays.map(str::to_owned).or(queue_stays);
        let mut places = kept(&app, *change.places);
        let mut notes: Vec<(RedisNote, String)> = Vec::new();
        if places.queue
            && let Some(why) = &queue_stays
        {
            if app.places().queue {
                return Ok(Turn::No(why.clone()));
            }
            places.queue = false;
            notes.push((RedisNote::QueueStays, why.clone()));
        }
        notes.extend(left_out(&app, *change.places, queue_stays.as_deref()).map(|text| (RedisNote::KeptYours, text)));
        let note_about = notes.first().map(|(about, _)| *about);
        let texts: Vec<String> = notes.into_iter().map(|(_, text)| text).collect();
        let limit = change.limit_mb.map_or(LEAST_LIMIT, i32::unsigned_abs);
        let wish = Wish::Add {
            unfinished: None,
            limit,
            places: places.into(),
            replaces: Vec::new(),
        };
        if let Some(reason) = Box::pin(refusal(&site, &server, None, &wish)).await? {
            return Ok(Turn::No(reason));
        }
        let mine = SiteRedisChange::known_open()
            .filter(SiteRedisChange::id.eq(change.id) & SiteRedisChange::step.eq(RedisStep::Setup));
        update!(mine {
            step: RedisStep::Server,
            places: Json(places),
            error: None::<String>,
            note: note_about.map(|_| texts.join(" ")),
            note_about,
            // How long it may wait for a busy server counts from now.
            created_at: laravel::now().timestamp(),
        })
        .await?;
        Ok(Turn::Go)
    })
    .await
}
