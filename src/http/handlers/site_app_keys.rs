use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::environments;
use crate::models::{AuditLog, Server, Site, SitePolicy, User};
use crate::services::remote::Remote;

/// Brings the app key from the server to the panel, without showing it.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    mut site: Site,
) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::deploy, &site).await?;
    if environments::app_key_saved(&site) {
        return Ok(Redirect::back());
    }
    let server = Server::find_or_fail(site.server_id).await?;
    let read = match remote.connect(&server).await {
        Ok(connection) => Box::pin(environments::take_app_key(&connection, &mut site)).await,
        Err(error) => Err(error),
    };
    if let Err(error) = read {
        tracing::warn!(site_id = site.id, %error, "could not read the app key");
        invalid!(app_key => format!("Sokmo could not read the app key on {}. Try again.", server.name));
    }
    if !environments::app_key_saved(&site) {
        invalid!(app_key => "There is no app key on the server yet. The next deploy makes one.");
    }

    AuditLog::user(&user, "site.app_key", &site.domain, "succeeded", None).await?;
    inertia::flash("success", "Sokmo has the app key now.")?;

    Ok(Redirect::back())
}
