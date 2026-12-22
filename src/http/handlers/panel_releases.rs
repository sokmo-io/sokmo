//! Looking for a new release of the panel.

use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::actions::panel_updates;
use crate::models::{AuditLog, PanelRelease, User};

pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    let found = panel_updates::check().await?;
    if found.check_error.is_none() && found.newer()?.is_none() {
        inertia::flash("success", "You have the newest version.")?;
    }
    Ok(redirect!(super::settings::about::show))
}

#[laravel::input]
#[validate(authenticated)]
pub struct Checks {
    check_daily: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Checks>,
) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    let mut release = PanelRelease::current().await?;
    if release.check_daily != input.check_daily {
        update!(release {
            check_daily: input.check_daily
        })
        .await?;
        let action = if input.check_daily {
            "panel.checks.on"
        } else {
            "panel.checks.off"
        };
        AuditLog::user(&user, action, "Sokmo", "succeeded", None).await?;
    }
    Ok(redirect!(super::settings::about::show))
}

pub mod dismissals {
    use super::*;

    #[laravel::input]
    #[validate(authenticated)]
    pub struct Dismissal {
        #[validate(required, max_length(32))]
        version: String,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        Valid(input): Valid<Dismissal>,
    ) -> laravel::Result<Redirect> {
        panel_updates::authorize(&user).await?;
        panel_updates::dismiss(&input.version).await?;
        Ok(redirect!(super::super::overview::show))
    }
}
