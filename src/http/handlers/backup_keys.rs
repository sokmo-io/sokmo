use laravel::prelude::*;
use serde_json::json;

use crate::actions::backup_keys;
use crate::models::{BackupKeyPolicy, Team, User};

/// Gives the owner the key as a file to save. It is the same key every time.
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    user.authorize(BackupKeyPolicy::download, ()).await?;
    let team = Team::current(&user).await?;
    let content = Box::pin(backup_keys::download(&user, &team)).await?;

    Ok(Json(json!({ "name": "sokmo-backup-key.txt", "content": content })).with_header("cache-control", "no-store"))
}
