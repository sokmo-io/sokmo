use laravel::container::Inject;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sokmo_engine::agent;

use crate::http::handlers::servers;
use crate::models::{AuditLog, Server, ServerPolicy, ServerStatus, User};
use crate::services::{commands, remote::Remote};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    EnableReboots,
    DisableReboots,
    RestartPostgres,
}

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Maintenance {
    pub operation: Operation,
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
            if !server.postgres_restart_pending {
                invalid!(operation => "No PostgreSQL restart is pending.");
            }
            ("server.postgres_restart", agent::postgres_restart())
        }
    };
    let result = async {
        let connection = remote.connect(&server).await?;
        commands::require(&connection, &command).await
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
    if let Err(error) = result {
        invalid!(operation => format!("Could not apply this change. {error}"));
    }
    let message = match input.operation {
        Operation::RestartPostgres => {
            update!(server {
                postgres_restart_pending: false
            })
            .await?;
            "Restarted PostgreSQL."
        }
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
    Ok(redirect!(servers::show, server.public_id))
}
