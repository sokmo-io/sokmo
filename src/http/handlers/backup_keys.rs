use laravel::prelude::*;
use serde_json::json;

use crate::actions::backup_keys;
use crate::models::{BackupKeyPolicy, Team, User};

/// What the browser got with the file.
#[laravel::input]
#[validate(authenticated)]
pub struct Receipt {
    #[validate(required, max_length(80))]
    pub receipt: String,
}

/// Gives the owner the key as a file to save. It is the same key every time.
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    user.authorize(BackupKeyPolicy::download, ()).await?;
    let team = Team::current(&user).await?;
    let (content, receipt) = Box::pin(backup_keys::download(&user, &team)).await?;
    let file = json!({ "name": "sokmo-backup-key.txt", "content": content, "receipt": receipt });
    Ok(Json(file).with_header("cache-control", "no-store"))
}

/// The browser has the whole file. Only then the panel takes the key as downloaded.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Receipt>,
) -> laravel::Result<Json<serde_json::Value>> {
    user.authorize(BackupKeyPolicy::download, ()).await?;
    let team = Team::current(&user).await?;
    Box::pin(backup_keys::saved(&team, &input.receipt)).await?;
    Ok(Json(json!({ "saved": true })))
}
