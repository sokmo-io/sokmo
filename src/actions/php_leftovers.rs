//! A PHP version that a server got only for a change that failed. The settings of the site offer to
//! remove it, as long as no site uses it.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::job::{JobAnswer, JobState};
use sokmo_engine::php::PhpVersion;

use super::php_versions::{self, News};
use super::restore_tests;
use crate::models::{ActorType, AuditLog, LineTone, PhpLeftover, PhpLine, Server, Site, SitePhpChange, User};
use crate::services::jobs::{self, Next};
use crate::services::remote::Remote;
use crate::support::writes::{boxed_transaction, won};

const ACTION: &str = "server.php_remove";

/// What the page says about it.
#[derive(Serialize)]
pub struct Leftover {
    state: PhpLeftover,
    /// Why it stays, or why the panel waits.
    error: Option<String>,
}

/// `None` when nothing was left, and while a site uses it.
pub async fn shown(server_id: u64, change: &SitePhpChange) -> laravel::Result<Option<Leftover>> {
    let Some(state) = change.leftover else {
        return Ok(None);
    };
    if PhpLeftover::OPEN.contains(&state) && used(server_id, &change.to_version).await? {
        return Ok(None);
    }
    Ok(Some(Leftover {
        state,
        error: change.removal_error.clone(),
    }))
}

/// Whether a site of the server runs the version or is on its way to it.
async fn used(server_id: u64, version: &str) -> laravel::Result<bool> {
    let server = i64::try_from(server_id)?;
    let (found,): (bool,) = db::query!(
        "SELECT EXISTS (
            SELECT FROM sites WHERE server_id = {server} AND (php_version = {version} OR EXISTS (
                SELECT FROM site_php_changes
                WHERE site_id = sites.id AND to_version = {version} AND state IN ('queued', 'running')
            ))
        )"
    )
    .select_one_as()
    .await?
    .or_abort(500)?;
    Ok(found)
}

/// Whether an earlier try that failed left the version on the server.
pub(super) async fn left(server_id: u64, version: PhpVersion) -> laravel::Result<bool> {
    let server = i64::try_from(server_id)?;
    let version = version.as_str();
    let (found,): (bool,) = db::query!(
        "SELECT EXISTS (
            SELECT FROM site_php_changes JOIN sites ON sites.id = site_id
            WHERE server_id = {server} AND to_version = {version} AND leftover IN ('offered', 'kept')
        )"
    )
    .select_one_as()
    .await?
    .or_abort(500)?;
    Ok(found)
}

/// Queues the removal. The server looks once more whether something uses the version.
pub async fn remove(user: &User, site: &Site) -> laravel::Result<()> {
    let queued = boxed_transaction(async || {
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let site = Site::query()
            .filter(Site::id.eq(site.id) & Site::team_id.eq(server.team_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let latest = SitePhpChange::query()
            .filter(SitePhpChange::site_id.eq(site.id))
            .order_by(SitePhpChange::id.desc())
            .lock_for_update()
            .first()
            .await?;
        // A second press.
        if latest.as_ref().is_some_and(SitePhpChange::removing) {
            return Ok(None);
        }
        let open = |change: &SitePhpChange| change.leftover.is_some_and(|left| PhpLeftover::OPEN.contains(&left));
        let Some(mut change) = latest.filter(open) else {
            invalid!(leftover => "There is no PHP version left to remove.");
        };
        let version = change.to_version.clone();
        if used(server.id, &version).await? {
            invalid!(leftover => format!("A site on {} uses PHP {version} now, so it stays.", server.name));
        }
        if let Some(reason) = php_versions::cannot_remove(&server) {
            invalid!(leftover => reason);
        }
        if let Some(reason) = php_versions::away(&server) {
            invalid!(leftover => reason);
        }
        if let Some(reason) = php_versions::at_work(&server, &site).await? {
            invalid!(leftover => reason);
        }
        if changing_on(server.id).await? {
            invalid!(leftover => format!(
                "Another site on {} is changing its PHP version. Try again when it is done.", server.name
            ));
        }
        let mut log = change.log.0.clone();
        log.push(PhpLine::new(
            LineTone::Step,
            format!("{} asked to remove PHP {version} from {}", user.name, server.name),
        ));
        update!(change {
            leftover: Some(PhpLeftover::Queued),
            removal_job_id: None::<Uuid>,
            removal_sent_at: None::<laravel::time::Timestamp>,
            removal_error: None::<String>,
            output_seen: None::<i32>,
            log: Json(log),
        })
        .await?;
        let meta = json!({ "version": version, "site": site.domain });
        AuditLog::on_server(user, &server, ACTION, "started", Some(meta)).await?;
        Ok(Some(change.id))
    })
    .await?;
    if let Some(id) = queued {
        php_versions::dispatch(id).await;
    }
    Ok(())
}

/// The server runs one job at a time.
pub(super) async fn changing_on(server_id: u64) -> laravel::Result<bool> {
    let server = i64::try_from(server_id)?;
    let (found,): (bool,) = db::query!(
        "SELECT EXISTS (
            SELECT FROM site_php_changes JOIN sites ON sites.id = site_id
            WHERE server_id = {server} AND state IN ('queued', 'running')
        )"
    )
    .select_one_as()
    .await?
    .or_abort(500)?;
    Ok(found)
}

/// Sends the removal to the server, or asks how it is going.
pub(super) async fn advance(remote: &dyn Remote, change: SitePhpChange) -> laravel::Result<Next> {
    let site = Site::query()
        .filter(Site::id.eq(change.site_id))
        .first_or_fail()
        .await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let Some(job) = change.removal_job_id else {
        return match Box::pin(send(remote, &change, &site, &server)).await {
            Ok(next) => Ok(next),
            Err(reason) => over(change.id, Some(reason)).await,
        };
    };
    let sent = change.removal_sent_at.unwrap_or(change.updated_at);
    let silent = php_versions::silent_since(&server, change.removal_error.as_deref(), change.updated_at);
    let (_, news) = Box::pin(php_versions::ask(remote, &server, job, sent, silent)).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(Next::Ask),
        News::NeverStarted(reason) => return over(change.id, Some(reason)).await,
        News::Lost => {
            let reason = format!(
                "Sokmo could not reach {} for two hours, so it does not know whether it is gone.",
                server.name
            );
            return over(change.id, Some(reason)).await;
        }
        News::Silent(note) | News::Newer(note) => {
            if change.removal_error.as_ref() != Some(&note) {
                update!(running(&change) { removal_error: Some(note) }).await?;
            }
            return Ok(Next::Silent);
        }
    };
    let mut log = change.log.0.clone();
    let seen = php_versions::hear(&mut log, &status, php_versions::output_seen(&change));
    if log != change.log.0 || change.removal_error.is_some() {
        update!(running(&change) {
            log: Json(log),
            output_seen: i32::try_from(seen).ok(),
            removal_error: None::<String>,
        })
        .await?;
    }
    let reason = match status.state {
        JobState::Running => return Ok(Next::Ask),
        JobState::Unknown if status.finished_at.is_none() => return Ok(Next::Ask),
        JobState::Succeeded => None,
        JobState::Stopped => Some("It was stopped on the server.".into()),
        JobState::Failed | JobState::Unknown => Some(php_versions::explain(&status)),
    };
    over(change.id, reason).await
}

fn running(change: &SitePhpChange) -> db::Builder<SitePhpChange> {
    SitePhpChange::query()
        .filter(SitePhpChange::id.eq(change.id) & SitePhpChange::leftover.eq(Some(PhpLeftover::Removing)))
}

/// An error is the reason a person reads. Nothing was removed then.
async fn send(remote: &dyn Remote, change: &SitePhpChange, site: &Site, server: &Server) -> Result<Next, String> {
    let id = change.id;
    let unexpected = |error: laravel::Error| {
        tracing::error!(change_id = id, %error, "could not start the removal of a PHP version");
        "The panel could not start the removal. Try again.".to_owned()
    };
    let version: PhpVersion = change
        .to_version
        .parse()
        .map_err(|_| "This Sokmo does not know the PHP version.".to_owned())?;
    let connection = remote.connect(server).await.map_err(|error| {
        tracing::warn!(change_id = id, %error, "could not connect to remove a PHP version");
        format!("Could not connect to {}. Check the server and try again.", server.name)
    })?;
    Box::pin(restore_tests::make_way_for(remote, site)).await;
    // Saved before it is sent, as for a change.
    let job: Uuid = laravel::str::uuid7();
    let waiting = SitePhpChange::query().filter(
        SitePhpChange::id.eq(id)
            & SitePhpChange::leftover.eq(Some(PhpLeftover::Queued))
            & SitePhpChange::removal_job_id.is_null(),
    );
    let saved = update!(waiting {
        leftover: Some(PhpLeftover::Removing),
        removal_job_id: Some(job),
        removal_sent_at: Some(laravel::now().timestamp()),
    })
    .await
    .map_err(unexpected)?;
    if !won(
        saved,
        SitePhpChange::query().filter(SitePhpChange::id.eq(id) & SitePhpChange::removal_job_id.eq(job)),
    )
    .await
    .map_err(unexpected)?
    {
        return Ok(Next::Ask);
    }
    let job = job.to_string();
    match jobs::start(&connection, &jobs::remove_php(&job, version)).await {
        Ok(JobAnswer::Job(_)) => Ok(Next::Ask),
        Ok(JobAnswer::Busy { .. }) => Err(format!(
            "{} is busy with another job. Try again when it is done.",
            server.name
        )),
        Ok(JobAnswer::Unknown) => Err(format!("{} did not accept the job.", server.name)),
        // The connection can break after the server took the job. Following it tells.
        Err(error) => {
            tracing::warn!(change_id = id, %error, "the server did not confirm the removal of a PHP version");
            match jobs::status(&connection, &job).await {
                Ok(JobAnswer::Unknown) if jobs::said_no(&error) => Err(error.to_string()),
                // Also when it does not know the job yet: it writes that down only after its preparations.
                Ok(_) => Ok(Next::Ask),
                Err(_) => Ok(Next::Silent),
            }
        }
    }
}

/// Saves how the removal ended, once.
async fn over(id: u64, reason: Option<String>) -> laravel::Result<Next> {
    db::transaction(async |_| {
        let known = SitePhpChange::find_or_fail(id).await?;
        let site = Site::query().lock_for_update().find_or_fail(known.site_id).await?;
        let mut change = SitePhpChange::query().lock_for_update().find_or_fail(id).await?;
        if !change.removing() {
            return Ok(());
        }
        let server = Server::find_or_fail(site.server_id).await?;
        let version = change.to_version.clone();
        let mut log = change.log.0.clone();
        let mut meta = json!({ "server_id": server.id, "version": version, "site": site.domain });
        let (state, result) = match &reason {
            None => {
                log.push(PhpLine::new(
                    LineTone::Good,
                    format!("PHP {version} is removed from {}", server.name),
                ));
                // Another site's failed try can offer the same version.
                let sites = Site::query()
                    .filter(Site::server_id.eq(server.id))
                    .pluck(Site::id)
                    .await?;
                let others = SitePhpChange::query().filter(
                    SitePhpChange::site_id.is_in(sites)
                        & SitePhpChange::to_version.eq(&version)
                        & SitePhpChange::leftover.is_in(PhpLeftover::OPEN),
                );
                update!(others {
                    leftover: None::<PhpLeftover>
                })
                .await?;
                (PhpLeftover::Removed, "succeeded")
            }
            Some(reason) => {
                log.push(PhpLine::new(LineTone::Bad, reason.as_str()));
                meta["reason"] = reason.as_str().into();
                (PhpLeftover::Kept, "failed")
            }
        };
        update!(change {
            leftover: Some(state),
            removal_error: reason,
            log: Json(log),
        })
        .await?;
        create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: ACTION,
            target: &server.name,
            result,
            meta: Some(meta),
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(Next::Over)
}
