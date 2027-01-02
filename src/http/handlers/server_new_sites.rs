use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::servers;
use crate::models::{AuditLog, Server, ServerPolicy, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct NewSites {
    allowed: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<NewSites>,
) -> laravel::Result<Redirect> {
    let allowed = input.allowed;
    laravel::db::transaction(async |_| {
        let mut current = Server::query().lock_for_update().find_or_fail(server.id).await?;
        if !current.known() {
            invalid!(server => Server::UNKNOWN);
        }
        if !current.runs_panel {
            invalid!(allowed => "Only the server that runs Sokmo has this setting. Open that server’s settings.");
        }
        if current.allow_new_sites != allowed {
            update!(current {
                allow_new_sites: allowed
            })
            .await?;
            AuditLog::on_server(
                &user,
                &current,
                "server.update",
                "succeeded",
                Some(serde_json::json!({"new_sites": allowed})),
            )
            .await?;
        }
        Ok(())
    })
    .await?;

    let message = if allowed {
        "This server accepts new sites again."
    } else {
        "New sites are turned off on this server."
    };
    inertia::flash("success", message)?;
    Ok(redirect!(servers::show, &server, "settings"))
}
