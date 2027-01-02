use laravel::container::Inject;
use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sokmo_engine::agent;
use sokmo_engine::database::DatabaseKind;

use crate::actions::updates;
use crate::http::handlers::{servers, site_setups};
use crate::models::{
    AuditLog, ProgramState, Server, ServerDatabase, ServerPolicy, ServerStatus, Site, SitePolicy, User,
};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    EnableReboots,
    DisableReboots,
    RestartPostgres,
    /// MySQL or MariaDB. A server has at most one of them.
    RestartDatabase,
    /// PHP sites and services that use old files. Never a database program, a Rust or a Go site.
    RestartServices,
}

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Maintenance {
    pub operation: Operation,
    retry_site: Option<Uuid>,
}

/// After the restart of a program, it listens again wherever sites need it. Another restart may have
/// changed the list meanwhile. The caller has a transaction.
async fn listens_again(server_id: u64, restarted: DatabaseKind) -> laravel::Result<Server> {
    let mut server = Server::query().lock_for_update().find_or_fail(server_id).await?;
    let mut left = server.database_unreachable.clone();
    left.0.retain(|(kind, _)| *kind != restarted);
    update!(server {
        database_unreachable: left
    })
    .await?;
    Ok(server)
}

async fn prepare(
    server: &Server,
    operation: Operation,
) -> laravel::Result<(Option<ServerDatabase>, &'static str, sokmo_engine::RemoteCommand)> {
    crate::actions::site_move::check_server(server.id, "operation").await?;
    if server.known_status() != ServerStatus::Ready
        || server.ssh_user != agent::USER
        || server.switch_holds_maintenance()
    {
        invalid!(operation => "Switch this server to the Sokmo agent first.");
    }
    let second = ServerDatabase::on(server.id).await?;
    if matches!(operation, Operation::RestartDatabase)
        && second
            .as_ref()
            .is_some_and(|program| program.state == ProgramState::Unknown)
    {
        invalid!(operation => ProgramState::UPDATE);
    }
    let second = second.filter(|program| program.state == ProgramState::Ready);
    // The page offers a restart for this too.
    let is_away = |kind| server.database_unreachable.iter().any(|(away, _)| *away == kind);
    let (action, command) = match operation {
        Operation::EnableReboots => ("server.reboot_window", agent::reboot_window(true)),
        Operation::DisableReboots => ("server.reboot_window", agent::reboot_window(false)),
        Operation::RestartPostgres => {
            if !server.postgres_restart_pending
                && !is_away(DatabaseKind::Postgresql)
                && !updates::is_old(server, DatabaseKind::Postgresql).await?
            {
                invalid!(operation => "No PostgreSQL restart is pending.");
            }
            ("server.postgres_restart", agent::postgres_restart())
        }
        Operation::RestartDatabase => {
            let Some(program) = &second else {
                invalid!(operation => "This server has no other database program.");
            };
            let kind = program.program();
            if !program.restart_pending && !is_away(kind) && !updates::is_old(server, kind).await? {
                invalid!(operation => format!("No {} restart is pending.", kind.name()));
            }
            ("server.database_restart", agent::database_restart(kind))
        }
        Operation::RestartServices => {
            if !updates::supported(server) {
                invalid!(operation => "This needs a newer sokmo-agent. The server installs it by itself within a day.");
            }
            ("server.restart_services", sokmo_engine::updates::restart())
        }
    };
    Ok((second, action, command))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    mut server: Server,
    Valid(input): Valid<Maintenance>,
) -> laravel::Result<Redirect> {
    let (second, action, command) = prepare(&server, input.operation).await?;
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
        if let Some(reason) = crate::actions::site_move::server_reason(server.id).await? {
            return Err(laravel::Error::msg(reason));
        }
        if matches!(input.operation, Operation::RestartServices) {
            return Box::pin(updates::restart_services(&connection, &server)).await;
        }
        commands::require(&connection, &command).await?;
        if matches!(input.operation, Operation::RestartPostgres | Operation::RestartDatabase) {
            read_updates(&connection, &server).await;
        }
        Ok("")
    }
    .await;
    AuditLog::user(
        &user,
        action,
        &server.name,
        if result.is_ok() { "succeeded" } else { "failed" },
        Some(match (input.operation, &second) {
            (Operation::RestartDatabase, Some(program)) => {
                json!({ "operation": input.operation, "server_id": server.id, "program": program.program().name() })
            }
            _ => json!({ "operation": input.operation, "server_id": server.id }),
        }),
    )
    .await?;
    let restarted = match result {
        Ok(message) => message,
        Err(error) => invalid!(operation => format!("Could not apply this change. {error}")),
    };
    let message = match input.operation {
        Operation::RestartPostgres => {
            db::transaction(async |_| {
                let mut server = listens_again(server.id, DatabaseKind::Postgresql).await?;
                update!(server {
                    postgres_restart_pending: false
                })
                .await
            })
            .await?;
            if let Some(site) = retry {
                return site_setups::retry(&user, site).await;
            }
            "Restarted PostgreSQL."
        }
        Operation::RestartDatabase => {
            if let Some(mut program) = second {
                db::transaction(async |_| {
                    listens_again(server.id, program.program()).await?;
                    update!(program { restart_pending: false }).await
                })
                .await?;
            }
            "Restarted it. Its sites connect again by themselves."
        }
        Operation::RestartServices => restarted,
        operation => {
            let reboot_window = matches!(operation, Operation::EnableReboots);
            let tells_plan = updates::tells_reboot_plan(&server);
            update!(server { reboot_window }).await?;
            // After the result is saved, because this can take a while.
            if tells_plan && let Ok(connection) = remote.connect(&server).await {
                read_updates(&connection, &server).await;
            }
            match (reboot_window, tells_plan) {
                (true, _) => "Automatic restarts are on, at 03:30 server time.",
                (false, true) => "Automatic restarts are off.",
                (false, false) => {
                    "Automatic restarts are off. If the server has already planned one for tonight, it stays."
                }
            }
        }
    };
    inertia::flash("success", message)?;
    Ok(redirect!(servers::show, server.public_id, "updates"))
}

/// What waits and what is planned can be different now. The next reading comes by itself, so this may fail.
async fn read_updates(connection: &Connection, server: &Server) {
    if let Err(error) = Box::pin(updates::refresh(connection, server)).await {
        tracing::warn!(server_id = server.id, %error, "could not read which updates wait");
    }
}
