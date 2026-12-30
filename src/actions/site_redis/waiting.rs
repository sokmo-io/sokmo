//! The jobs of a site that are not done yet, in the place where its queue is now. A queue moves only when there are
//! none: nobody would look for them in the old place.

use serde::Serialize;
use sokmo_engine::redis::{self, RedisStatus};
use sokmo_mcp::QueueDriver;

use super::super::{environments, site_data};
use super::link::Link;
use super::live::Live;
use super::{App, AppNeeds};
use crate::models::{Server, Site};
use crate::services::commands::capture_data;
use crate::services::remote::{Connection, Remote};
use crate::support::counted;

/// With these an app can keep its jobs in another table or database than the one that Sokmo counts.
const ANOTHER_QUEUE: [&str; 2] = ["DB_QUEUE_CONNECTION", "DB_QUEUE_TABLE"];

/// How many jobs are not done: those that wait, are for later or are being worked on, in every queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Waiting {
    None,
    Some {
        jobs: u64,
    },
    /// Nobody can say it now, or ever.
    Unknown {
        why: Uncounted,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Uncounted {
    /// In a Redis that is not from Sokmo.
    OtherRedis,
    /// Such as SQS.
    OtherQueue,
    SqliteFile,
    /// Perhaps in another database than the site's own one.
    OtherDatabase,
    NoAnswer,
    RedisStopped,
    TooMany,
}

impl Uncounted {
    fn message(self) -> &'static str {
        match self {
            Self::OtherRedis => {
                "The jobs of this site may be in a Redis that Sokmo did not make, so Sokmo cannot count them. When the \
                 queue is empty, set QUEUE_CONNECTION to another place on the page Environment first."
            }
            Self::OtherQueue => {
                "This site uses a queue of its own, and Sokmo cannot count its jobs. When it is empty, set \
                 QUEUE_CONNECTION to another place on the page Environment first."
            }
            Self::SqliteFile => {
                "The jobs of this site are in its SQLite file, and Sokmo cannot count them there. So the queue stays \
                 in the database. The cache can move."
            }
            Self::OtherDatabase => {
                "This site may keep its jobs in another database than its own one, so Sokmo cannot count them. The \
                 queue stays where it is."
            }
            Self::NoAnswer => {
                "The server did not say just now how many jobs wait. Nothing was changed. Try again in a minute."
            }
            Self::RedisStopped => {
                "Redis does not run now, so nobody can count its jobs. Nothing was changed. Try again when it runs."
            }
            Self::TooMany => {
                "Redis holds so much that the server could not count the jobs in time. Nothing was changed. Try again."
            }
        }
    }
}

impl Waiting {
    fn of(jobs: u64) -> Self {
        match jobs {
            0 => Self::None,
            jobs => Self::Some { jobs },
        }
    }

    fn unknown(why: Uncounted) -> Self {
        Self::Unknown { why }
    }

    /// Why the queue cannot leave its place now.
    pub(super) fn keeps(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Some { jobs } => Some(format!(
                "{} not done yet, and the queue moves only when it is empty. Let the workers finish them, then try \
                 again.",
                jobs_are(*jobs)
            )),
            Self::Unknown { why } => Some(why.message().into()),
        }
    }
}

impl Waiting {
    /// Why the queue of a new site does not begin in Redis, although somebody chose one.
    pub(super) fn stays(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Some { jobs } => Some(format!(
                "{} not done yet, so the queue stays where it is. Move it on this page when it is empty.",
                jobs_are(*jobs)
            )),
            Self::Unknown {
                why: Uncounted::NoAnswer | Uncounted::RedisStopped | Uncounted::TooMany,
            } => Some(
                "Sokmo could not count the jobs of this site, so the queue stays where it is. You can move it on this \
                 page."
                    .into(),
            ),
            Self::Unknown { why } => Some(why.message().into()),
        }
    }
}

fn jobs_are(jobs: u64) -> String {
    match jobs {
        1 => "1 job is".to_owned(),
        jobs => format!("{} are", counted(jobs, "job")),
    }
}

/// Where the queue of a site is, as far as its settings say it. The one answer for every step of a change.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    /// Jobs do not wait there, or nothing can be there yet.
    Nowhere,
    /// The database that Sokmo made for the site.
    Database,
    /// The Redis that Sokmo made for the site.
    Redis,
    /// So it does not move.
    Unsure(Uncounted),
}

impl Place {
    async fn of(site: &Site, environment: &str) -> laravel::Result<Self> {
        Ok(match environments::queue_in(site, environment).1 {
            QueueDriver::Sync | QueueDriver::Deferred | QueueDriver::Background | QueueDriver::Discard => Self::Nowhere,
            QueueDriver::Database => Self::in_database(site, environment).await?,
            QueueDriver::Redis => Self::in_redis(site, environment),
            QueueDriver::Sqs | QueueDriver::Failover | QueueDriver::Beanstalkd | QueueDriver::Other => {
                Self::Unsure(Uncounted::OtherQueue)
            }
        })
    }

    async fn in_database(site: &Site, environment: &str) -> laravel::Result<Self> {
        let elsewhere = ANOTHER_QUEUE.iter().any(|key| {
            environments::value_in(environment, key, site.runtime).is_some_and(|value| value.as_deref() != Some(""))
        });
        if elsewhere {
            return Ok(Self::Unsure(Uncounted::OtherDatabase));
        }
        if site.uses_program() {
            let own = environments::writes_to_own_database(site, environment).await?;
            return Ok(match own {
                Some(true) => Self::Database,
                _ => Self::Unsure(Uncounted::OtherDatabase),
            });
        }
        // Sokmo made the file empty, and nobody can count in it.
        Ok(match environments::uses_own_file(site, environment) {
            true if Live::of(site) == Live::Nothing => Self::Nowhere,
            true => Self::Unsure(Uncounted::SqliteFile),
            false => Self::Unsure(Uncounted::OtherDatabase),
        })
    }

    fn in_redis(site: &Site, environment: &str) -> Self {
        let app = App::with(site, environment, AppNeeds::default());
        if app.names_own_queue_connection() {
            return Self::Unsure(Uncounted::OtherRedis);
        }
        match app.link() {
            Link::Ours => Self::Redis,
            // The address of the example file. No app of this site ever ran, so nothing of it is there.
            Link::Elsewhere if Live::of(site) == Live::Nothing && !app.has_own_redis() => Self::Nowhere,
            Link::Elsewhere | Link::Unsure => Self::Unsure(Uncounted::OtherRedis),
        }
    }
}

/// Counts in the place where the queue of this site is now. It asks the server each time, also for an app that never
/// ran: its database can have come from another server, with its jobs.
pub async fn now(remote: &dyn Remote, site: &Site, server: &Server) -> Waiting {
    count(remote, site, server, environments::contents(site)).await
}

/// The same with other settings, such as those from before a change. Also without an app: an import brings jobs too.
pub(super) async fn count(remote: &dyn Remote, site: &Site, server: &Server, environment: &str) -> Waiting {
    match Place::of(site, environment).await {
        Ok(Place::Nowhere) => Waiting::None,
        Ok(Place::Database) => in_database(site).await,
        Ok(Place::Redis) => in_redis(remote, site, server).await,
        Ok(Place::Unsure(why)) => Waiting::unknown(why),
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not tell where the queue of a site is");
            Waiting::unknown(Uncounted::NoAnswer)
        }
    }
}

async fn in_database(site: &Site) -> Waiting {
    match Box::pin(site_data::unfinished_jobs(site)).await {
        Ok(jobs) => Waiting::of(jobs),
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not count the jobs of a site");
            Waiting::unknown(Uncounted::NoAnswer)
        }
    }
}

async fn in_redis(remote: &dyn Remote, site: &Site, server: &Server) -> Waiting {
    match status(remote, site, server).await {
        Ok(RedisStatus { jobs: Some(jobs), .. }) => Waiting::of(jobs),
        Ok(RedisStatus { stopped: true, .. }) => Waiting::unknown(Uncounted::RedisStopped),
        Ok(RedisStatus { running: false, .. }) => Waiting::unknown(Uncounted::NoAnswer),
        Ok(_) => Waiting::unknown(Uncounted::TooMany),
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not ask the Redis of a site");
            Waiting::unknown(Uncounted::NoAnswer)
        }
    }
}

/// How the Redis of a site is now, as its server says it.
pub async fn status(remote: &dyn Remote, site: &Site, server: &Server) -> laravel::Result<RedisStatus> {
    status_on(&remote.connect_for_poll(server).await?, site).await
}

/// The same over a connection that is there.
pub(super) async fn status_on(connection: &Connection, site: &Site) -> laravel::Result<RedisStatus> {
    let command = redis::status(site.id);
    let answer = capture_data(&*connection.runner, &command).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(format!(
            "{} failed ({}): {}",
            command.display,
            answer.exit,
            answer.last_line()
        )));
    }
    // Each part of it is a line of its own.
    Ok(serde_json::from_str(&answer.lines.join("\n"))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_empty_queue_may_move() {
        assert_eq!(Waiting::of(0).keeps(), None);
        assert!(Waiting::of(1).keeps().unwrap().starts_with("1 job is not done yet"));
        assert!(Waiting::of(12).keeps().unwrap().starts_with("12 jobs are not done yet"));
        assert!(Waiting::unknown(Uncounted::NoAnswer).keeps().is_some());
    }
}
