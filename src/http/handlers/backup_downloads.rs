use std::time::Duration;

use laravel::prelude::*;
use serde_json::json;

use crate::actions::storage;
use crate::models::{AuditLog, Backup, BackupPolicy, BackupStatus, User};
use crate::services::public_http::Resolver;

const VALID: Duration = Duration::from_secs(5 * 60);

/// Makes a short-lived link to the encrypted file. The browser downloads it from the bucket.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut backup: Backup,
    resolver: Inject<Resolver>,
) -> laravel::Result<Response> {
    user.authorize(BackupPolicy::download, &backup).await?;
    backup.load(Backup::storage_connection).await?;
    let (BackupStatus::Succeeded, Some(connection), Some(key)) = (
        backup.known_status(),
        backup.storage_connection.as_ref(),
        &backup.object_key,
    ) else {
        return Err(laravel::abort(404));
    };
    let link = match storage::open(connection, &resolver).await {
        Ok(bucket) => bucket.download_url(key, &backup.file_name(), VALID),
        Err(error) => Err(error),
    };
    let url = match link {
        Ok(url) => url,
        Err(error) => {
            return Ok(Json(json!({ "message": error.to_string() }))
                .with_status(422)
                .with_header("cache-control", "no-store"));
        }
    };
    AuditLog::user(&user, "backup.download", &backup.domain, "succeeded", None).await?;

    Ok(Json(json!({ "url": url })).with_header("cache-control", "no-store"))
}
