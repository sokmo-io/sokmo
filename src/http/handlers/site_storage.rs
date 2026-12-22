use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;

use crate::actions::storage;
use crate::models::{Site, SitePolicy, StorageConnection, User};

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct AttachStorage {
    #[validate(required)]
    pub connection: Uuid,
    #[serde(default)]
    pub restart: bool,
}

/// Points the site's `s3` disk at one of the team's storage connections.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<AttachStorage>,
) -> laravel::Result<Redirect> {
    let connection = StorageConnection::query()
        .filter(StorageConnection::public_id.eq(input.connection) & StorageConnection::team_id.eq(site.team_id))
        .first()
        .await?;
    let Some(connection) = connection else {
        invalid!(connection => "Choose one of this team's storage connections.");
    };

    let saved = Box::pin(storage::attach(&user, &site, &connection, input.restart)).await?;
    if saved.environment_pending_at.is_some() {
        inertia::flash(
            "started",
            format!(
                "Writing the keys of {} to the server. The Environment tab shows when it is done.",
                connection.name
            ),
        )?;
    } else {
        inertia::flash(
            "success",
            format!("Saved the keys of {} for {}.", connection.name, site.name),
        )?;
    }

    Ok(Redirect::back())
}
