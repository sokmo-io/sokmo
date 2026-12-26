use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::restores;
use crate::models::{Backup, BackupPolicy, BackupRestore, BackupRestorePolicy, User};
use crate::services::jobs;
use crate::services::remote::Remote;

/// Restores a backup into a new database. The site keeps its own.
pub async fn store(Authenticated(user): Authenticated<User>, backup: Backup) -> laravel::Result<Redirect> {
    user.authorize(BackupPolicy::restore, &backup).await?;
    let (site, _) = Box::pin(restores::request(&user, &backup)).await?;
    inertia::flash(
        "started",
        format!(
            "Restoring a backup of {} beside its database. Nothing changes for the site yet.",
            site.name
        ),
    )?;

    Ok(Redirect::to(format!("/sites/{}/backups", site.public_id)))
}

#[laravel::input]
#[validate(authorize(BackupRestorePolicy::change, route))]
pub struct RemoveCopy {
    /// The name of the database that the person saw.
    #[validate(required)]
    pub database: String,
}

/// Removes the database that the site does not use.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    backup_restore: BackupRestore,
    Valid(input): Valid<RemoveCopy>,
) -> laravel::Result<Redirect> {
    Box::pin(restores::remove_copy(&user, &backup_restore, &input.database)).await?;
    inertia::flash("started", format!("Removing {}.", input.database))?;

    Ok(Redirect::back())
}

pub mod runs {
    use super::*;

    /// Stops a restore or a test that waits or runs.
    pub async fn destroy(
        Authenticated(user): Authenticated<User>,
        backup_restore: BackupRestore,
        remote: Inject<dyn Remote>,
    ) -> laravel::Result<Redirect> {
        user.authorize(BackupRestorePolicy::stop, &backup_restore).await?;
        if let Err(error) = Box::pin(restores::stop(&user, &*remote, &backup_restore)).await {
            tracing::warn!(restore_id = backup_restore.id, %error, "could not stop a restore");
            if jobs::newer(&error) {
                invalid!(restore => error.to_string());
            }
            invalid!(restore => "The server has not confirmed the stop. Try again in a minute.");
        }

        Ok(Redirect::back())
    }
}

pub mod switches {
    use super::*;

    #[laravel::input]
    #[validate(authorize(BackupRestorePolicy::change, route))]
    pub struct Switch {
        /// The site's name, typed.
        #[validate(required)]
        pub confirmation: String,
    }

    /// The site uses the restored database from now on.
    pub async fn store(
        Authenticated(user): Authenticated<User>,
        backup_restore: BackupRestore,
        Valid(input): Valid<Switch>,
    ) -> laravel::Result<Redirect> {
        Box::pin(restores::switch(&user, &backup_restore, &input.confirmation)).await?;
        inertia::flash(
            "started",
            format!("Switching {} to the restored database.", backup_restore.site_name),
        )?;

        Ok(Redirect::back())
    }

    /// The site uses its own database again.
    pub async fn destroy(
        Authenticated(user): Authenticated<User>,
        backup_restore: BackupRestore,
    ) -> laravel::Result<Redirect> {
        user.authorize(BackupRestorePolicy::change, &backup_restore).await?;
        Box::pin(restores::go_back(&user, &backup_restore)).await?;
        inertia::flash(
            "started",
            format!("Putting {} back on its own database.", backup_restore.site_name),
        )?;

        Ok(Redirect::back())
    }
}
