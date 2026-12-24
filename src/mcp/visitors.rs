//! What visitors without a site get, for agents.

use std::collections::HashMap;

use laravel::prelude::*;
use laravel::validation::{InvalidInput, Validate};
use sokmo_mcp::{Caller, PanelError};

use super::{Result, admin_required, find_site, internal, signed};
use crate::actions::server_visitors::{self, Wish};
use crate::models::{Server, ServerPolicy, ServerStatus, User, VisitorAnswer, VisitorChoice, VisitorQuestion};
use crate::services::dns::Resolver;
use crate::services::remote::Remote;

/// The answers of each server that has sites.
pub(super) async fn of(caller: &Caller, servers: &[Server]) -> Result<HashMap<u64, sokmo_mcp::Visitors>> {
    let mut found: HashMap<u64, sokmo_mcp::Visitors> = servers
        .iter()
        .filter(|server| server.role.can_create_site() && server.status == ServerStatus::Ready)
        .map(|server| {
            let nobody_chose = sokmo_mcp::Visitors {
                address: None,
                domain: None,
            };
            (server.id, nobody_chose)
        })
        .collect();
    let answers = VisitorAnswer::query()
        .filter(VisitorAnswer::server_id.is_in(found.keys().copied().collect::<Vec<_>>()))
        .get()
        .await
        .map_err(internal)?;
    for answer in answers {
        let Some(server) = found.get_mut(&answer.server_id) else {
            continue;
        };
        let gone = answer.answer == VisitorChoice::Site && answer.site_id.is_none();
        let site_id = answer.site_id.map(signed).filter(|site| caller.may_reach(*site));
        let view = sokmo_mcp::VisitorAnswer {
            answer: match answer.answer {
                VisitorChoice::Site if !gone => sokmo_mcp::VisitorChoice::Site,
                VisitorChoice::Page | VisitorChoice::Site => sokmo_mcp::VisitorChoice::Page,
                VisitorChoice::Send => sokmo_mcp::VisitorChoice::Send,
                VisitorChoice::Nothing => sokmo_mcp::VisitorChoice::Nothing,
            },
            site_id,
            to: answer.address,
            title: answer.title,
            text: answer.text,
            applied: answer.applied_at.is_some(),
        };
        match answer.question {
            VisitorQuestion::Address => server.address = Some(view),
            VisitorQuestion::Domain => server.domain = Some(view),
        }
    }
    Ok(found)
}

pub(super) async fn set(
    user: &User,
    server: &Server,
    caller: &Caller,
    input: sokmo_mcp::SetVisitors,
) -> Result<sokmo_mcp::Visitors> {
    if !user.can(ServerPolicy::provision, server).await.map_err(internal)? {
        return Err(admin_required());
    }
    let question = match input.question {
        sokmo_mcp::VisitorQuestion::Address => VisitorQuestion::Address,
        sokmo_mcp::VisitorQuestion::Domain => VisitorQuestion::Domain,
    };
    let site = match input.site_id {
        Some(id) => Some(find_site(caller, id).await?.public_id),
        None => None,
    };
    let own = input.title.is_some() || input.text.is_some();
    let logo = if own {
        VisitorAnswer::query()
            .filter(VisitorAnswer::server_id.eq(server.id) & VisitorAnswer::question.eq(question))
            .value(VisitorAnswer::logo_version)
            .await
            .map_err(internal)?
            .flatten()
    } else {
        None
    };
    let wish = Wish {
        answer: match input.answer {
            sokmo_mcp::VisitorChoice::Page => VisitorChoice::Page,
            sokmo_mcp::VisitorChoice::Site => VisitorChoice::Site,
            sokmo_mcp::VisitorChoice::Send => VisitorChoice::Send,
            sokmo_mcp::VisitorChoice::Nothing => VisitorChoice::Nothing,
        },
        site,
        to: input.to,
        title: input.title,
        text: input.text,
        logo,
    };
    wish.validate().await.map_err(|error| refused(error.into()))?;
    let remote = laravel::resolve::<dyn Remote>().await.map_err(internal)?;
    let dns = laravel::resolve::<dyn Resolver>().await.map_err(internal)?;
    Box::pin(server_visitors::change(
        user,
        server,
        vec![(question, wish)],
        &*remote,
        &*dns,
    ))
    .await
    .map_err(refused)?;
    of(caller, std::slice::from_ref(server))
        .await?
        .remove(&server.id)
        .ok_or_else(|| PanelError::NotFound("Server not found in this team.".into()))
}

/// The page shows each reason beside its field. An agent gets them as one text.
fn refused(error: laravel::Error) -> PanelError {
    match error.downcast_ref::<InvalidInput>() {
        Some(errors) => {
            let reasons: Vec<_> = errors.errors().values().flatten().cloned().collect();
            PanelError::InvalidInput(reasons.join(" "))
        }
        None => internal(error),
    }
}
