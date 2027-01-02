//! A PHP version that a server got only for a change that failed. The settings of the site offer to
//! remove it, as long as no site uses it.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::job::JobState;
use sokmo_engine::php::PhpVersion;

use super::php_versions::{self, News};
use super::restore_tests;
use crate::models::{
    ActorType, AuditLog, LineTone, PhpLeftover, PhpLine, Server, Site, SiteMove, SiteMoveLeft, SitePhpChange, User,
};
use crate::services::jobs::{self, Next, Start};
use crate::services::remote::Remote;
use crate::support::writes::{boxed_transaction, won};

const ACTION: &str = "server.php_remove";

/// What the page says about it.
#[derive(Serialize)]
pub struct Leftover {
    state: PhpLeftover,
    /// Why it stays, or why the panel waits.
    error: Option<String>,
    /// Where the version is, when the site is on another server now.
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<String>,
}

/// `None` when nothing was left, and while a site uses it.
pub async fn shown(current: u64, change: &SitePhpChange) -> laravel::Result<Option<Leftover>> {
    let Some(state) = change.leftover.filter(|_| change.readable()) else {
        return Ok(None);
    };
    let server_id = change.changed_on(current);
    let mut server = None;
    if server_id != current {
        server = Server::query()
            .filter(Server::id.eq(server_id))
            .value(Server::name)
            .await?;
        if server.is_none() {
            return Ok(None);
        }
    }
    if PhpLeftover::OPEN.contains(&state)
        && (used(server_id, &change.to_version).await? || protected(server_id, &change.to_version).await?)
    {
        return Ok(None);
    }
    Ok(Some(Leftover {
        state,
        error: change.removal_error.clone(),
        server,
    }))
}

const PROTECTED: &str = "A PHP change may need this version. Update Sokmo and try again.";

async fn protected(server_id: u64, version: &str) -> laravel::Result<bool> {
    SitePhpChange::on_server(server_id)
        .filter(SitePhpChange::to_version.eq(version) & SitePhpChange::protects_version())
        .exists()
        .await
}

/// PHP versions in use, including installations left after a move. Both in one question, because pages of a
/// site ask it.
pub async fn installed(server_id: u64) -> laravel::Result<Vec<String>> {
    #[derive(db::FromRow)]
    struct Found {
        php_version: Option<String>,
        left: Option<SiteMoveLeft>,
    }
    let server = i64::try_from(server_id)?;
    let found = db::query!(
        "SELECT php_version, NULL::jsonb AS left FROM sites
         WHERE server_id = {server} AND php_version IS NOT NULL AND setup_status = 'ok'
         UNION ALL
         SELECT NULL, jsonb_build_object('state', state, 'from', from_server_id, 'to', to_server_id,
            'installation', installation) FROM site_moves
         WHERE (from_server_id = {server} OR to_server_id = {server}) AND installation IS NOT NULL AND removed_at IS NULL"
    )
    .select_as::<Found>()
    .await?;
    Ok(found
        .into_iter()
        .filter_map(|row| row.php_version.or_else(|| row.left?.installed_php(server_id)))
        .collect())
}

/// Whether a site of the server runs the version or is on its way to it.
async fn used(server_id: u64, version: &str) -> laravel::Result<bool> {
    if used_by_copy(server_id, version).await? {
        return Ok(true);
    }
    // In one question: a change that ends in between is either still under way or the site has the version.
    let changes =
        SitePhpChange::on_server(server_id).filter(SitePhpChange::to_version.eq(version) & SitePhpChange::busy());
    Site::query()
        .filter((Site::server_id.eq(server_id) & Site::php_version.eq(version)) | db::exists(changes))
        .exists()
        .await
}

async fn used_by_copy(server_id: u64, version: &str) -> laravel::Result<bool> {
    Ok(SiteMove::left_on(server_id)
        .await?
        .iter()
        .any(|copy| copy.php.as_deref() == Some(version)))
}

/// Whether an earlier try that failed left the version on the server.
pub(super) async fn left(server_id: u64, version: PhpVersion) -> laravel::Result<bool> {
    SitePhpChange::on_server(server_id)
        .filter(SitePhpChange::known_names() & SitePhpChange::to_version.eq(version.as_str()))
        .filter(SitePhpChange::leftover.is_in(PhpLeftover::OPEN))
        .exists()
        .await
}

/// Queues the removal. The server looks once more whether something uses the version.
pub async fn remove(user: &User, site: &Site) -> laravel::Result<()> {
    let queued = boxed_transaction(async || {
        // Lock the server before the site, then check the target again under both locks.
        let target = SitePhpChange::latest(site.id)
            .await?
            .map_or(site.server_id, |change| change.changed_on(site.server_id));
        let Some(server) = Server::query()
            .filter(Server::team_id.eq(site.team_id))
            .lock_for_update()
            .find(target)
            .await?
        else {
            invalid!(leftover => "The server that had this version is gone. Reload the site.");
        };
        super::site_move::check_server(server.id, "leftover").await?;
        let site = site.lock_for_work(server.team_id).await?;
        let latest = SitePhpChange::query()
            .filter(SitePhpChange::site_id.eq(site.id))
            .order_by(SitePhpChange::id.desc())
            .lock_for_update()
            .first()
            .await?;
        let latest = latest.filter(SitePhpChange::readable);
        // A second press.
        if latest.as_ref().is_some_and(SitePhpChange::removing) {
            return Ok(None);
        }
        let open = |change: &SitePhpChange| change.leftover.is_some_and(|left| PhpLeftover::OPEN.contains(&left));
        let Some(mut change) = latest.filter(open) else {
            invalid!(leftover => "There is no PHP version left to remove.");
        };
        if change.changed_on(site.server_id) != server.id {
            invalid!(leftover => "The server for this change is different now. Reload the site and try again.");
        }
        let version = change.to_version.clone();
        if protected(server.id, &version).await? {
            invalid!(leftover => PROTECTED);
        }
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
            server_id: server.id,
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
    SitePhpChange::on_server(server_id)
        .filter(SitePhpChange::holding_server())
        .exists()
        .await
}

/// Sends the removal to the server, or asks how it is going.
pub(super) async fn advance(remote: &dyn Remote, change: SitePhpChange) -> laravel::Result<Next> {
    let Some(site) = Site::for_job(change.site_id).await? else {
        return Ok(Next::Over);
    };
    let Some(server) = Server::query()
        .filter(Server::team_id.eq(site.team_id))
        .find(change.changed_on(site.server_id))
        .await?
    else {
        return over(change.id, None).await;
    };
    if !server.known() {
        return Ok(Next::Over);
    }
    let Some(job) = change.removal_job_id else {
        if protected(server.id, &change.to_version).await? {
            return over(change.id, Some(PROTECTED.into())).await;
        }
        if SitePhpChange::waiting_on(server.id).await? || super::site_move::server_reason(server.id).await?.is_some() {
            return Ok(Next::Later);
        }
        if used_by_copy(server.id, &change.to_version).await? {
            let reason = "A site installation still uses this version. Keep it on the server.";
            return over(change.id, Some(reason.into())).await;
        }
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
    SitePhpChange::known()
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
    // Saved before it is sent, as for a change.
    let job: Uuid = laravel::str::uuid7();
    let waiting = SitePhpChange::known().filter(
        SitePhpChange::id.eq(id)
            & SitePhpChange::leftover.eq(Some(PhpLeftover::Queued))
            & SitePhpChange::removal_job_id.is_null(),
    );
    let saved = db::transaction(async |_| {
        Server::query().lock_for_update().find_or_fail(server.id).await?;
        if super::site_move::server_reason(server.id).await?.is_some()
            || used_by_copy(server.id, &change.to_version).await?
        {
            return Ok(0);
        }
        update!(waiting {
            server_id: server.id,
            leftover: Some(PhpLeftover::Removing),
            removal_job_id: Some(job),
            removal_sent_at: Some(laravel::now().timestamp()),
        })
        .await
    })
    .await
    .unwrap_or_else(|error| {
        // Nothing was sent, so it stays in the queue unless the row says that it was saved.
        tracing::warn!(change_id = id, %error, "could not save the removal of a PHP version");
        0
    });
    if !won(
        saved,
        SitePhpChange::known().filter(SitePhpChange::id.eq(id) & SitePhpChange::removal_job_id.eq(job)),
    )
    .await
    .map_err(unexpected)?
    {
        return Ok(Next::Later);
    }
    if server.id == site.server_id {
        Box::pin(restore_tests::make_way_for(remote, site)).await;
    } else if let Err(error) = Box::pin(restore_tests::make_way(remote, &[server.id])).await {
        tracing::warn!(server_id = server.id, %error, "could not stop a restore test for a PHP removal");
    }
    let job = job.to_string();
    match jobs::start_and_check(&connection, &jobs::remove_php(&job, version)).await {
        Start::Known | Start::Arriving => Ok(Next::Ask),
        Start::Busy => Err(format!(
            "{} is busy with another job. Try again when it is done.",
            server.name
        )),
        Start::Unknown => Err(format!("{} did not accept the job.", server.name)),
        Start::Silent => Ok(Next::Silent),
        Start::Refused(error) => Err(error.to_string()),
    }
}

/// Saves how the removal ended, once.
async fn over(id: u64, reason: Option<String>) -> laravel::Result<Next> {
    db::transaction(async |_| {
        let known = SitePhpChange::find_or_fail(id).await?;
        let site = Site::query().lock_for_update().find_or_fail(known.site_id).await?;
        let mut change = SitePhpChange::query().lock_for_update().find_or_fail(id).await?;
        if !change.readable() || !change.removing() {
            return Ok(());
        }
        let Some(server) = Server::query()
            .filter(Server::team_id.eq(site.team_id))
            .find(change.changed_on(site.server_id))
            .await?
        else {
            update!(change {
                leftover: None::<PhpLeftover>
            })
            .await?;
            return Ok(());
        };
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
                let others = SitePhpChange::on_server(server.id)
                    .filter(SitePhpChange::known_names() & SitePhpChange::to_version.eq(&version))
                    .filter(SitePhpChange::leftover.is_in(PhpLeftover::OPEN));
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
