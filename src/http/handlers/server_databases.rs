use laravel::prelude::*;
use serde::Deserialize;

use crate::actions::database_programs;
use crate::models::{Server, ServerPolicy, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct NewServerDatabase {
    #[validate(required, max_length(16))]
    pub kind: String,
    #[validate(required, max_length(16))]
    pub version: String,
}

/// Installs a database program. The page shows how it goes.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<NewServerDatabase>,
) -> laravel::Result<Redirect> {
    Box::pin(database_programs::install(&user, &server, &input.kind, &input.version)).await?;
    Ok(redirect!(super::servers::show, &server, "databases"))
}

/// Starting one that takes no connections.
pub mod starts {
    use laravel::container::Inject;
    use laravel::inertia;
    use laravel::validation::invalid;
    use serde_json::json;
    use sokmo_engine::database::DatabaseKind;
    use sokmo_engine::database_programs::{RUNNING_UNCHECKED, START_UNCHECKED};

    use super::*;
    use crate::actions::database_answers;
    use crate::models::{AuditLog, ProgramState};
    use crate::services::remote::Remote;
    use crate::support::redact::Redactor;

    #[derive(Deserialize)]
    pub struct Program {
        kind: String,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        remote: Inject<dyn Remote>,
        server: Server,
        Params(program): Params<Program>,
    ) -> laravel::Result<Redirect> {
        user.authorize(ServerPolicy::provision, &server).await?;
        let kind = DatabaseKind::from_key(&program.kind).ok_or_else(|| laravel::abort(404))?;
        let there = server.programs().await?;
        if !there
            .iter()
            .any(|program| program.kind == kind && program.state == ProgramState::Ready)
        {
            return Err(laravel::abort(404));
        }
        if !database_answers::supported(&server) {
            invalid!(program => "This needs a newer sokmo-agent. The server installs it by itself within a day.");
        }
        if server.switch_holds_maintenance() {
            invalid!(program => "Sokmo is updating the agent on this server. Try again in a few minutes.");
        }
        let name = kind.name();
        let result = Box::pin(database_answers::start(&*remote, &server, kind)).await;
        let came_back = result.as_ref().is_ok_and(|start| start.answers);
        AuditLog::user(
            &user,
            "server.database_start",
            &server.name,
            if came_back { "succeeded" } else { "failed" },
            Some(json!({ "server_id": server.id, "program": name })),
        )
        .await?;
        match result {
            Err(error) => {
                let message = match error.to_string().as_str() {
                    RUNNING_UNCHECKED => format!("Sokmo did not restart {name}. {RUNNING_UNCHECKED}"),
                    START_UNCHECKED => format!("Sokmo asked the server to start {name}. {START_UNCHECKED}"),
                    reason => format!(
                        "Sokmo could not confirm the start of {name}. {}. Try again.",
                        reason.trim_end_matches('.')
                    ),
                };
                invalid!(program => message);
            }
            Ok(start) if start.answers => {
                inertia::flash("success", format!("{name} takes connections again."))?;
            }
            Ok(start) => {
                let sites = database_programs::sites_in(server.id, kind).get().await?;
                let redactor = Redactor::for_sites(&sites);
                let log: Vec<String> = start.log.iter().map(|line| redactor.redact(line)).collect();
                inertia::flash(
                    "not_started",
                    json!({ "kind": kind, "starting": start.starting, "log": log }),
                )?;
            }
        }
        Ok(Redirect::back())
    }
}
