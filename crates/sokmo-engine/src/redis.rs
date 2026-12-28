//! A Redis for one site: its own Valkey from Ubuntu, as the site's user, on a socket that nobody else can open.
//!
//! The jobs [`crate::job::JobWork::SetRedis`] and [`crate::job::JobWork::RemoveRedis`] change it. All sizes are in
//! MiB, unless a name says something else.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::HELPER;
use crate::horizon::HorizonStatus;
use crate::site::render_template;
use crate::{MAX_WORKERS, RemoteCommand, SiteFile, SiteTarget, TemplateError};

/// The first sokmo-agent that knows the Redis of a site. An older one answers "Invalid job request" and "Unknown
/// operation".
pub const REDIS_AGENT: (u64, u64, u64) = (0, 19, 0);

/// The smallest limit of one Redis.
pub const LEAST_LIMIT: u32 = 16;

/// The largest limit of one Redis.
pub const MOST_LIMIT: u32 = 1024;

/// Whether one Redis may have this limit, on a server with room for it.
pub fn valid_limit(limit: u32) -> bool {
    (LEAST_LIMIT..=MOST_LIMIT).contains(&limit)
}

/// What the limits of all Redis of a server may be together. `memory` is what the server reports.
pub fn most_for_all(memory: u64) -> u64 {
    // The kernel keeps a part of the memory, so a 4 GB server reports less.
    match (memory + 512) / 1024 {
        0..=1 => 64,
        gigabytes => gigabytes * 128,
    }
}

/// What the PHP sites of the server leave free for one Redis: twice its data, while it writes its file anew, and
/// the program.
pub fn kept_free(limit: u32) -> u64 {
    2 * u64::from(limit) + 6
}

/// Where the kernel ends it. More than [`kept_free`], so that it never comes to this.
fn memory_max(limit: u32) -> u64 {
    2 * u64::from(limit) + 32
}

/// The free disk space that it needs: its file can be twice its data before it is written anew, beside the old one.
pub fn disk(limit: u32) -> u64 {
    3 * u64::from(limit)
}

/// The service of a site's Redis.
pub fn unit(slug: &str) -> String {
    format!("{slug}-redis.service")
}

/// Where the app finds it.
pub fn socket(slug: &str) -> String {
    format!("/run/{slug}-redis/redis.sock")
}

/// The folder of the settings of every Redis.
pub const CONFIGS: &str = "/etc/sokmo-redis";

/// The settings of a site's Redis.
pub fn config_path(slug: &str) -> String {
    format!("{CONFIGS}/{slug}.conf")
}

/// The file of [`unit`].
pub fn unit_path(slug: &str) -> String {
    format!("/etc/systemd/system/{}", unit(slug))
}

/// Its data. systemd makes this folder.
pub fn data(slug: &str) -> String {
    format!("/var/lib/{}", state(slug))
}

/// Where the data goes right before it is deleted. No name of a site has a dot.
pub fn given_up(slug: &str) -> String {
    format!("{}.gone", data(slug))
}

fn state(slug: &str) -> String {
    format!("sokmo-redis/{slug}")
}

/// The settings and the unit of a site's Redis, in this order.
pub fn files(site: &SiteTarget, limit: u32) -> Result<[SiteFile; 2], TemplateError> {
    let slug = site.slug();
    let (socket, data, state, config) = (socket(slug), data(slug), state(slug), config_path(slug));
    let (limit, memory_max) = (limit.to_string(), memory_max(limit).to_string());
    // Every worker the site can get, so its own files say nothing of Redis.
    let mut before = vec![site.web_unit(), site.scheduler_unit()];
    before.extend((1..=MAX_WORKERS).map(|number| format!("{slug}-worker@{number}.service")));
    let before = before.join(" ");
    let values = [
        ("domain", site.domain.as_str()),
        ("site", slug),
        ("user", site.user.as_str()),
        ("socket", &socket),
        ("data", &data),
        ("state", &state),
        ("config", &config),
        ("limit", &limit),
        ("memory_max", &memory_max),
        ("before", &before),
    ];
    let config = SiteFile {
        contents: render_template("site-redis.conf", include_str!("redis/site-redis.conf"), &values)?,
        path: config.clone(),
    };
    let unit = SiteFile {
        contents: render_template("site-redis.service", include_str!("redis/site-redis.service"), &values)?,
        path: unit_path(slug),
    };
    Ok([config, unit])
}

/// What a job made: enough for the app to use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedisReady {
    /// The version of the program, such as `9.0.6`.
    pub version: String,
    /// Its limit.
    pub limit_mb: u32,
    /// Where the app finds it.
    pub socket: String,
}

/// How the Redis of a site is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedisStatus {
    /// Whether it answers.
    pub running: bool,
    /// systemd says that it does not run. Without this and `running` it only did not answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// The version that runs.
    #[serde(default)]
    pub version: Option<String>,
    /// What it holds now, in bytes.
    #[serde(default)]
    pub used_bytes: Option<u64>,
    /// What it may hold, in bytes. `None` for a site that has no Redis.
    #[serde(default)]
    pub limit_bytes: Option<u64>,
    /// A removal was cut off, so its limit still counts on the server. The same removal again ends it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removing: bool,
    /// The jobs in all queues: those that wait, are for later or are being worked on. `None` when it does not run,
    /// or has so many keys that a count would take more than two seconds.
    #[serde(default)]
    pub jobs: Option<u64>,
    /// The same jobs by queue. A queue without a job is not in it.
    #[serde(default)]
    pub queues: Option<Vec<QueueJobs>>,
    /// The keys beside the cache, the queues and what Horizon keeps. Only for a [`RedisQuestion`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others: Option<OtherKeys>,
    /// Only for a site with Horizon, also when Redis does not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon: Option<HorizonStatus>,
}

/// The jobs of one queue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueJobs {
    /// `None` for all queues together that have no usual name, or are more than [`MOST_QUEUES`].
    pub name: Option<String>,
    /// The next free worker takes them.
    pub waiting: u64,
    /// They have a time from which on a worker may take them.
    pub later: u64,
    /// A worker has them now, or had them when it was killed. Those come back after the `retry_after` of the app.
    pub working: u64,
}

impl QueueJobs {
    /// All of them.
    pub fn jobs(&self) -> u64 {
        self.waiting.saturating_add(self.later).saturating_add(self.working)
    }
}

/// So many queues have a row of their own in an answer.
pub const MOST_QUEUES: usize = 50;

/// How many keys there are beside those that Sokmo knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherKeys {
    /// Sessions are among them.
    pub count: u64,
    /// `false`: the time was up, so there are at least so many.
    pub whole: bool,
}

/// What the agent has to know to tell the keys apart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisQuestion {
    /// The database that has only the cache. Nobody looks into it. `None`: there is none, and the keys of a cache
    /// count as others.
    #[serde(default)]
    pub cache_database: Option<u16>,
    /// `HORIZON_PREFIX` of the app. `None`: every name with `horizon:` is one of Horizon.
    #[serde(default)]
    pub horizon_prefix: Option<String>,
}

/// Asks how the Redis of a site is. The answer is a [`RedisStatus`]. Needs [`REDIS_AGENT`].
pub fn status(site_id: u64) -> RemoteCommand {
    RemoteCommand {
        key: "redis.status".into(),
        script: format!("{HELPER} redis status {site_id}"),
        display: "Look at the Redis of the site".into(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// The same, with the number of the other keys. It takes up to a second more.
pub fn status_with_keys(site_id: u64, question: &RedisQuestion) -> serde_json::Result<RemoteCommand> {
    Ok(RemoteCommand {
        stdin: Some(serde_json::to_vec(question)?),
        ..status(site_id)
    })
}

#[cfg(test)]
mod tests;
