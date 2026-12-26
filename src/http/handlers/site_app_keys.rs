use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::environments::{self, NoAppKey};
use crate::models::{AuditLog, Server, Site, SitePolicy, User};
use crate::services::remote::Remote;

/// The key that the server had stays, and the Environment page does not ask any more.
pub mod kept {
    use super::*;

    pub async fn store(Authenticated(user): Authenticated<User>, mut site: Site) -> laravel::Result<Redirect> {
        user.authorize(SitePolicy::update, &site).await?;
        environments::agree_to_app_key(&user, &mut site).await?;
        Ok(Redirect::back())
    }
}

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
    let collected = match remote.connect(&server).await {
        Ok(connection) => Box::pin(environments::collect_app_key(&connection, &mut site)).await,
        Err(error) => Err(error),
    };
    let same = match collected {
        Ok(same) => same,
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not read the app key");
            // A second try says the same until somebody repairs that line.
            let line = matches!(
                error.downcast_ref(),
                Some(NoAppKey::Unsure(_) | NoAppKey::Several(_) | NoAppKey::TooLong)
            );
            invalid!(app_key => if line {
                error.to_string()
            } else {
                format!("Sokmo could not read the app key on {}. Try again.", server.name)
            });
        }
    };
    if !environments::app_key_saved(&site) {
        invalid!(app_key => "There is no app key on the server yet. The next deploy makes one.");
    }
    if !same {
        invalid!(app_key => "Somebody saved another app key in Sokmo meanwhile, so that one stays.");
    }

    AuditLog::user(&user, "site.app_key", &site.domain, "succeeded", None).await?;
    inertia::flash("success", "Sokmo has the app key now.")?;

    Ok(Redirect::back())
}
