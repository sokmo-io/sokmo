use laravel::prelude::*;
use serde::Serialize;

use crate::actions::local_server;
use crate::models::{Server, User, WebServer};
use crate::services::local_server::{LocalServer, State};

#[derive(Serialize)]
pub(super) struct Choice {
    state: State,
    web_server: Option<WebServer>,
    memory_mib: Option<u64>,
    refusal: Option<&'static str>,
}

pub(super) async fn choice(user: &User) -> laravel::Result<Option<Choice>> {
    if !local_server::allowed(user).await? || Server::query().filter(Server::runs_panel.eq(true)).exists().await? {
        return Ok(None);
    }
    let local = laravel::resolve::<LocalServer>().await?;
    let report = local.report().await;
    let known = report.state != State::Unknown;
    Ok(Some(Choice {
        state: report.state,
        web_server: known.then_some(report.web_server),
        memory_mib: known.then_some(report.memory_mib),
        refusal: local_server::first(&local, &report).err(),
    }))
}

pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    let id = Box::pin(local_server::start(&user)).await?;
    Ok(redirect!(super::servers::show, id))
}
