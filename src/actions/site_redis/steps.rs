//! The work of a change, step by step. Each step is saved before it begins, and each can be done twice: the same job
//! again changes nothing on the server, and the same settings again are the same settings.
//!
//! Adding: the server, then the settings. Removing: the settings, then the server, so the app never looks for a Redis
//! that is gone.

use laravel::db;
use laravel::model::{create, update};
use serde_json::json;
use sokmo_engine::DeployOptions;
use sokmo_engine::redis::RedisReady;

use super::super::environments;
use super::environment::{self, Write};
use super::live::Live;
use super::new_site::{self, Turn};
use super::on_server::{follow, send};
use super::waiting::count;
use super::{App, AppNeeds, Waiting, doubt, places, waiting};
use crate::models::{
    ActorType, AuditLog, RedisChangeKind, RedisChangeState, RedisNote, RedisStep, Server, Site, SiteRedis,
    SiteRedisChange,
};
use crate::services::jobs::Next;
use crate::services::remote::Remote;
use crate::support::counted;
use crate::support::writes::boxed_transaction;

pub(super) const TRY_AGAIN: &str = "Try again.";

/// Does the next part of a change, or asks how it is going. Only one worker may be here for a change.
pub async fn advance(remote: &dyn Remote, options: &DeployOptions, id: u64) -> laravel::Result<Next> {
    let Some(change) = SiteRedisChange::known_open()
        .filter(SiteRedisChange::id.eq(id))
        .first()
        .await?
    else {
        return Ok(Next::Over);
    };
    let Some(site) = Site::for_job(change.site_id).await? else {
        return Ok(Next::Over);
    };
    let server = Server::find_or_fail(site.server_id).await?;
    if !server.known() {
        return Ok(Next::Later);
    }
    match change.step {
        RedisStep::Setup => match Box::pin(new_site::begin(remote, &change)).await? {
            Turn::Go => Ok(Next::Ask),
            Turn::Wait(note) => {
                wait(&change, note.as_deref()).await?;
                Ok(Next::Later)
            }
            Turn::No(reason) => fail(&change, reason).await,
        },
        RedisStep::Server => {
            let next = if change.job_id.is_some() {
                Box::pin(follow(remote, change, &server)).await?
            } else {
                Box::pin(send(remote, change, &site, server.clone())).await?
            };
            if matches!(next, Next::Over) {
                doubt::settle(remote, &site, &server).await?;
            }
            Ok(next)
        }
        RedisStep::Environment => Box::pin(change_settings(remote, options, change, &site, &server)).await,
        RedisStep::Undo => Box::pin(undo(remote, options, change, &site, &server)).await,
        RedisStep::Unknown => Ok(Next::Over),
    }
}

/// Ends a change that did not work. For a removal the site has left Redis by then.
pub(super) async fn fail(change: &SiteRedisChange, reason: String) -> laravel::Result<Next> {
    let reason = match (change.kind, change.step) {
        (RedisChangeKind::Remove, RedisStep::Server) => {
            format!("The settings of the site do not lead to Redis any more. {reason}")
        }
        _ => reason,
    };
    Box::pin(end(change, Err(reason))).await?;
    Ok(Next::Over)
}

/// What a person has to know although it worked.
type Note = Option<(RedisNote, String)>;

/// A note from the beginning of a change still holds at its end. Jobs that were left behind come first.
fn with_the_first(note: Note, change: &SiteRedisChange) -> Note {
    let first = change.note_about.zip(change.note.clone());
    match (note, first) {
        (Some((about, text)), Some((_, first))) => Some((about, format!("{text} {first}"))),
        (note, first) => note.or(first),
    }
}

/// The end of a change, once.
async fn end(change: &SiteRedisChange, result: Result<Note, String>) -> laravel::Result<()> {
    boxed_transaction(async || {
        let Some(site) = Site::query().lock_for_update().find(change.site_id).await? else {
            return Ok(());
        };
        let open = SiteRedisChange::known_open()
            .filter(SiteRedisChange::id.eq(change.id))
            .lock_for_update()
            .first()
            .await?;
        let Some(mut change) = open else {
            return Ok(());
        };
        if result.is_ok() && change.kind == RedisChangeKind::Remove {
            SiteRedis::query()
                .filter(SiteRedis::site_id.eq(site.id))
                .delete()
                .await?;
        }
        let (state, note, error) = match &result {
            Ok(note) => (RedisChangeState::Done, with_the_first(note.clone(), &change), None),
            Err(reason) => (RedisChangeState::Failed, None, Some(reason.clone())),
        };
        if error.is_some() {
            doubt::note(&change).await?;
        }
        let (note_about, note) = note.unzip();
        let action = change.kind.action()?;
        update!(change {
            state,
            note,
            note_about,
            error: error.clone(),
            before: None::<laravel::crypt::Encrypted<String>>,
            finished_at: laravel::now(),
        })
        .await?;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action,
            target: &site.domain,
            result: if error.is_some() { "failed" } else { "succeeded" },
            meta: error.map(|reason| json!({ "reason": reason })),
        })
        .await?;
        Ok(())
    })
    .await
}

/// Says why the panel waits, once.
pub(super) async fn wait(change: &SiteRedisChange, note: Option<&str>) -> laravel::Result<()> {
    if change.error.as_deref() != note {
        let open = SiteRedisChange::known_open().filter(SiteRedisChange::id.eq(change.id));
        update!(open { error: note }).await?;
    }
    Ok(())
}

/// The server did its part. That is saved before anything else begins.
pub(super) async fn done(change: &SiteRedisChange, ready: Option<RedisReady>) -> laravel::Result<Next> {
    if change.kind == RedisChangeKind::Remove {
        Box::pin(end(change, Ok(None))).await?;
        return Ok(Next::Over);
    }
    let Some(ready) = ready else {
        let reason = format!("The server did not say which Redis it has now. {TRY_AGAIN}");
        return fail(change, reason).await;
    };
    let (site, limit) = (i64::try_from(change.site_id)?, i32::try_from(ready.limit_mb)?);
    let version = ready.version.as_str();
    boxed_transaction(async || {
        if Site::query().lock_for_update().find(change.site_id).await?.is_none() {
            return Ok(());
        }
        db::query!(
            "INSERT INTO site_redis (site_id, limit_mb, version, created_at, updated_at)
             VALUES ({site}, {limit}, {version}, now(), now())
             ON CONFLICT (site_id) DO UPDATE SET limit_mb = excluded.limit_mb, unsure = false,
                version = excluded.version, updated_at = now()"
        )
        .insert()
        .await?;
        if change.kind == RedisChangeKind::Add {
            let mine = SiteRedisChange::known_open().filter(SiteRedisChange::id.eq(change.id));
            update!(mine {
                step: RedisStep::Environment,
                error: None::<String>,
            })
            .await?;
        }
        Ok(())
    })
    .await?;
    if change.kind == RedisChangeKind::Add {
        return Ok(Next::Ask);
    }
    Box::pin(end(change, Ok(None))).await?;
    Ok(Next::Over)
}

/// Writes the settings, and starts the site with them.
async fn change_settings(
    remote: &dyn Remote,
    options: &DeployOptions,
    change: SiteRedisChange,
    site: &Site,
    server: &Server,
) -> laravel::Result<Next> {
    let write = Write::New(Box::pin(environment::wanted(site, environments::contents(site), &change)).await?);
    let mut was_up = change.was_up;
    if change.environment_id.is_none() {
        if change.kind == RedisChangeKind::Remove
            && let Some(reason) = super::removal_refusal(site)
        {
            return fail(&change, reason).await;
        }
        if let Write::New(lines) = &write
            && lines.is_empty()
        {
            return after_settings(remote, &change, site, server).await;
        }
        if let Some(reason) = Live::of(site).refusal() {
            return fail(&change, reason).await;
        }
        // The change can be from before an update of the panel, which knows more now.
        if change.kind != RedisChangeKind::Remove
            && let Some(reason) = App::of(site, AppNeeds::of(site).await?).cannot_have(*change.places)
        {
            return fail(&change, reason.into()).await;
        }
        // Somebody can have added a job since the question before the change.
        if super::queue_moves(site, change.kind, *change.places)
            && let Some(reason) = Box::pin(waiting(remote, site, server)).await.keeps()
        {
            return fail(&change, reason).await;
        }
        was_up = Live::of(site) == Live::Nothing || is_up(remote, site).await;
        // Afterwards nobody could tell whether the new settings are the reason. Whoever wants to leave Redis may do it
        // all the same, because Redis itself can be the reason.
        if !was_up && change.kind != RedisChangeKind::Remove {
            let reason = format!(
                "{} does not answer with 200 now, so Sokmo could not tell whether it works with Redis. Repair the site \
                 first. Nothing was changed for it.",
                site.health_path
            );
            return fail(&change, reason).await;
        }
    }
    let Some(applied) = Box::pin(environment::apply(remote, options, &change, &write, was_up)).await? else {
        return Ok(Next::Later);
    };
    let leaves_a_broken_site = change.kind == RedisChangeKind::Remove && !was_up && applied.restarted;
    match applied.error {
        Some(reason) if !leaves_a_broken_site => {
            environment::turn_back(&change, &reason).await?;
            Ok(Next::Ask)
        }
        _ => {
            let (Some(site), Some(change)) = (
                Site::find(site.id).await?,
                SiteRedisChange::known_open().find(change.id).await?,
            ) else {
                return Ok(Next::Over);
            };
            after_settings(remote, &change, &site, server).await
        }
    }
}

async fn is_up(remote: &dyn Remote, site: &Site) -> bool {
    let Ok(target) = site.target() else { return false };
    remote
        .health()
        .check(&target.health_url())
        .await
        .is_ok_and(|answer| answer.is_up())
}

async fn after_settings(
    remote: &dyn Remote,
    change: &SiteRedisChange,
    site: &Site,
    server: &Server,
) -> laravel::Result<Next> {
    if change.kind == RedisChangeKind::Remove {
        environment::go_to_server(change).await?;
        return Ok(Next::Ask);
    }
    let old = environment::before(site, change)?;
    let note = Box::pin(left_behind(remote, site, server, &old)).await;
    Box::pin(end(change, Ok(note))).await?;
    Ok(Next::Over)
}

/// The app can dispatch a job between the last count and its restart. That job stays in the old place, where nobody
/// looks for it, so a person has to know.
async fn left_behind(remote: &dyn Remote, site: &Site, server: &Server, before: &str) -> Note {
    let in_redis = places(site).queue;
    if App::with(site, before, AppNeeds::default()).places().queue == in_redis {
        return None;
    }
    let place = if in_redis { "in the old queue" } else { "in Redis" };
    let jobs = match Box::pin(count(remote, site, server, before)).await {
        Waiting::None => return None,
        Waiting::Some { jobs } => jobs,
        Waiting::Unknown { .. } => {
            let words = format!(
                "The queue moved, but Sokmo could not count once more whether a job came in at the last moment. Such a \
                 job would still wait {place}. If one is missing, move the queue back, and the workers finish it."
            );
            return Some((RedisNote::NotCounted, words));
        }
    };
    let words = format!(
        "{} came in while the queue moved, and still {} {place}. Move the queue back, and the workers finish {}.",
        counted(jobs, "job"),
        if jobs == 1 { "waits" } else { "wait" },
        if jobs == 1 { "it" } else { "them" },
    );
    Some((RedisNote::JobsLeft, words))
}

/// Puts the old settings back. The reason why is in the change already.
async fn undo(
    remote: &dyn Remote,
    options: &DeployOptions,
    change: SiteRedisChange,
    site: &Site,
    server: &Server,
) -> laravel::Result<Next> {
    let why = change.error.clone().unwrap_or_default();
    let tried = Box::pin(environment::tried(site, &change)).await?;
    let Some(applied) = Box::pin(environment::apply(remote, options, &change, &Write::Back, false)).await? else {
        return Ok(Next::Later);
    };
    let reason = match applied.error {
        None => format!("{why} The old settings are back, and the site works with them."),
        // The site keeps this error, so its page Environment has the button that tries again.
        Some(error) => format!(
            "{why} Sokmo then put the old settings back, but that did not work either: {error} The page Environment has \
             a button to try again."
        ),
    };
    let left = match Site::find(site.id).await? {
        Some(back) => Box::pin(left_behind(remote, &back, server, &tried)).await,
        None => None,
    };
    let left = left.map(|(_, words)| words);
    fail(
        &change,
        [Some(reason), left].into_iter().flatten().collect::<Vec<_>>().join(" "),
    )
    .await
}
