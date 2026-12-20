use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::servers;
use crate::jobs::SwitchServerAgent;
use crate::models::{AuditLog, Server, ServerPolicy, ServerStatus, User};

pub async fn store(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::provision, &server).await?;
    db::transaction(async |_| {
        let mut locked = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if locked.status != ServerStatus::Ready || locked.ssh_user != "root" || locked.switching_agent {
            invalid!(server => "Only ready servers using root can switch to the agent.");
        }
        update!(locked {
            switching_agent: true,
            agent_error: None::<String>,
        })
        .await?;
        AuditLog::user(&user, "server.agent", &locked.name, "queued", None).await?;
        SwitchServerAgent { server: locked }.dispatch().await?;
        Ok(())
    })
    .await?;
    inertia::flash("success", "Switching to the Sokmo agent. Root SSH login stays enabled.")?;
    Ok(redirect!(servers::show, server.public_id))
}
