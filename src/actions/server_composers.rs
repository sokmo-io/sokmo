//! The Composer that builds sites on a server. The agent installs it with the first build, and builds keep it up
//! to date. A person can go back to the one from before, and the server stays with it until somebody wants the
//! newest again.

use laravel::http::client;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use laravel::{cache, db};
use serde_json::json;
use sokmo_engine::build::{BUILD_AGENT, ComposerVersions, newest_composer};
use sokmo_engine::job::{JobAnswer, JobProblem, JobState, JobStatus};

use super::php_versions::{self, News};
use super::{agent_updates, server_builds};
use crate::jobs::ChangeComposer;
use crate::models::{AuditLog, BuildState, Server, ServerComposer, SiteBuild, User};
use crate::services::jobs::{self, Next};
use crate::services::remote::Remote;
use crate::support::writes::won;

const NEWEST: &str = "composer:newest";
const VERSIONS: &str = "https://getcomposer.org/versions";

/// Which version a person wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted<'a> {
    /// The version that the page showed as the newest, when the panel knew it.
    Newest(Option<&'a str>),
    /// The one from before, as the page showed it. Somebody else can have gone back since.
    Before(&'a str),
}

/// Keeps what the agent said last.
pub(super) async fn remember(server_id: u64, has: &ComposerVersions) -> laravel::Result<()> {
    let server = i64::try_from(server_id)?;
    let now = laravel::now().timestamp();
    let (version, before, chosen) = (&has.now, &has.before, has.chosen);
    db::query!(
        "INSERT INTO server_composers (server_id, version, before, chosen, created_at, updated_at)
         VALUES ({server}, {version}, {before}, {chosen}, {now}, {now})
         ON CONFLICT (server_id) DO UPDATE
         SET version = excluded.version, before = excluded.before, chosen = excluded.chosen,
             updated_at = excluded.updated_at
         WHERE (server_composers.version, server_composers.before, server_composers.chosen)
             IS DISTINCT FROM (excluded.version, excluded.before, excluded.chosen)"
    )
    .statement()
    .await?;
    Ok(())
}

pub async fn of(server_id: u64) -> laravel::Result<Option<ServerComposer>> {
    ServerComposer::first_where(ServerComposer::server_id.eq(server_id)).await
}

/// The newest version that getcomposer.org offered, as far as the panel knows.
pub async fn newest() -> Option<String> {
    cache::get::<Option<String>>(NEWEST).await.ok().flatten().flatten()
}

/// Queues the change. Builds of the server wait until it is done.
pub async fn change(user: &User, server: &Server, wanted: Wanted<'_>) -> laravel::Result<()> {
    db::transaction(async |_| {
        let server = Server::query().lock_for_update().find_or_fail(server.id).await?;
        if let Some(reason) = php_versions::away(&server).or_else(|| server_builds::cannot_build(&server, false)) {
            invalid!(composer => reason);
        }
        let Some(mut row) = of(server.id).await? else {
            invalid!(composer => format!("{} has no Composer yet. Its first build installs it.", server.name));
        };
        if row.changing.is_some() {
            invalid!(composer => "Composer is being changed already.");
        }
        let (changing, to) = match wanted {
            Wanted::Newest(Some(shown)) if newest_composer([shown]).is_none() => {
                invalid!(composer => "That is not a version of Composer 2. Look at the versions again.")
            }
            Wanted::Newest(shown) => ("newest", shown),
            Wanted::Before(version) if row.before.as_deref() == Some(version) => ("before", Some(version)),
            Wanted::Before(version) => invalid!(composer => format!(
                "Composer {version} is not the one from before any more. Look at the versions again.")),
        };
        update!(row {
            changing: Some(changing),
            wanted: to.map(str::to_owned),
            asked_at: Some(laravel::now().timestamp()),
            job_id: None::<Uuid>,
            sent_at: None::<Timestamp>,
            silent_since: None::<Timestamp>,
            error: None::<String>,
        })
        .await?;
        let meta = json!({ "from": row.version, "to": to });
        AuditLog::for_team(
            user,
            server.team_id,
            "server.composer",
            &server.name,
            "started",
            Some(meta),
        )
        .await?;
        ChangeComposer { server_id: server.id }.dispatch().await?;
        Ok(())
    })
    .await
}

/// Every minute: goes on with the changes that a worker left, and looks twice a day for a newer version.
pub async fn move_along() -> laravel::Result<()> {
    let changing = ServerComposer::query()
        .filter(ServerComposer::changing.is_not_null())
        .pluck(ServerComposer::server_id)
        .await?;
    for server_id in changing {
        ChangeComposer { server_id }.dispatch().await?;
    }
    if ServerComposer::query().exists().await? && !cache::has(NEWEST).await? {
        let found = look().await;
        if let Err(error) = &found {
            tracing::warn!(%error, "could not look for a newer Composer");
        }
        let found = found.ok().flatten();
        let keep = if found.is_some() { 12.hours() } else { 1.hours() };
        cache::put(NEWEST, &found, keep).await?;
    }
    Ok(())
}

async fn look() -> laravel::Result<Option<String>> {
    let answer: serde_json::Value = client::get(VERSIONS)
        .header("User-Agent", "sokmo")
        .timeout(5.seconds())
        .await?
        .ensure_successful()?
        .json()?;
    let stable = answer["stable"].as_array().into_iter().flatten();
    Ok(newest_composer(stable.filter_map(|one| one["version"].as_str())).map(str::to_owned))
}

/// Sends the change to the server, or asks how it is going.
pub async fn advance(remote: &dyn Remote, server_id: u64) -> laravel::Result<Next> {
    let Some(row) = of(server_id).await?.filter(|row| row.changing.is_some()) else {
        return Ok(Next::Over);
    };
    let server = Server::find_or_fail(server_id).await?;
    if row.job_id.is_some() {
        return Box::pin(follow(remote, &row, &server)).await;
    }
    if building(server_id).await? {
        return Ok(Next::Later);
    }
    match Box::pin(send(remote, &row, server)).await? {
        Ok(next) => Ok(next),
        Err((job, reason)) => {
            settle(&row, job, Some(reason)).await?;
            Ok(Next::Over)
        }
    }
}

async fn building(server_id: u64) -> laravel::Result<bool> {
    SiteBuild::query()
        .filter(SiteBuild::server_id.eq(server_id) & SiteBuild::state.eq(BuildState::Running))
        .exists()
        .await
}

/// The change that this worker read. After it ended, a person can ask for another one in the same row.
fn this_wish(row: &ServerComposer) -> db::Builder<ServerComposer> {
    ServerComposer::query()
        .filter(ServerComposer::id.eq(row.id) & ServerComposer::changing.is_not_null())
        .filter(ServerComposer::asked_at.eq(row.asked_at))
}

/// Takes the change for this worker. The server's row is locked, as for a build: only one of the two can begin.
async fn claim(row: &ServerComposer) -> laravel::Result<Option<Uuid>> {
    let job: Uuid = laravel::str::uuid7();
    let mine = || ServerComposer::query().filter(ServerComposer::id.eq(row.id) & ServerComposer::job_id.eq(job));
    let claimed = db::transaction(async |_| {
        Server::query().lock_for_update().find_or_fail(row.server_id).await?;
        if building(row.server_id).await? {
            return Ok(false);
        }
        let waiting = this_wish(row).filter(ServerComposer::job_id.is_null());
        let saved = update!(waiting {
            job_id: Some(job),
            sent_at: Some(laravel::now().timestamp()),
        })
        .await?;
        won(saved, mine()).await
    });
    Ok(claimed.await?.then_some(job))
}

/// The server works on something that the panel does not know of. The change goes back in line.
async fn wait_again(row: &ServerComposer, job: Uuid, server: &Server) -> laravel::Result<Result<Next, Refused>> {
    let asked = row.asked_at.unwrap_or(row.updated_at);
    if asked < laravel::now().minus(server_builds::WAIT_MINUTES.minutes()).timestamp() {
        let reason = format!(
            "{} was busy with other work for two hours. Nothing was changed. Try again when it is quieter.",
            server.name
        );
        return Ok(Err((Some(job), reason)));
    }
    update!(ServerComposer::query().filter(ServerComposer::id.eq(row.id) & ServerComposer::job_id.eq(job)) {
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
    })
    .await?;
    Ok(Ok(Next::Later))
}

/// The job it had by then, and the reason a person reads.
type Refused = (Option<Uuid>, String);

/// Nothing was changed after an inner error.
async fn send(remote: &dyn Remote, row: &ServerComposer, mut server: Server) -> laravel::Result<Result<Next, Refused>> {
    // By its number: asked for "the one from before" twice, the server would come back to where it was. And only by
    // the number that the person saw, because a build can have changed the versions since.
    let version = row.confirmed("before");
    if version.is_none() && row.changing.as_deref() == Some("before") {
        let reason = "Sokmo does not know any more which version was meant. Nothing was changed. Choose it again.";
        return Ok(Err((None, reason.to_owned())));
    }
    let connection = match remote.connect(&server).await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(server_id = server.id, %error, "could not connect for a change of Composer");
            let reason = format!("Could not connect to {}. Check the server and try again.", server.name);
            return Ok(Err((None, reason)));
        }
    };
    let has = match Box::pin(agent_updates::keep_current_now(&connection, &mut server, BUILD_AGENT)).await {
        Ok(has) => has,
        Err(error) => {
            tracing::warn!(server_id = server.id, %error, "could not check the agent for a change of Composer");
            return Ok(Err((None, server_builds::no_agent_answer(&server))));
        }
    };
    if has.is_none_or(|has| has < BUILD_AGENT) {
        let reason = server_builds::cannot_build(&server, false)
            .unwrap_or_else(|| format!("{} did not say which agent it has. Try again.", server.name));
        return Ok(Err((None, reason)));
    }
    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let Some(job) = claim(row).await? else {
        return Ok(Ok(Next::Ask));
    };
    let request = jobs::set_composer(&job.to_string(), version, row.confirmed("newest"));
    match jobs::start(&connection, &request).await {
        Ok(JobAnswer::Job(_)) => Ok(Ok(Next::Ask)),
        Ok(JobAnswer::Busy { .. }) => wait_again(row, job, &server).await,
        Ok(JobAnswer::Unknown) => Ok(Err((Some(job), format!("{} did not accept the job.", server.name)))),
        // The connection can break after the server took the job. Asking it tells.
        Err(error) => match jobs::build_status(&connection, &job.to_string()).await {
            Ok(JobAnswer::Unknown) if matches!(error.downcast_ref(), Some(JobProblem::SiteBusy)) => {
                wait_again(row, job, &server).await
            }
            Ok(JobAnswer::Unknown) if jobs::said_no(&error) => Ok(Err((Some(job), error.to_string()))),
            // Also when it does not know the job yet: it writes that down only after its preparations.
            Ok(_) => Ok(Ok(Next::Ask)),
            Err(_) => Ok(Ok(Next::Silent)),
        },
    }
}

async fn follow(remote: &dyn Remote, row: &ServerComposer, server: &Server) -> laravel::Result<Next> {
    let Some(job) = row.job_id else {
        return Ok(Next::Over);
    };
    let sent = row.sent_at.unwrap_or(row.updated_at);
    let (_, news) = Box::pin(php_versions::ask_build(remote, server, job, sent, row.silent_since)).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(Next::Ask),
        News::Silent(_) => {
            if row.silent_since.is_none() {
                let now = laravel::now().timestamp();
                update!(this_wish(row).filter(ServerComposer::job_id.eq(job)) { silent_since: Some(now) }).await?;
            }
            return Ok(Next::Silent);
        }
        News::Newer(note) => {
            if row.error.as_ref() != Some(&note) || row.silent_since.is_some() {
                update!(this_wish(row).filter(ServerComposer::job_id.eq(job)) {
                    error: Some(note),
                    silent_since: None::<Timestamp>,
                })
                .await?;
            }
            return Ok(Next::Silent);
        }
        News::NeverStarted(reason) => {
            settle(row, Some(job), Some(reason)).await?;
            return Ok(Next::Over);
        }
        News::Lost => {
            let reason = format!(
                "Sokmo could not reach {} for two hours. The next build says which Composer it has.",
                server.name
            );
            settle(row, Some(job), Some(reason)).await?;
            return Ok(Next::Over);
        }
    };
    let Some(error) = ended(&status) else {
        if row.silent_since.is_some() || row.error.is_some() {
            update!(this_wish(row).filter(ServerComposer::job_id.eq(job)) {
                error: None::<String>,
                silent_since: None::<Timestamp>,
            })
            .await?;
        }
        return Ok(Next::Ask);
    };
    db::transaction(async |_| {
        // A worker that comes late has nothing new to say.
        if !settle(row, Some(job), error).await? {
            return Ok(());
        }
        // Also after a failure: the switch can have happened before it. While the job runs, it says what it is about
        // to do, and a power cut can come before that.
        match &status.composer {
            Some(has) => remember(server.id, has).await,
            None => Ok(()),
        }
    })
    .await?;
    Ok(Next::Over)
}

/// `None` while it goes on, `Some(None)` when it worked.
fn ended(status: &JobStatus) -> Option<Option<String>> {
    match status.state {
        JobState::Running => None,
        JobState::Unknown if status.finished_at.is_none() => None,
        JobState::Succeeded => Some(None),
        JobState::Stopped => Some(Some("It was stopped on the server. Nothing was changed.".to_owned())),
        JobState::Failed | JobState::Unknown => Some(Some(match status.problem {
            Some(problem) => problem.message().to_owned(),
            None => "It failed on the server.".to_owned(),
        })),
    }
}

/// Without a job only a change that still waits can end. Another worker can have sent it meanwhile. Returns whether
/// this ended it.
async fn settle(row: &ServerComposer, job: Option<Uuid>, error: Option<String>) -> laravel::Result<bool> {
    let mine = match job {
        Some(job) => this_wish(row).filter(ServerComposer::job_id.eq(job)),
        None => this_wish(row).filter(ServerComposer::job_id.is_null()),
    };
    let ended = update!(mine {
        changing: None::<String>,
        wanted: None::<String>,
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
        silent_since: None::<Timestamp>,
        error,
    })
    .await?;
    Ok(ended > 0)
}
