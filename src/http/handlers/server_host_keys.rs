use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::{site_move, sokmo_before};
use crate::http::handlers::servers;
use crate::models::{AuditLog, Server, ServerPolicy, User};
use crate::services::{
    remote::{Remote, may_connect},
    ssh_keys,
};
use crate::support::connection_problem::ConnectionProblem;

#[laravel::input]
#[validate(authorize(ServerPolicy::pin_host_key, route))]
pub struct HostKey {
    #[validate(required, regex(r"\ASHA256:[A-Za-z0-9+/]{43}\z").message("Paste the SHA256 fingerprint from the server console."))]
    fingerprint: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<HostKey>,
) -> laravel::Result<Redirect> {
    if server.host_key.is_some() || server.ip_address.is_unspecified() {
        invalid!(fingerprint => "Check the server address and existing host key first.");
    }
    if let Err(problem) = may_connect(&server) {
        invalid!(fingerprint => problem);
    }
    let Some(key) = remote.scan_host_key(&server).await else {
        invalid!(fingerprint => "Could not read the Ed25519 host key. Check the server address, SSH port and firewall.");
    };
    if ssh_keys::fingerprint(&key).as_ref() != Some(&input.fingerprint) {
        invalid!(fingerprint => "The SSH host key does not match the console fingerprint. Sokmo refused to log in.");
    }

    laravel::db::transaction(async |_| {
        let mut current = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        site_move::check_server(current.id, "fingerprint").await?;
        if !current.known() || current.host_key.is_some() || current.ip_address != server.ip_address || current.ssh_port != server.ssh_port
        {
            invalid!(fingerprint => "The server changed. Reload before verifying its key.");
        }
        if sokmo_before::runs_the_panel(&current, &input.fingerprint).await? {
            invalid!(fingerprint => format!("{} Enter the address of another server.", sokmo_before::PANEL_MACHINE));
        }
        if let Some(name) = sokmo_before::known_as(&current, &input.fingerprint).await? {
            invalid!(fingerprint => format!("This machine is in Sokmo already, as {name}. Enter the address of another server."));
        }
        // Such an error speaks of the key before. Any other one stays true: nobody signed in to read the key.
        let error = current
            .metrics_error
            .clone()
            .filter(|error| ConnectionProblem::of(error) != ConnectionProblem::HostKey);
        update!(current {
            host_key: Some(key.as_str()),
            host_key_fingerprint: Some(input.fingerprint.as_str()),
            host_key_trusted_at: Some(laravel::now().timestamp()),
            metrics_error: error,
        })
        .await?;
        AuditLog::on_server(
            &user,
            &current,
            "server.host_key.pin",
            "succeeded",
            Some(json!({"fingerprint":input.fingerprint})),
        )
        .await?;
        Ok(())
    })
    .await?;

    inertia::flash("success", "SSH host key verified.")?;
    Ok(redirect!(servers::show, &server))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::pin_host_key, &server).await?;

    laravel::db::transaction(async |_| {
        let mut server = Server::query().lock_for_update().find_or_fail(server.id).await?;
        site_move::check_server(server.id, "server").await?;
        if !server.known() {
            invalid!(server => Server::UNKNOWN);
        }
        let Some(previous) = server.host_key_fingerprint.clone() else {
            invalid!(server => "Sokmo has not pinned a host key for this server yet.");
        };

        update!(server {
            host_key: None::<String>,
            host_key_fingerprint: None::<String>,
            host_key_trusted_at: None::<laravel::time::Timestamp>,
        })
        .await?;

        AuditLog::on_server(
            &user,
            &server,
            "server.host_key.reset",
            "succeeded",
            Some(json!({ "previous_fingerprint": previous })),
        )
        .await?;
        Ok(())
    })
    .await?;

    inertia::flash(
        "success",
        format!(
            "Sokmo forgot {}'s host key. Verify the new key before connecting.",
            server.name
        ),
    )?;

    Ok(redirect!(servers::show, &server))
}
