use laravel::container::Inject;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sokmo_engine::agent;

use crate::actions::updates;
use crate::http::handlers::{servers, site_setups};
use crate::models::{AuditLog, Server, ServerPolicy, ServerStatus, Site, SitePolicy, User};
use crate::services::{commands, remote::Remote};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    EnableReboots,
    DisableReboots,
    RestartPostgres,
    /// PHP sites and services that use old files. Never PostgreSQL, a Rust or a Go site.
    RestartServices,
}

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Maintenance {
    pub operation: Operation,
    retry_site: Option<Uuid>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    mut server: Server,
    Valid(input): Valid<Maintenance>,
) -> laravel::Result<Redirect> {
    if server.status != ServerStatus::Ready
        || server.ssh_user != agent::USER
        || server.switching_agent
        || server.agent_phase.is_some()
    {
        invalid!(operation => "Switch this server to the Sokmo agent first.");
    }
    let (action, command) = match input.operation {
        Operation::EnableReboots => ("server.reboot_window", agent::reboot_window(true)),
        Operation::DisableReboots => ("server.reboot_window", agent::reboot_window(false)),
        Operation::RestartPostgres => {
            if !server.postgres_restart_pending && !updates::postgres_is_old(&server).await? {
                invalid!(operation => "No PostgreSQL restart is pending.");
            }
            ("server.postgres_restart", agent::postgres_restart())
        }
        Operation::RestartServices => {
            if !updates::supported(&server) {
                invalid!(operation => "This needs a newer sokmo-agent. The server installs it by itself within a day.");
            }
            ("server.restart_services", sokmo_engine::updates::restart())
        }
    };
    let retry = if let Some(id) = input.retry_site {
        let site = Site::query()
            .filter(Site::public_id.eq(id) & Site::team_id.eq(server.team_id) & Site::database_server_id.eq(server.id))
            .first_or_fail()
            .await?;
        user.authorize(SitePolicy::update, &site).await?;
        if !matches!(input.operation, Operation::RestartPostgres)
            || !crate::actions::databases::needs_restart(&site, &server)
        {
            invalid!(operation => "This site no longer needs a PostgreSQL restart. Refresh the page and check setup.");
        }
        Some(site)
    } else {
        None
    };
    let result = async {
        let connection = remote.connect(&server).await?;
        if matches!(input.operation, Operation::RestartServices) {
            return Box::pin(updates::restart_services(&connection, &server)).await;
        }
        commands::require(&connection, &command).await?;
        if matches!(input.operation, Operation::RestartPostgres)
            && let Err(error) = Box::pin(updates::refresh(&connection, &server)).await
        {
            tracing::warn!(server_id = server.id, %error, "could not read which updates wait");
        }
        Ok(0)
    }
    .await;
    AuditLog::user(
        &user,
        action,
        &server.name,
        if result.is_ok() { "succeeded" } else { "failed" },
        Some(json!({ "operation": input.operation, "server_id": server.id })),
    )
    .await?;
    let left = match result {
        Ok(left) => left,
        Err(error) => invalid!(operation => format!("Could not apply this change. {error}")),
    };
    let message = match input.operation {
        Operation::RestartPostgres => {
            update!(server {
                postgres_restart_pending: false
            })
            .await?;
            if let Some(site) = retry {
                return site_setups::retry(&user, site).await;
            }
            "Restarted PostgreSQL."
        }
        Operation::RestartServices if left == 0 => "Everything uses the new files now.",
        Operation::RestartServices => "Restarted what Sokmo can restart. The page names what is left.",
        operation => {
            let reboot_window = matches!(operation, Operation::EnableReboots);
            update!(server { reboot_window }).await?;
            if reboot_window {
                "Automatic reboots enabled for 03:30 server time."
            } else {
                "Automatic reboots disabled."
            }
        }
    };
    inertia::flash("success", message)?;
    Ok(redirect!(servers::show, server.public_id, "updates"))
}
