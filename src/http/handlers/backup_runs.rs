use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::backups;
use crate::models::{Backup, BackupPolicy, StopCause, User};
use crate::services::{public_http::Resolver, remote::Remote};

/// Stops a backup that waits or runs.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    backup: Backup,
    remote: Inject<dyn Remote>,
    resolver: Inject<Resolver>,
) -> laravel::Result<Redirect> {
    user.authorize(BackupPolicy::stop, &backup).await?;
    if backup.status.active() {
        let reason = format!("{} stopped it.", user.name);
        if let Err(error) = Box::pin(backups::stop(&*remote, &resolver, &backup, StopCause::Person, &reason)).await {
            tracing::warn!(backup_id = backup.id, %error, "could not stop a backup");
            invalid!(backup => "Could not reach the server to stop the backup. Try again.");
        }
    }
    inertia::flash("success", format!("Stopped the backup of {}.", backup.domain))?;

    Ok(Redirect::back())
}
