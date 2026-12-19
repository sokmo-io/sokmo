use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::http::handlers::servers;
use crate::models::{AuditLog, Server, ServerPolicy, User};

/// Forgets the server's pinned SSH host key, so the next connection trusts the key the server
/// presents then. For a server that was rebuilt or got new host keys on purpose; check the new
/// fingerprint on the server's console first...
pub async fn destroy(Authenticated(user): Authenticated<User>, mut server: Server) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::provision, &server).await?;

    let Some(previous) = server.host_key_fingerprint.clone() else {
        invalid!(server => "Sokmo has not pinned a host key for this server yet.");
    };

    update!(server {
        host_key: None::<String>,
        host_key_fingerprint: None::<String>,
        host_key_trusted_at: None::<laravel::time::Timestamp>,
    })
    .await?;

    AuditLog::user(
        &user,
        "server.host_key.reset",
        &server.name,
        "succeeded",
        Some(json!({ "previous_fingerprint": previous })),
    )
    .await?;

    inertia::flash(
        "success",
        format!(
            "Sokmo forgot {}'s host key. It trusts the key the server presents at the next connection.",
            server.name
        ),
    )?;

    Ok(redirect!(servers::show, server.id))
}
