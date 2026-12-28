//! The part of a change that the agent does on the server: one job, sent once and followed until it ends.

use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use sokmo_engine::job::{JobAnswer, JobProblem, JobState, JobStatus};
use sokmo_engine::redis::REDIS_AGENT;

use super::super::php_versions::{GIVE_UP_MINUTES, News, ask, silent_since};
use super::super::{agent_updates, restore_tests};
use super::old_agent;
use super::steps::{TRY_AGAIN, done, fail, wait};
use crate::models::{RedisChangeKind, RedisChangeState, RedisStep, Server, Site, SiteRedisChange};
use crate::services::jobs::{self, Next};
use crate::services::remote::{Connection, Remote};
use crate::support::counted;
use crate::support::writes::won;

/// Sends the job to the server. Its ID is saved first, so that the panel finds it after a lost connection.
pub(super) async fn send(
    remote: &dyn Remote,
    change: SiteRedisChange,
    site: &Site,
    mut server: Server,
) -> laravel::Result<Next> {
    let connection = match ready(remote, &change, &mut server).await? {
        Ok(connection) => connection,
        Err(reason) => return fail(&change, reason).await,
    };
    Box::pin(restore_tests::make_way_for(remote, site)).await;
    let job: Uuid = laravel::str::uuid7();
    let id = job.to_string();
    let request = match (change.kind, change.limit_mb) {
        (RedisChangeKind::Remove, _) => jobs::remove_redis(&id, site, false),
        (_, Some(limit)) => jobs::set_redis(&id, site, limit.unsigned_abs()),
        (_, None) => return fail(&change, "This change has no limit.".into()).await,
    };
    if !keep_id(&change, job).await? {
        return Ok(Next::Ask);
    }
    let answer = jobs::start(&connection, &request).await;
    answered(&connection, &change, &server, &id, answer).await
}

/// The connection to a server whose agent knows Redis, or why there is none.
async fn ready(
    remote: &dyn Remote,
    change: &SiteRedisChange,
    server: &mut Server,
) -> laravel::Result<Result<Connection, String>> {
    let connection = match remote.connect(server).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(change_id = change.id, %error, "could not connect for a change of a Redis");
            return Ok(Err(format!(
                "Could not connect to {}. Check the server. {TRY_AGAIN}",
                server.name
            )));
        }
    };
    let has = Box::pin(agent_updates::keep_current_now(&connection, server, REDIS_AGENT)).await?;
    if has.is_none_or(|has| has < REDIS_AGENT) {
        return Ok(Err(old_agent(server).unwrap_or_else(|| {
            format!("{} did not say which agent it has. {TRY_AGAIN}", server.name)
        })));
    }
    Ok(Ok(connection))
}

/// Saves the ID of the job. `false` when another worker was first.
async fn keep_id(change: &SiteRedisChange, job: Uuid) -> laravel::Result<bool> {
    let unsent = SiteRedisChange::open().filter(
        SiteRedisChange::id.eq(change.id)
            & SiteRedisChange::step.eq(RedisStep::Server)
            & SiteRedisChange::job_id.is_null(),
    );
    let saved = update!(unsent {
        state: RedisChangeState::Running,
        job_id: Some(job),
        sent_at: Some(laravel::now().timestamp()),
    })
    .await?;
    won(
        saved,
        SiteRedisChange::query().filter(SiteRedisChange::id.eq(change.id) & SiteRedisChange::job_id.eq(job)),
    )
    .await
}

/// What comes after the server's answer to a new job.
async fn answered(
    connection: &Connection,
    change: &SiteRedisChange,
    server: &Server,
    id: &str,
    answer: laravel::Result<JobAnswer>,
) -> laravel::Result<Next> {
    let busy = format!(
        "{} works on something else now. Sokmo goes on when that is done.",
        server.name
    );
    let error = match answer {
        Ok(JobAnswer::Job(_)) => return Ok(Next::Ask),
        Ok(JobAnswer::Busy { .. }) => return later(change, &busy).await,
        Ok(JobAnswer::Unknown) => {
            let reason = format!("{} did not accept the job. {TRY_AGAIN}", server.name);
            return fail(change, reason).await;
        }
        Err(error) => error,
    };
    // The connection can break after the server took the job. Following it tells.
    tracing::warn!(change_id = change.id, %error, "the server did not confirm the change of a Redis");
    match jobs::status(connection, id).await {
        Ok(JobAnswer::Unknown) if matches!(error.downcast_ref(), Some(JobProblem::SiteBusy)) => {
            later(change, &busy).await
        }
        Ok(JobAnswer::Unknown) if jobs::said_no(&error) => fail(change, error.to_string()).await,
        // Also when it does not know the job yet: it writes that down only after its preparations.
        Ok(_) => Ok(Next::Ask),
        Err(_) => Ok(Next::Silent),
    }
}

/// Puts the job back, so that the next look sends it again. The server did not begin it.
async fn later(change: &SiteRedisChange, note: &str) -> laravel::Result<Next> {
    let long_ago = laravel::now().minus(GIVE_UP_MINUTES.minutes()).timestamp();
    if change.created_at < long_ago {
        let reason = format!("The server worked on something else for two hours. {TRY_AGAIN}");
        return fail(change, reason).await;
    }
    let sent =
        SiteRedisChange::open().filter(SiteRedisChange::id.eq(change.id) & SiteRedisChange::step.eq(RedisStep::Server));
    update!(sent {
        state: RedisChangeState::Queued,
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
        error: Some(note),
    })
    .await?;
    Ok(Next::Later)
}

pub(super) async fn follow(remote: &dyn Remote, change: SiteRedisChange, server: &Server) -> laravel::Result<Next> {
    let Some(job) = change.job_id else {
        return Ok(Next::Ask);
    };
    let sent = change.sent_at.unwrap_or(change.updated_at);
    let silent = silent_since(server, change.error.as_deref(), change.updated_at);
    let (_, news) = Box::pin(ask(remote, server, job, sent, silent)).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(Next::Ask),
        News::NeverStarted(reason) => return fail(&change, format!("{reason} {TRY_AGAIN}")).await,
        News::Silent(note) | News::Newer(note) => {
            wait(&change, Some(&note)).await?;
            return Ok(Next::Silent);
        }
        News::Lost => {
            let reason = format!(
                "{} did not answer for two hours, so Sokmo stopped waiting. It asks the server every minute what is \
                 there now, and this page then shows it.",
                server.name
            );
            return fail(&change, reason).await;
        }
    };
    match status.state {
        JobState::Running => {}
        JobState::Unknown if status.finished_at.is_none() => {}
        JobState::Succeeded => return Box::pin(done(&change, status.redis)).await,
        JobState::Stopped => {
            return fail(&change, format!("It was stopped on the server. {TRY_AGAIN}")).await;
        }
        JobState::Failed | JobState::Unknown => return fail(&change, explain(&status, &change)).await,
    }
    wait(&change, None).await?;
    Ok(Next::Ask)
}

/// Why the server did not do it, in our own words.
fn explain(status: &JobStatus, change: &SiteRedisChange) -> String {
    if let (Some(JobProblem::RedisInUse), Some(count)) = (status.problem, status.redis_jobs) {
        return format!(
            "Redis is still there. {} came in at the last moment, and Sokmo deletes no job. Move the queue back to Redis, let the workers \
             finish, and remove it again.",
            counted(count, "job")
        );
    }
    let reason = status
        .problem
        .map_or("The server did not say why it failed.", JobProblem::message_for_redis);
    let again = matches!(
        status.problem,
        None | Some(JobProblem::Interrupted | JobProblem::PackagesBusy | JobProblem::SiteBusy)
    );
    let mut words = reason.to_owned();
    if again {
        words.push_str(&format!(" {TRY_AGAIN}"));
    }
    if change.kind == RedisChangeKind::Add {
        words.push_str(" The site goes on as before.");
    }
    words
}
