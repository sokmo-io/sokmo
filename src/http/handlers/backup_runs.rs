use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::backups;
use crate::models::{Backup, BackupPolicy, BackupStatus, Runtime, User};
use crate::services::{public_http::Resolver, remote::Remote};

/// Stops a backup that waits or runs.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    backup: Backup,
    remote: Inject<dyn Remote>,
    resolver: Inject<Resolver>,
) -> laravel::Result<Redirect> {
    user.authorize(BackupPolicy::stop, &backup).await?;
    if backup.known_status().active() {
        // After a stop, the next backup of the site is put in line.
        if !backups::may_work(&backup).await? {
            invalid!(backup => Runtime::UNKNOWN);
        }
        let reason = format!("{} stopped it.", user.name);
        if let Err(error) = Box::pin(backups::call_off(&*remote, &resolver, &backup, &reason)).await {
            tracing::warn!(backup_id = backup.id, %error, "could not stop a backup");
            invalid!(backup => "The server has not confirmed the stop. Try again in a minute.");
        }
    }
    // It can end by itself in the same moment, or since the page was read.
    let domain = &backup.domain;
    match Backup::find_or_fail(backup.id).await?.known_status() {
        BackupStatus::Unknown => invalid!(backup => "Sokmo cannot read this backup. Update Sokmo before stopping it."),
        BackupStatus::Succeeded => {
            let message = format!("The backup of {domain} was done before Sokmo could stop it.");
            inertia::flash("error", message)?;
        }
        BackupStatus::Failed => inertia::flash("error", format!("The backup of {domain} had ended already."))?,
        _ => inertia::flash("success", format!("Stopped the backup of {domain}."))?,
    }

    Ok(Redirect::back())
}
