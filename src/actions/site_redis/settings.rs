//! What Sokmo writes into the environment of a site for its Redis, and why. Only decisions: nothing here asks a server
//! or the database.
//!
//! The rules come from the sources of the three frameworks. PHP reads a host and a port, or an address that wins over
//! them. Rust and Go read only the address.

use serde::Serialize;
use sokmo_engine::redis;

use super::super::environments::{is_blank, raw_value, value_in};
use super::lines::written;
use super::link::Link;
use crate::models::{RedisPlaces, Runtime, Why};

pub(super) const CACHE: &str = "CACHE_STORE";
pub(super) const QUEUE: &str = "QUEUE_CONNECTION";
pub(super) const SESSIONS: &str = "SESSION_DRIVER";
pub(super) const HOST: &str = "REDIS_HOST";
pub(super) const PORT: &str = "REDIS_PORT";
pub(super) const URL: &str = "REDIS_URL";
pub(super) const CLIENT: &str = "REDIS_CLIENT";
pub(super) const USERNAME: &str = "REDIS_USERNAME";
pub(super) const PASSWORD: &str = "REDIS_PASSWORD";
const PREFIX: &str = "REDIS_PREFIX";
const HORIZON_PREFIX: &str = "HORIZON_PREFIX";
const DATABASE: &str = "REDIS_DB";
const CACHE_DATABASE: &str = "REDIS_CACHE_DB";
const CACHE_CONNECTION: &str = "REDIS_CACHE_CONNECTION";
const QUEUE_CONNECTION: &str = "REDIS_QUEUE_CONNECTION";
/// How long a worker may have a job before another one gets it too. The database and Redis have a key each, and only
/// Laravel for PHP reads them.
const RETRY_DATABASE: &str = "DB_QUEUE_RETRY_AFTER";
const RETRY_REDIS: &str = "REDIS_QUEUE_RETRY_AFTER";
/// The queue of a job that names none. The two have a key each too, in all three frameworks.
const NAME_DATABASE: &str = "DB_QUEUE";
const NAME_REDIS: &str = "REDIS_QUEUE";
const USUAL_NAME: &str = "default";
const SESSION_CONNECTION: &str = "SESSION_CONNECTION";

/// What Laravel itself or Sokmo writes for the three places. Any other value is the choice of a person.
const USUAL_PLACES: &[&str] = &["", "database", "file", "array", "sync", "cookie", "redis"];

/// What is known about the app from its code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppNeeds {
    /// `None` when nobody read the live release yet.
    pub horizon: Option<bool>,
    /// Whether it is built with Redis. `None` when nobody read that yet. PHP and Go always are.
    pub built_with_redis: Option<bool>,
}

/// A site, as far as these decisions need it.
pub struct App<'a> {
    pub runtime: Runtime,
    pub site_id: u64,
    /// The name of its unit. Unlike the name and the domain, it never changes.
    pub slug: &'a str,
    pub environment: &'a str,
    /// The keys whose values everybody who sees the site may read. Any other one is secret.
    pub config: &'a [String],
    /// Where a site without Redis keeps its cache, queue and sessions.
    pub usual: Vec<(&'static str, String)>,
    pub needs: AppNeeds,
}

/// One line that changes. The new value can be a secret, so this is never sent to a page as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    /// What the app reads now. `None` when nothing is set, or when `hidden` says that it stays secret.
    pub now: Option<String>,
    pub hidden: bool,
    /// `None` takes the line out.
    pub new: Option<String>,
    /// `new` comes from a secret.
    pub new_hidden: bool,
    pub why: Option<Why>,
}

/// Why this app cannot use a Redis from Sokmo as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unfit {
    OwnRedis,
    OneDatabase,
    OneConnection,
    NotBuiltWithRedis,
}

impl Unfit {
    pub fn message(self) -> &'static str {
        match self {
            Self::OwnRedis => {
                "This site uses its own Redis already. To get one from Sokmo, take REDIS_HOST, REDIS_PORT and \
                 REDIS_URL out on the page Environment first."
            }
            Self::OneDatabase => {
                "The cache and the rest would be in the same database of Redis, so clearing the cache would delete \
                 jobs and sign-ins too. Give REDIS_DB and REDIS_CACHE_DB two different numbers on the page \
                 Environment, or take them out. REDIS_URL may name no number."
            }
            Self::OneConnection => {
                "The cache would use the same connection of Redis as the queue or the sign-ins, so clearing the cache \
                 would delete them too. Take REDIS_CACHE_CONNECTION, REDIS_QUEUE_CONNECTION and SESSION_CONNECTION out \
                 on the page Environment, and Laravel keeps them apart."
            }
            Self::NotBuiltWithRedis => {
                "This app is built without Redis, so it would not start with it. Add the feature \"redis\" to \
                 laravel-rust in Cargo.toml and deploy, then come back."
            }
        }
    }
}

impl App<'_> {
    /// What the app reads. `None` when the key is not there, or when only the app can say it.
    pub(super) fn value(&self, key: &str) -> Option<String> {
        value_in(self.environment, key, self.runtime).flatten()
    }

    pub(super) fn has(&self, key: &str) -> bool {
        value_in(self.environment, key, self.runtime).is_some()
    }

    pub(super) fn unresolved(&self, key: &str) -> bool {
        value_in(self.environment, key, self.runtime) == Some(None)
    }

    /// Laravel reads some words as nothing, such as `null`.
    pub(super) fn is_set(&self, key: &str) -> bool {
        value_in(self.environment, key, self.runtime).is_some_and(|value| !is_blank(value.as_deref()))
    }

    /// Whether it is there with a word for nothing, and the app takes that. Only Laravel for PHP does: the usual value of
    /// its config counts for a line that is not there. The other two take it here too.
    fn is_nothing(&self, key: &str) -> bool {
        self.runtime == Runtime::Php && self.has(key) && !self.is_set(key)
    }

    /// The name of a connection. For PHP, Laravel takes "default" for every name that PHP reads as false.
    fn connection_name(&self, key: &str, usual: &str) -> String {
        let named = self.is_set(key).then(|| self.value(key).unwrap_or_default());
        let no_name = |name: &String| {
            let words = ["false", "(false)", "0"];
            self.runtime == Runtime::Php && words.iter().any(|word| name.eq_ignore_ascii_case(word))
        };
        if self.is_nothing(key) || named.as_ref().is_some_and(no_name) {
            "default".to_owned()
        } else {
            named.unwrap_or_else(|| usual.to_owned())
        }
    }

    pub(super) fn is(&self, key: &str, wanted: &str) -> bool {
        self.value(key).as_deref() == Some(wanted)
    }

    pub(super) fn socket(&self) -> Vec<(&'static str, Option<String>)> {
        let socket = redis::socket(self.slug);
        match self.runtime {
            Runtime::Unknown => Vec::new(),
            Runtime::Php => vec![
                (HOST, Some(socket)),
                (PORT, Some("0".to_owned())),
                // The other client, predis, cannot use a socket in this way.
                (CLIENT, Some("phpredis".to_owned())),
                (URL, None),
                (USERNAME, None),
                (PASSWORD, None),
            ],
            Runtime::Rust => vec![(URL, Some(format!("redis+unix://{socket}")))],
            Runtime::Go => vec![(URL, Some(format!("unix://{socket}")))],
        }
    }

    /// Nobody may read this value on a page, in the history of the changes or in the Diary.
    fn is_secret(&self, key: &str) -> bool {
        // An address can hold a password too.
        self.is_set(key) && (matches!(key, PASSWORD | URL) || !self.config.iter().any(|name| name == key))
    }

    /// What it keeps in a Redis now, whichever one that is.
    pub fn places(&self) -> RedisPlaces {
        RedisPlaces {
            cache: self.is(CACHE, "redis"),
            queue: self.is(QUEUE, "redis"),
            sessions: self.is(SESSIONS, "redis"),
        }
    }

    /// Whether a person named a Redis elsewhere. Laravel's example file names one on the same machine, and that is
    /// nobody's choice.
    pub(crate) fn has_own_redis(&self) -> bool {
        let own_url = self.is_set(URL)
            && !self
                .value(URL)
                .is_some_and(|url| is_example_url(&url) || self.mentions(&url));
        // Without a host, Laravel looks at this machine.
        let host = self.value(HOST).filter(|_| self.is_set(HOST));
        let here = !self.is_set(HOST) || host.as_deref().is_some_and(is_this_machine);
        let usual_port = !self.is_set(PORT) || self.is(PORT, "6379") || self.is(PORT, "0");
        let own_host =
            self.runtime == Runtime::Php && !host.is_some_and(|host| self.mentions(&host)) && !(here && usual_port);
        own_url || own_host
    }

    /// The database of a connection by its name. `Err` when the number cannot be read, `Ok(None)` for a connection that
    /// only the app knows.
    fn database(&self, connection: &str) -> Result<Option<u32>, ()> {
        let (key, usual) = match connection {
            "default" => (DATABASE, 0),
            "cache" => (CACHE_DATABASE, 1),
            _ => return Ok(None),
        };
        if !self.is_set(key) {
            // PHP makes a 0 of it.
            return Ok(Some(if self.is_nothing(key) { 0 } else { usual }));
        }
        self.value(key)
            .and_then(|number| number.parse().ok())
            .map(Some)
            .ok_or(())
    }

    /// Whether the queue is in a connection that only the config of the app knows, perhaps to another Redis.
    pub(super) fn names_own_queue_connection(&self) -> bool {
        !matches!(&*self.connection_name(QUEUE_CONNECTION, "default"), "default" | "cache")
    }

    /// Why the queue cannot move to Redis. In there, nobody could count its jobs or move it back.
    pub fn queue_elsewhere(&self) -> Option<&'static str> {
        (!self.places().queue && self.names_own_queue_connection()).then_some(
            "REDIS_QUEUE_CONNECTION on the page Environment names a connection of your app, and Sokmo cannot tell \
             which Redis it leads to. So the queue stays where it is. Take that line out to move the queue to Redis.",
        )
    }

    /// Clearing the cache empties its whole database, so nothing else may be in there.
    fn mixes(&self, sessions: bool) -> Option<Unfit> {
        // A number in the address counts for all of them.
        if self.link() == Link::Ours && self.value(URL).is_some_and(|url| url.contains("db=")) {
            return Some(Unfit::OneDatabase);
        }
        let cache_connection = self.connection_name(CACHE_CONNECTION, "cache");
        let cache = self.database(&cache_connection);
        let mut others = vec!["default".to_owned(), self.connection_name(QUEUE_CONNECTION, "default")];
        // Elsewhere it is a connection of the database.
        if sessions {
            others.push(self.connection_name(SESSION_CONNECTION, "default"));
        }
        // Also one that only the app knows.
        if others.contains(&cache_connection) {
            return Some(Unfit::OneConnection);
        }
        let mixed = others.iter().any(|other| match (cache, self.database(other)) {
            (Ok(Some(cache)), Ok(Some(other))) => cache == other,
            (Err(()), _) | (_, Err(())) => true,
            _ => false,
        });
        mixed.then_some(Unfit::OneDatabase)
    }

    /// Why the app cannot have these places in Redis. Leaving it is always possible.
    pub fn unfit(&self, places: RedisPlaces) -> Option<Unfit> {
        if self.has_own_redis() {
            Some(Unfit::OwnRedis)
        } else if self.runtime == Runtime::Rust && self.needs.built_with_redis == Some(false) {
            Some(Unfit::NotBuiltWithRedis)
        } else {
            self.mixes(places.sessions)
        }
    }

    /// The same in words, with the one place that has a reason of its own.
    pub(super) fn cannot_have(&self, places: RedisPlaces) -> Option<&'static str> {
        let unfit = self.unfit(places).map(Unfit::message);
        unfit
            .or_else(|| self.queue_elsewhere().filter(|_| places.queue))
            .or_else(|| self.queue_blocked(places.queue))
    }

    /// The queue name and PHP retry time go along unless the destination has its own.
    pub fn queue_blocked(&self, to_redis: bool) -> Option<&'static str> {
        let (from, to, words) = if to_redis {
            (
                NAME_DATABASE,
                NAME_REDIS,
                "DB_QUEUE has a $ in its line, so Sokmo cannot tell the name of your queue. Enter the plain name on the \
                 Environment page first.",
            )
        } else {
            (
                NAME_REDIS,
                NAME_DATABASE,
                "REDIS_QUEUE has a $ in its line, so Sokmo cannot tell the name of your queue. Enter the plain name on \
                 the Environment page first.",
            )
        };
        // Without a queue in the database there is no name to take back.
        let goes = self.places().queue != to_redis && (to_redis || self.usual_value(QUEUE) == Some("database"));
        // What a $ means depends on the loader, the quotes and the lines around it. No usual name has one.
        let unsure = || raw_value(self.environment, from, self.runtime).is_some_and(|raw| raw.contains('$'));
        if !goes {
            return None;
        }
        if !self.is_set(to) && unsure() {
            return Some(words);
        }
        if self.runtime != Runtime::Php {
            return None;
        }
        if to_redis && !self.is_set(RETRY_REDIS) && self.unresolved(RETRY_DATABASE) {
            return Some(
                "DB_QUEUE_RETRY_AFTER has a $ in its line, so Sokmo cannot tell when to retry a job. Enter the number \
                 of seconds on the Environment page first.",
            );
        }
        (!to_redis && !self.is_set(RETRY_DATABASE) && self.unresolved(RETRY_REDIS)).then_some(
            "REDIS_QUEUE_RETRY_AFTER has a $ in its line, so Sokmo cannot tell when to retry a job. Enter the number \
             of seconds on the Environment page first.",
        )
    }

    fn change(&self, key: &'static str, new: Option<String>, why: Option<Why>) -> Setting {
        let hidden = self.is_secret(key);
        Setting {
            key,
            now: self.value(key).filter(|_| !hidden),
            hidden,
            new,
            new_hidden: false,
            why,
        }
    }

    /// Only lines that are another one afterwards.
    fn is_news(&self, setting: &Setting) -> bool {
        match &setting.new {
            Some(new) => !self.is(setting.key, new),
            None => self.has(setting.key),
        }
    }

    /// The lines that lead the app to its Redis.
    pub fn connection(&self) -> Vec<Setting> {
        if self.is_connected() {
            return Vec::new();
        }
        let mut settings: Vec<Setting> = self
            .socket()
            .into_iter()
            .map(|(key, new)| {
                let why = self.is_set(key).then_some(match key {
                    USERNAME | PASSWORD => Why::ExampleLogin,
                    CLIENT => Why::YourValue,
                    _ => Why::ExampleAddress,
                });
                self.change(key, new, why)
            })
            .collect();
        // Only now: in a Redis that the app uses already, another prefix would hide what is there.
        if self.runtime == Runtime::Php {
            let name = format!("{}-{}", self.slug, self.site_id);
            if !self.has(PREFIX) {
                settings.push(self.change(PREFIX, Some(format!("{name}-")), Some(Why::FixedPrefix)));
            }
            if self.needs.horizon == Some(true) && !self.has(HORIZON_PREFIX) {
                let prefix = Some(format!("{name}-horizon:"));
                settings.push(self.change(HORIZON_PREFIX, prefix, Some(Why::FixedPrefix)));
            }
        }
        settings.retain(|setting| self.is_news(setting));
        settings
    }

    /// What Sokmo writes for a site of this kind without Redis.
    fn usual_value(&self, key: &str) -> Option<&str> {
        let values = self.usual.iter().rev();
        values
            .filter(|(name, _)| *name == key)
            .map(|(_, value)| value.as_str())
            .next()
    }

    /// Whether somebody gave this key another value than Sokmo. `sync` or `file` can be a choice too, where this site
    /// had the database.
    pub(super) fn is_theirs(&self, key: &str) -> bool {
        value_in(self.environment, key, self.runtime)
            .is_some_and(|now| now.as_deref() != Some("") && now.as_deref() != self.usual_value(key))
    }

    /// The lines that put one of the three into Redis, or back to where a site without Redis has it.
    pub fn moved(&self, key: &'static str, to_redis: bool) -> Vec<Setting> {
        let own = self.is_set(key) && self.value(key).is_none_or(|now| !USUAL_PLACES.contains(&&*now));
        let new = if to_redis {
            Some("redis".to_owned())
        } else {
            self.usual_value(key).map(str::to_owned)
        };
        let mut settings = vec![self.change(key, new, own.then_some(Why::YourValue))];
        if key == QUEUE {
            let time = (RETRY_DATABASE, RETRY_REDIS, Why::LongJobs);
            let name = (NAME_DATABASE, NAME_REDIS, Why::SameQueue);
            let time = (self.runtime == Runtime::Php).then_some(time);
            for (database, redis, why) in time.into_iter().chain([name]) {
                let (from, to) = if to_redis { (database, redis) } else { (redis, database) };
                let along = if self.is_set(from) {
                    self.value(from)
                } else {
                    (from == NAME_DATABASE || from == NAME_REDIS).then(|| USUAL_NAME.to_owned())
                };
                let along = along.filter(|value| !self.is_set(to) && (value != USUAL_NAME || self.is_nothing(to)));
                if let Some(value) = along {
                    let mut line = self.change(to, Some(value), Some(why));
                    line.new_hidden = self.is_secret(from);
                    settings.push(line);
                }
            }
        }
        settings.retain(|setting| self.is_news(setting));
        settings
    }

    /// Only a plain queue name that may be shown on the page.
    pub(in crate::actions) fn database_queue(&self) -> Option<String> {
        if self.is_secret(NAME_DATABASE) {
            return None;
        }
        self.queue_name(self.environment, NAME_DATABASE)
            .filter(|name| sokmo_engine::is_queue_name(name))
    }

    fn queue_name(&self, environment: &str, key: &str) -> Option<String> {
        match value_in(environment, key, self.runtime) {
            None => Some(USUAL_NAME.to_owned()),
            Some(name) if is_blank(name.as_deref()) && self.runtime != Runtime::Php => Some(USUAL_NAME.to_owned()),
            Some(Some(name)) if !is_blank(Some(&name)) => Some(name),
            _ => None,
        }
    }

    /// The queue that new jobs go to after a move, when none of the workers looks there. A secret name is only called
    /// by its key. Without a list the workers look where the app does.
    pub fn unwatched(&self, to_redis: bool, looked_at: &[String]) -> Option<String> {
        if looked_at.is_empty() {
            return None;
        }
        let moved = written(self.environment, &self.moved(QUEUE, to_redis));
        let key = if to_redis { NAME_REDIS } else { NAME_DATABASE };
        let Some(name) = self.queue_name(&moved, key) else {
            return Some(key.to_owned());
        };
        let secret = self.is_secret(NAME_DATABASE) || self.is_secret(NAME_REDIS);
        (!looked_at.contains(&name)).then(|| if secret { key.to_owned() } else { name })
    }

    fn all_moved(&self, to: RedisPlaces) -> Vec<Setting> {
        let now = self.places();
        [
            (CACHE, now.cache, to.cache),
            (QUEUE, now.queue, to.queue),
            (SESSIONS, now.sessions, to.sessions),
        ]
        .into_iter()
        .filter(|(_, now, to)| now != to)
        .flat_map(|(key, _, to)| self.moved(key, to))
        .collect()
    }

    /// What the environment needs so that the site keeps `places` in its own Redis.
    pub fn with_redis(&self, places: RedisPlaces) -> Vec<Setting> {
        let mut settings = self.connection();
        settings.extend(self.all_moved(places));
        settings
    }

    /// What it needs so that nothing of it leads to the Redis from Sokmo. A site that a person connected elsewhere
    /// since keeps that.
    pub fn without_redis(&self) -> Vec<Setting> {
        let mut settings = if self.is_connected() {
            self.all_moved(RedisPlaces::default())
        } else {
            Vec::new()
        };
        settings.extend(self.address_lines().map(|key| self.change(key, None, None)));
        settings
    }

    /// Why a value from a pasted file may not quietly replace this key: the site has a Redis from Sokmo, and the file is
    /// often from another machine.
    pub fn holds(&self, key: &str) -> Option<&'static str> {
        if !self.is_connected() {
            return None;
        }
        let leads = self.socket().iter().any(|(name, _)| *name == key) || key == URL;
        let places = self.places();
        match key {
            _ if leads => Some("Sokmo sets this for the site’s own Redis."),
            PREFIX | HORIZON_PREFIX if self.runtime == Runtime::Php => {
                Some("With another prefix, the app no longer finds what it has in Redis.")
            }
            DATABASE | CACHE_DATABASE | CACHE_CONNECTION | QUEUE_CONNECTION => {
                Some("With another database, the app no longer finds what it has in Redis.")
            }
            QUEUE if places.queue => Some("Jobs can still wait in Redis. Move the queue on the page Redis."),
            CACHE if places.cache => Some("The site keeps its cache in Redis."),
            SESSIONS if places.sessions => Some("The site keeps its sign-ins in Redis."),
            _ => None,
        }
    }
}

fn is_this_machine(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

/// Such as `redis://:secret@127.0.0.1:6379/0`.
fn is_example_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "redis" | "tcp")
            && url.host_str().is_some_and(is_this_machine)
            && url.port().is_none_or(|port| port == 6379)
    })
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
