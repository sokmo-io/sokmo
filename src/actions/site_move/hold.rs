use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use super::{Eligibility, State, load};
use crate::actions::deployments::{self, SiteBusy};
use crate::actions::sites::Turn;
use crate::models::{MoveState, Server, Site, SiteMove, SitePolicy, User};
use crate::support::writes::boxed_transaction;

pub async fn reason(site: &Site) -> laravel::Result<Option<String>> {
    matching(SiteMove::site_id.eq(site.id)).await
}

pub(crate) async fn server_reason(server_id: u64) -> laravel::Result<Option<String>> {
    matching(SiteMove::involving(&[server_id])).await
}

async fn matching(condition: laravel::db::Condition) -> laravel::Result<Option<String>> {
    let row = SiteMove::open()
        .filter(condition)
        .order_by(SiteMove::id)
        .first()
        .await?;
    let Some(row) = row else { return Ok(None) };
    let site = Site::query()
        .filter(Site::id.eq(row.site_id))
        .value(Site::name)
        .await?
        .or_abort(409)?;
    let server = match row.to_server_id {
        Some(id) => Server::query().filter(Server::id.eq(id)).value(Server::name).await?,
        None => None,
    }
    .unwrap_or_else(|| "another server".to_owned());
    Ok(Some(format!(
        "{site} is moving to {server}. Try again when it is done."
    )))
}

pub(crate) async fn check(site: &Site, field: &str) -> laravel::Result<()> {
    if let Some(reason) = reason(site).await? {
        invalid!(field.to_owned() => reason);
    }
    Ok(())
}

pub(crate) async fn check_sites(ids: &[u64], field: &str) -> laravel::Result<()> {
    if let Some(reason) = matching(SiteMove::site_id.is_in(ids)).await? {
        invalid!(field.to_owned() => reason);
    }
    Ok(())
}

pub(crate) async fn check_server(server_id: u64, field: &str) -> laravel::Result<()> {
    if let Some(reason) = server_reason(server_id).await? {
        invalid!(field.to_owned() => reason);
    }
    Ok(())
}

pub(crate) async fn ensure_idle(site: &Site) -> laravel::Result<()> {
    if let Some(reason) = reason(site).await? {
        return Err(SiteBusy::Moving(reason).into());
    }
    Ok(())
}

/// The caller must first confirm that no uploaded files need to move.
pub async fn begin(site: &Site, destination: &Server, user: &User) -> laravel::Result<SiteMove> {
    user.authorize(SitePolicy::update, site).await?;
    let lock = deployments::release_lock(site)?;
    Box::pin(lock.get(async || {
        let turn = Turn::take(site).await?;
        let result = Box::pin(boxed_transaction(async || {
            let servers = Server::query()
                .filter(Server::team_id.eq(site.team_id) & Server::id.is_in([site.server_id, destination.id]))
                .order_by(Server::id)
                .lock_for_update()
                .get()
                .await?;
            let target = servers
                .iter()
                .find(|s| s.id == destination.id && s.public_id == destination.public_id)
                .or_abort(404)?;
            let locked = site.lock_for_work(site.team_id).await?;
            if locked.server_id != site.server_id || locked.public_id != site.public_id {
                return Err(laravel::abort(409));
            }
            if let Some(reason) = matching(SiteMove::involving(&[locked.server_id, target.id])).await? {
                return Err(laravel::Error::msg(reason));
            }
            Box::pin(fits(&locked, target)).await?;
            create!(SiteMove {
                site_id: locked.id,
                team_id: locked.team_id,
                from_server_id: locked.server_id,
                to_server_id: target.id,
                user_id: user.id,
                state: MoveState::Open,
                started_at: laravel::now(),
            })
            .await
        }))
        .await;
        turn.give_back().await;
        result
    }))
    .await?
    .ok_or_else(|| SiteBusy::Work.into())
}

async fn fits(site: &Site, destination: &Server) -> laravel::Result<()> {
    let answer = Box::pin(load(site)).await?;
    if let Eligibility::Refused { reason } = answer.site {
        return Err(laravel::Error::msg(reason));
    }
    let target = answer
        .servers
        .into_iter()
        .find(|s| s.id == destination.public_id)
        .or_abort(404)?;
    match target.state {
        State::Fits | State::FitsAfterInstall => Ok(()),
        State::DoesNotFit | State::Unknown => Err(laravel::Error::msg(target.reason.or_abort(409)?)),
    }
}

pub async fn finish(row: &SiteMove) -> laravel::Result<()> {
    end(row, MoveState::Done, None).await
}

pub async fn call_off(row: &SiteMove, reason: &str) -> laravel::Result<()> {
    end(row, MoveState::CalledOff, Some(reason.to_owned())).await
}

async fn end(row: &SiteMove, state: MoveState, reason: Option<String>) -> laravel::Result<()> {
    let open = SiteMove::query().filter(SiteMove::id.eq(row.id) & SiteMove::state.eq(MoveState::Open));
    boxed_transaction(async || {
        // Pushes can arrive during the move. Reset only deadlines that were already running.
        let Some(mut site) = Site::query()
            .filter(Site::id.is_in(open.clone().select_column(SiteMove::site_id)))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(());
        };
        let now = laravel::now().timestamp();
        if site.setup_waiting_at.is_some() {
            update!(site { setup_waiting_at: now }).await?;
        }
        if let Some(mut push) = site.next_push.clone().filter(|push| push.unsure_since.is_some()) {
            push.0.unsure_since = Some(now);
            update!(site { next_push: Some(push) }).await?;
        }
        update!(open {
            state,
            reason,
            finished_at: now,
        })
        .await?;
        Ok(())
    })
    .await
}
