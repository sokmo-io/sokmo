use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::servers;
use crate::models::{AuditLog, ConnectToken, Server, ServerPolicy, ServerStatus, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Provision {
    #[serde(default)]
    console_access: bool,
    address: Option<String>,
    /// Stay on the page that asked, which shows the steps too.
    #[serde(default)]
    stay: bool,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<Provision>,
) -> laravel::Result<Redirect> {
    let id = server.public_id;
    let name = laravel::db::transaction(async |_| {
        let current = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if current.adding_root_key() {
            return Err(laravel::abort(423));
        }
        if current.status == ServerStatus::Ready {
            invalid!(server => "This server is already provisioned.");
        }
        if current.status == ServerStatus::Provisioning && current.provision_started_at.is_some() {
            invalid!(server => "Server setup is already in progress.");
        }
        if current.needs_an_answer() {
            invalid!(server => "Say first what happens to the programs that run on this server.");
        }
        if current.ip_address.is_unspecified() {
            invalid!(server => "Connect the server first.");
        }
        if let Some(token) = ConnectToken::for_server(current.id).await? {
            if token.confirmation().is_some() {
                invalid!(server => "An owner must confirm the report address first.");
            }
            if token
                .report
                .as_ref()
                .and_then(|r| r["failures"].as_array())
                .is_none_or(|errors| !errors.is_empty())
            {
                invalid!(server => "Fix the failed checks and run the connect command again.");
            }
            if current.status == ServerStatus::Waiting
                && !input.console_access
                && !crate::actions::connect::owner_keys(&current)
                    .await?
                    .iter()
                    .any(|key| current.has_root_key(Some(&token), key))
            {
                invalid!(server => "Add an owner’s SSH key to root or confirm console access.");
            }
        }
        let address = format!("{}:{}", current.ip_address, current.ssh_port);
        if current.ip_address != server.ip_address
            || current.ssh_port != server.ssh_port
            || ((input.console_access || input.address.is_some()) && input.address.as_ref() != Some(&address))
        {
            invalid!(server => "The server address changed. Reload before starting setup.");
        }
        if current.host_key.is_none() {
            invalid!(server => "An owner must verify the SSH host key before setup.");
        }
        let console_access = current.console_access || input.console_access;
        let name = current.name.clone();
        crate::actions::connect::start(current, console_access).await?;
        AuditLog::user(
            &user,
            "server.provision",
            &name,
            "queued",
            Some(serde_json::json!({"console_access":console_access})),
        )
        .await?;
        Ok(name)
    })
    .await?;

    inertia::flash("started", format!("Setting up {name}. This page shows each step."))?;

    if input.stay {
        return Ok(Redirect::back());
    }
    Ok(redirect!(servers::show, id))
}
