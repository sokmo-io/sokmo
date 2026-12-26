//! What the PHP of a site really used, to show beside the values that people choose.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;

/// The first sokmo-agent that counts.
pub const USAGE_AGENT: (u64, u64, u64) = (0, 15, 0);

/// How far back the numbers go.
pub const DAYS: u64 = 7;

/// The highest number, and when it was seen. All times are seconds since 1970 by the server's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peak {
    /// The number itself.
    pub most: u64,
    /// At most a few minutes after it happened.
    pub at: u64,
}

/// How often something happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Times {
    /// How often.
    pub count: u64,
    /// The last time.
    pub last: u64,
}

/// One day, or the last [`DAYS`] together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhpUsage {
    /// When the counting began.
    pub since: u64,
    /// Requests that PHP answered.
    pub requests: u64,
    /// Bytes that one request used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<Peak>,
    /// Requests that PHP worked on at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy: Option<Peak>,
    /// Bytes that a visitor sent with one request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload: Option<Peak>,
    /// Milliseconds that count for the time limit: PHP's own work, without waiting for a database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Peak>,
    /// Milliseconds of the slowest request, with all waiting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slowest: Option<Peak>,
    /// Every process was busy at once, so the next visitor waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full: Option<Times>,
    /// Requests that stopped because they needed more memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_memory: Option<Times>,
    /// Requests that stopped because they took too long.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_time: Option<Times>,
    /// Forms that lost fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub too_many_fields: Option<Times>,
}

/// The agent's answer for one site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteUsage {
    /// The site's ID.
    pub site: u64,
    /// When the server was read.
    pub read_at: u64,
    /// Processes that run now. `None` when PHP does not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<u64>,
    /// Up to when the server's log was read, where the failures stand. The first agents that count
    /// leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_read_at: Option<u64>,
    /// Since when the failures count: they begin again when the agent sees other values than the last
    /// time, and after a time of which it could not read the log. It does not see values that changed
    /// and changed back in between.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failures_since: Option<u64>,
    /// Bytes of `laravel.log`, which nothing makes smaller. The first agents that count leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_file: Option<u64>,
    /// The last [`DAYS`].
    #[serde(flatten)]
    pub usage: PhpUsage,
}

/// Counts what is new, and asks for the last days of every PHP site.
pub fn read() -> RemoteCommand {
    RemoteCommand {
        key: "php.usage".into(),
        script: format!("{HELPER} php usage"),
        display: "Read what PHP used".into(),
        stdin: None,
        timeout: Duration::from_secs(120),
    }
}

/// The answer to [`read`]. `None` when it is something else.
pub fn parse(output: &str) -> Option<Vec<SiteUsage>> {
    serde_json::from_str(output.trim()).ok()
}

impl Peak {
    /// Of two equal ones, the later.
    #[must_use]
    pub fn higher(one: Option<Self>, other: Option<Self>) -> Option<Self> {
        one.into_iter().chain(other).max_by_key(|peak| (peak.most, peak.at))
    }
}

impl Times {
    fn sum(one: Option<Self>, other: Option<Self>) -> Option<Self> {
        one.into_iter().chain(other).reduce(|a, b| Self {
            count: a.count.saturating_add(b.count),
            last: a.last.max(b.last),
        })
    }

    /// Once more.
    pub fn add(times: &mut Option<Self>, at: u64) {
        *times = Self::sum(*times, Some(Self { count: 1, last: at }));
    }
}

impl PhpUsage {
    /// Without the failures. They say nothing about new values.
    #[must_use]
    pub fn without_failures(self) -> Self {
        Self {
            full: None,
            out_of_memory: None,
            out_of_time: None,
            too_many_fields: None,
            ..self
        }
    }

    /// Both together.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self {
            since: match (self.since, other.since) {
                (0, since) | (since, 0) => since,
                (one, two) => one.min(two),
            },
            requests: self.requests.saturating_add(other.requests),
            memory: Peak::higher(self.memory, other.memory),
            busy: Peak::higher(self.busy, other.busy),
            upload: Peak::higher(self.upload, other.upload),
            work: Peak::higher(self.work, other.work),
            slowest: Peak::higher(self.slowest, other.slowest),
            full: Times::sum(self.full, other.full),
            out_of_memory: Times::sum(self.out_of_memory, other.out_of_memory),
            out_of_time: Times::sum(self.out_of_time, other.out_of_time),
            too_many_fields: Times::sum(self.too_many_fields, other.too_many_fields),
        }
    }
}
