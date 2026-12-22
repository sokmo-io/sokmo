//! The one-click update of the panel itself.

use laravel::container::Inject;
use laravel::prelude::*;

use crate::actions::panel_updates::{self, Progress};
use crate::models::User;
use crate::services::panel_updater::PanelUpdater;

/// Read every second or two while an update runs, by a page that the old release may have served.
/// Keep the fields when this changes.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    updater: Inject<PanelUpdater>,
) -> laravel::Result<Json<Option<Progress>>> {
    panel_updates::authorize(&user).await?;
    Ok(Json(panel_updates::progress(&updater).await?))
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewUpdate {
    #[validate(required, max_length(32))]
    version: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    updater: Inject<PanelUpdater>,
    Valid(input): Valid<NewUpdate>,
) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    panel_updates::start(&user, &updater, &input.version).await?;
    Ok(redirect!(super::settings::about::show))
}

pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    panel_updates::authorize(&user).await?;
    if Box::pin(panel_updates::cancel(&user)).await? {
        laravel::inertia::flash("success", "Update cancelled. Nothing was changed.")?;
    } else {
        laravel::inertia::flash("error", "The update already started.")?;
    }
    Ok(redirect!(super::settings::about::show))
}
