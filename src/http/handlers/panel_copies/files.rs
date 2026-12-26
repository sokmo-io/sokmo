use laravel::prelude::*;
use serde_json::json;

use crate::actions::{panel_updates, recovery_file};
use crate::http::handlers::backup_keys::Receipt;
use crate::models::User;

/// Gives the panel's owner the recovery file. The route asks who they are first.
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    panel_updates::authorize(&user).await?;
    let file = Box::pin(recovery_file::download(&user)).await?;
    let file = json!({ "name": recovery_file::NAME, "content": file.content, "receipt": file.receipt });
    Ok(Json(file).with_header("cache-control", "no-store"))
}

/// The browser has the whole file, so it was downloaded. Whether somebody kept it, the panel cannot know.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Receipt>,
) -> laravel::Result<Json<serde_json::Value>> {
    panel_updates::authorize(&user).await?;
    Box::pin(recovery_file::saved(&input.receipt)).await?;
    Ok(Json(json!({ "saved": true })))
}
