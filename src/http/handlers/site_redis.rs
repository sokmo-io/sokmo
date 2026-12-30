//! The Redis of a site: adding it, its limit, what the site keeps in it, and its removal. The page gets facts, and its
//! words are in the page.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::redis::{self, LEAST_LIMIT, RedisStatus};

use crate::actions::site_redis::{self, App, AppNeeds, Moves, Room, Setting, Unfit, Waiting, Wish};
use crate::models::{
    RedisChangeKind, RedisChangeState, RedisNote, RedisPlaces, RedisStep, Server, Site, SitePolicy, SiteRedis,
    SiteRedisChange, User, Why, Wrote,
};
use crate::services::remote::Remote;

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewRedis {
    /// The Redis that the page showed, to finish a setup that was cut off.
    pub redis: Option<u64>,
    #[validate(required, between(16, 1024))]
    pub limit_mb: u32,
    // What it does not name stays where it is.
    pub cache: Option<bool>,
    pub queue: Option<bool>,
    pub sessions: Option<bool>,
    /// The settings of theirs that the person saw and that get another value.
    #[serde(default)]
    pub replaces: Vec<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<NewRedis>,
) -> laravel::Result<Redirect> {
    let wish = Wish::Add {
        unfinished: input.redis,
        limit: input.limit_mb,
        places: Moves {
            cache: input.cache,
            queue: input.queue,
            sessions: input.sessions,
        },
        replaces: input.replaces,
    };
    Box::pin(site_redis::start(&*remote, &user, &site, wish)).await?;
    Ok(redirect!(super::sites::show, &site, "redis"))
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewLimit {
    /// The Redis that the page showed.
    #[validate(required)]
    pub redis: u64,
    #[validate(required, between(16, 1024))]
    pub limit_mb: u32,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<NewLimit>,
) -> laravel::Result<Redirect> {
    let wish = Wish::Limit {
        redis: input.redis,
        limit: input.limit_mb,
    };
    Box::pin(site_redis::start(&*remote, &user, &site, wish)).await?;
    Ok(redirect!(super::sites::show, &site, "redis"))
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewPlaces {
    #[validate(required)]
    pub redis: u64,
    // What it does not name stays where it is, also when somebody else just moved it.
    pub cache: Option<bool>,
    pub queue: Option<bool>,
    pub sessions: Option<bool>,
    #[serde(default)]
    pub replaces: Vec<String>,
}

/// What the site keeps in Redis.
pub async fn place(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<NewPlaces>,
) -> laravel::Result<Redirect> {
    let wish = Wish::Move {
        redis: input.redis,
        places: Moves {
            cache: input.cache,
            queue: input.queue,
            sessions: input.sessions,
        },
        replaces: input.replaces,
    };
    Box::pin(site_redis::start(&*remote, &user, &site, wish)).await?;
    Ok(redirect!(super::sites::show, &site, "redis"))
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct RemoveRedis {
    #[validate(required)]
    pub redis: u64,
    /// The person saw that everything in it goes, also what the app keeps there itself, and that no backup has it.
    #[validate(accepted.message("Everything in Redis is deleted with it, and no backup has it. Agree to that first."))]
    #[serde(default)]
    pub data_goes: bool,
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<RemoveRedis>,
) -> laravel::Result<Redirect> {
    let wish = Wish::Remove { redis: input.redis };
    Box::pin(site_redis::start(&*remote, &user, &site, wish)).await?;
    Ok(redirect!(super::sites::show, &site, "redis"))
}

/// The page, without what only the server knows.
#[derive(Serialize)]
pub struct SiteRedisPage {
    /// `None` for a site without a Redis.
    redis: Option<Has>,
    /// Whether the settings of the site lead to it. A person can have changed them since.
    connected: bool,
    places: RedisPlaces,
    /// What Sokmo would write, for each thing that a person can choose.
    settings: Settings,
    /// What Sokmo wrote for the Redis that is there.
    wrote: Vec<Wrote>,
    /// Why this app cannot have one as it is.
    unfit: Option<Unfit>,
    /// Why the server cannot, when its agent is too old.
    agent: Option<OldAgent>,
    room: Room,
    choices: Vec<u32>,
    suggested: Option<u32>,
    /// The highest limit that this site can have now.
    highest: Option<u32>,
    least: u32,
    ran: bool,
    horizon: bool,
    /// The queue that new jobs would go to after a move, when no worker looks there.
    unwatched: Option<String>,
    /// The settings name a connection of the app for a queue in Redis, so it cannot move there.
    queue_elsewhere: bool,
    queue_blocked: Option<&'static str>,
    /// Other sites with the same Linux user. They can open its socket too.
    shares_user_with: Vec<String>,
    /// Where it listens on the server.
    socket: String,
}

#[derive(Serialize)]
struct Has {
    /// A change says with it which one it means.
    id: u64,
    limit_mb: i32,
    /// `None` until it ran on the server for the first time.
    version: Option<String>,
    /// The server did not say yet whether it has it.
    unsure: bool,
}

#[derive(Serialize)]
struct OldAgent {
    server: Uuid,
    has: Option<String>,
    needs: String,
}

#[derive(Serialize)]
struct Settings {
    connection: Vec<Line>,
    cache: Vec<Line>,
    queue: Vec<Line>,
    sessions: Vec<Line>,
}

/// One line that Sokmo would write. A secret is only named.
#[derive(Serialize)]
struct Line {
    key: &'static str,
    now: Option<String>,
    hidden: bool,
    new: Option<String>,
    new_hidden: bool,
    why: Option<Why>,
}

fn lines(settings: Vec<Setting>) -> Vec<Line> {
    settings
        .into_iter()
        .map(|set| Line {
            key: set.key,
            now: set.now,
            hidden: set.hidden,
            new: set.new.filter(|_| !set.new_hidden),
            new_hidden: set.new_hidden,
            why: set.why,
        })
        .collect()
}

impl SiteRedisPage {
    /// The site comes with its server.
    pub async fn load(site: &Site) -> laravel::Result<Self> {
        let server: &Server = &site.server;
        let neighbours = Site::query().filter(Site::server_id.eq(site.server_id) & Site::id.ne(site.id));
        let (has, needs, room, neighbours, wrote) = laravel::task::try_join!(
            SiteRedis::of(site.id),
            AppNeeds::of(site),
            Room::beside(server, site.id),
            neighbours.order_by(Site::name).get(),
            site_redis::wrote(site),
        )?;
        let app = App::of(site, needs);
        let places = app.places();
        let old = site_redis::old_agent(server).is_some();
        let (major, minor, patch) = redis::REDIS_AGENT;
        let user = site.unix_user();
        Ok(Self {
            redis: has.map(|has| Has {
                id: has.id,
                limit_mb: has.limit_mb,
                version: has.version,
                unsure: has.unsure,
            }),
            connected: app.is_connected(),
            settings: Settings {
                connection: lines(app.connection()),
                cache: lines(app.moved("CACHE_STORE", !places.cache)),
                queue: lines(app.moved("QUEUE_CONNECTION", !places.queue)),
                sessions: lines(app.moved("SESSION_DRIVER", !places.sessions)),
            },
            places,
            wrote,
            unfit: app.unfit(places),
            agent: old.then(|| OldAgent {
                server: server.public_id,
                has: server.agent_version.clone(),
                needs: format!("{major}.{minor}.{patch}"),
            }),
            choices: room.choices(),
            suggested: room.suggested(),
            highest: room.highest(),
            least: LEAST_LIMIT,
            room,
            ran: site.current_release_id.is_some(),
            horizon: needs.horizon == Some(true),
            unwatched: app.unwatched(!places.queue, &site.queues),
            queue_elsewhere: app.queue_elsewhere().is_some(),
            queue_blocked: app.queue_blocked(!places.queue),
            socket: redis::socket(&site.slug),
            shares_user_with: neighbours
                .into_iter()
                .filter(|other| other.unix_user() == user)
                .map(|other| other.name)
                .collect(),
        })
    }
}

/// The last change, for as long as it says something.
#[derive(Serialize)]
pub struct RedisChangeRow {
    id: u64,
    kind: RedisChangeKind,
    limit_mb: Option<i32>,
    places: RedisPlaces,
    step: RedisStep,
    state: RedisChangeState,
    actor: String,
    /// Why it failed, or why it waits.
    error: Option<String>,
    note: Option<String>,
    note_about: Option<RedisNote>,
    created_at: Timestamp,
    finished_at: Option<Timestamp>,
}

impl RedisChangeRow {
    pub async fn load(site_id: u64) -> laravel::Result<Option<Self>> {
        Ok(SiteRedisChange::latest(site_id).await?.map(|change| Self {
            id: change.id,
            kind: change.kind,
            limit_mb: change.limit_mb,
            places: *change.places,
            step: change.step,
            state: change.state,
            actor: change.actor,
            error: change.error,
            note: change.note,
            note_about: change.note_about,
            created_at: change.created_at,
            finished_at: change.finished_at,
        }))
    }
}

/// What only the server knows, asked for after the page is shown.
#[derive(Serialize)]
pub struct RedisNow {
    /// `None` when the server did not answer, or when there is no Redis.
    status: Option<RedisStatus>,
    /// The jobs that keep the queue where it is.
    waiting: Waiting,
}

impl RedisNow {
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let has = SiteRedis::of(site.id).await?.is_some();
        if site_redis::old_agent(&site.server).is_some() {
            return Ok(None);
        }
        let remote = laravel::resolve::<dyn Remote>().await?;
        let (status, waiting) = laravel::task::join!(
            async {
                if has {
                    site_redis::status(&*remote, site, &site.server).await.ok()
                } else {
                    None
                }
            },
            Box::pin(site_redis::waiting(&*remote, site, &site.server)),
        );
        Ok(Some(Self { status, waiting }))
    }
}
