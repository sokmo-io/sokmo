use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::servers;
use crate::jobs::SwitchServerAgent;
use crate::models::{AuditLog, Server, ServerPolicy, User};

pub async fn store(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::provision, &server).await?;
    db::transaction(async |_| {
        let mut locked = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        locked.check_agent_phase()?;
        crate::actions::site_move::check_server(locked.id, "server").await?;
        if !locked.can_switch_agent() || locked.switching_agent {
            invalid!(server => "Only ready servers using root can switch to the agent.");
        }
        update!(locked {
            switching_agent: true,
            agent_switch_started_at: laravel::now(),
            maintenance_id: laravel::str::uuid(),
            maintenance_claimed: false,
            agent_error: None::<String>,
        })
        .await?;
        AuditLog::on_server(&user, &locked, "server.agent", "queued", None).await?;
        SwitchServerAgent::new(locked).dispatch().await?;
        Ok(())
    })
    .await?;
    inertia::flash(
        "started",
        "Switching to the Sokmo agent. SSH will use keys only. This page shows when it is done.",
    )?;
    Ok(redirect!(servers::show, server.public_id, "access"))
}
