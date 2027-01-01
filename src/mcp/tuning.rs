//! How the sites of a server reach their own PostgreSQL, for agents.

use laravel::prelude::*;
use sokmo_mcp::{Caller, TunedSite, TuningChoice, TuningRun};

use super::{Result, admin_required, internal, refused, signed};
use crate::actions::tuning::{self, Plan};
use crate::models::{
    Server, ServerPolicy, ServerTuning, ServerTuningSite, Site, TunedState, TuningDirection, TuningState, User,
};

/// A token for some sites reads only about those.
pub(super) async fn of(caller: &Caller, server: &Server) -> Result<sokmo_mcp::ServerTuning> {
    let plan = Box::pin(Plan::of(server)).await.map_err(internal)?;
    let reached = |site: &&Site| caller.may_reach(signed(site.id));
    let names = |sites: &[Site]| {
        sites
            .iter()
            .filter(reached)
            .map(|site| site.name.clone())
            .collect::<Vec<_>>()
    };
    Ok(sokmo_mcp::ServerTuning {
        server_id: signed(server.id),
        can_change: names(&plan.certain),
        direct: names(&plan.direct),
        can_go_back: names(&plan.back),
        stay: plan
            .stay
            .iter()
            .filter(|(site, _)| reached(&site))
            .map(|(site, why)| TunedSite {
                site: site.name.clone(),
                state: "stays".into(),
                reason: Some(why.words().into()),
            })
            .collect(),
        refused: tuning::refusal_now(server).await.map_err(internal)?,
        last_run: last_run(caller, server).await?,
    })
}

async fn last_run(caller: &Caller, server: &Server) -> Result<Option<TuningRun>> {
    let Some(run) = ServerTuning::latest(server.id).await.map_err(internal)? else {
        return Ok(None);
    };
    let mut sites = ServerTuningSite::query()
        .filter(ServerTuningSite::tuning_id.eq(run.id))
        .order_by(ServerTuningSite::id)
        .get()
        .await
        .map_err(internal)?;
    // Also by a site that this caller may not see.
    let known = ServerTuning::known().filter(ServerTuning::id.eq(run.id));
    let known = known.exists().await.map_err(internal)?;
    let all = caller.sites.is_none();
    sites.retain(|site| all || site.site_id.is_some_and(|id| caller.may_reach(signed(id))));
    Ok(Some(TuningRun {
        direction: match run.direction {
            TuningDirection::Use => "use",
            TuningDirection::Back => "back",
            TuningDirection::Unknown => "unknown",
        }
        .into(),
        state: match run.state {
            _ if !known => "unknown",
            TuningState::Running => "running",
            TuningState::Done => "done",
            TuningState::Stopped => "stopped",
            TuningState::Unknown => "unknown",
        }
        .into(),
        // It can name another site.
        error: run.error.filter(|_| all),
        sites: sites
            .into_iter()
            .map(|site| TunedSite {
                site: site.name,
                state: match site.state {
                    TunedState::Waiting => "waiting",
                    TunedState::Checking => "checking",
                    TunedState::Undoing => "going_back",
                    TunedState::Done => "done",
                    TunedState::Kept => "kept",
                    TunedState::Left => "left_out",
                    TunedState::Untouched => "untouched",
                    TunedState::Unknown => "unknown",
                }
                .into(),
                reason: site.reason,
            })
            .collect(),
    }))
}

pub(super) async fn apply(
    user: &User,
    server: &Server,
    caller: &Caller,
    choice: TuningChoice,
) -> Result<sokmo_mcp::ServerTuning> {
    if !user.can(ServerPolicy::provision, server).await.map_err(internal)? {
        return Err(admin_required());
    }
    let direction = match choice {
        TuningChoice::Use => TuningDirection::Use,
        TuningChoice::Back => TuningDirection::Back,
    };
    // The answer names the sites of the run.
    Box::pin(tuning::start(user, server, direction, None))
        .await
        .map_err(refused)?;
    Box::pin(of(caller, server)).await
}
