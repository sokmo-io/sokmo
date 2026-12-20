use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::servers;
use crate::jobs::ProvisionServer;
use crate::models::{AuditLog, Server, ServerPolicy, ServerStatus, User};

/// Starts provisioning, or continues it after a failed step...
pub async fn store(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::provision, &server).await?;

    if server.status == ServerStatus::Ready || server.ssh_user != "root" {
        invalid!(server => "This server is already provisioned.");
    }

    let name = server.name.clone();
    let id = server.public_id;
    ProvisionServer { server }.dispatch().await?;

    AuditLog::user(&user, "server.provision", &name, "queued", None).await?;

    inertia::flash("success", format!("Setting up {name}. Each step shows up below."))?;

    Ok(redirect!(servers::show, id))
}
