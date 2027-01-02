//! Adding the machine that runs this panel.

use std::net::IpAddr;

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::validation::invalid;

use super::{connect, panel_updates, server_names};
use crate::config::sokmo::Sokmo;
use crate::models::{AgentPhase, AuditLog, Provider, Server, ServerRole, Team, User, WebServer};
use crate::services::local_server::{LocalServer, Report, State};
use crate::services::ssh_keys;

pub(crate) const STEPS: [(&str, &str); 3] = [
    ("check", "Check this server"),
    ("install", "Install the agent"),
    ("sign_in", "Sign in"),
];

pub async fn allowed(user: &User) -> laravel::Result<bool> {
    Ok(panel_updates::is_panel_owner(user).await?
        && user.current_team_id == super::panel_copies::first_team().await?.id)
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct Choice {
    state: State,
    web_server: Option<WebServer>,
    memory_mib: Option<u64>,
    pub(crate) refusal: Option<&'static str>,
}

pub(crate) async fn choice(user: &User) -> laravel::Result<Option<Choice>> {
    if !allowed(user).await? {
        return Ok(None);
    }
    unclaimed().await
}

#[laravel::once]
async fn unclaimed() -> laravel::Result<Option<Choice>> {
    let config = laravel::config();
    let installation = config.section::<Sokmo>();
    // Sites never run inside the image, and the demo has only examples.
    if installation.docker || installation.demo {
        return Ok(None);
    }
    if Server::query().filter(Server::runs_panel.eq(true)).exists().await? {
        return Ok(None);
    }
    let local = laravel::resolve::<LocalServer>().await?;
    let report = local.report().await;
    let known = report.state != State::Unknown;
    Ok(Some(Choice {
        state: report.state,
        web_server: known.then_some(report.web_server),
        memory_mib: known.then_some(report.memory_mib),
        refusal: first(&local, &report).err(),
    }))
}

/// Whether the setup can begin here. A server that has the key of an agent would refuse the new one.
pub fn first(local: &LocalServer, report: &Report) -> Result<IpAddr, &'static str> {
    check(local, report)?;
    if local.has_agent_key() {
        return Err("This server already has a Sokmo agent with another key. \
            Use it from your list of servers, or restore the panel copy that has its key.");
    }
    report
        .public_address()
        .ok_or("Sokmo could not find this server’s address, so check its network settings and try again.")
}

pub fn check(local: &LocalServer, report: &Report) -> Result<(), &'static str> {
    if !local.is_installed() || report.state == State::Unknown {
        return Err("The local setup service is unavailable, so check the panel installation and try again.");
    }
    // As the installer asks. A React app was built beside the panel on a server that is sold with 1 GB (#493).
    if report.memory_mib < 900 {
        return Err("This server has less than 1 GB of memory, so choose a larger one.");
    }
    Ok(())
}

pub async fn start(user: &User) -> laravel::Result<Uuid> {
    db::transaction(async |_| {
        // There is no server row to lock on the first press.
        let team = Team::query()
            .lock_for_update()
            .find_or_fail(user.current_team_id)
            .await?;
        if !allowed(user).await? {
            return Err(laravel::abort(403));
        }
        if let Some(server) = Server::first_where(Server::runs_panel.eq(true)).await? {
            return Ok(server.public_id);
        }
        let local = laravel::resolve::<LocalServer>().await?;
        let report = local.report().await;
        let address = match first(&local, &report) {
            Ok(address) => address,
            Err(reason) => invalid!(server => reason),
        };
        let name = server_names::from_host(&local.hostname().await.unwrap_or_default());
        if name.is_empty() {
            invalid!(server => "Sokmo could not read this server’s name, so check its host name and try again.");
        }
        let host_key = local.host_key().await;
        let public_id = laravel::str::uuid();
        let keys = ssh_keys::generate(&format!("sokmo@{public_id}"))?;
        let server = create!(Server {
            public_id,
            team_id: team.id,
            name,
            provider: Provider::Custom,
            role: ServerRole::AppDatabase,
            runs_panel: true,
            ip_address: address,
            web_server: report.web_server,
            postgres_version: crate::services::panel_dump::postgres_version().await?,
            ssh_user: sokmo_engine::agent::USER,
            agent_private_key: keys.private_key,
            agent_phase: Some(AgentPhase::KeyStored),
            // A copy of the panel that is restored here meets its own server by this key.
            host_key_fingerprint: host_key.as_deref().and_then(ssh_keys::fingerprint),
            host_key,
        })
        .await?;
        AuditLog::on_server(user, &server, "server.create", "succeeded", None).await?;
        connect::start(server, false).await?;
        Ok(public_id)
    })
    .await
}

/// Called with the server locked. Even a finished installation must confirm the same key on Retry.
pub(crate) async fn retry(user: &User, mut server: Server) -> laravel::Result<()> {
    if !allowed(user).await? || server.team_id != user.current_team_id {
        return Err(laravel::abort(403));
    }
    update!(server { provision_step: 0 }).await?;
    AuditLog::on_server(user, &server, "server.provision", "queued", None).await?;
    connect::start(server, false).await
}
