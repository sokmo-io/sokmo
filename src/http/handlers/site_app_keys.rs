use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::app_key_files;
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

/// The key as a file to save, for the owner. The route asks who they are first.
pub mod files {
    use super::*;

    pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Response> {
        user.authorize(SitePolicy::download_app_key, &site).await?;
        let content = app_key_files::download(&user, &site).await?;
        let file = json!({ "name": format!("{}-app-key.txt", site.domain), "content": content });
        Ok(Json(file).with_header("cache-control", "no-store"))
    }
}

/// Brings the app key from the server to the panel, without showing it.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    mut site: Site,
) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::deploy, &site).await?;
    crate::actions::site_move::check(&site, "app_key").await?;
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
            invalid!(app_key => read_error(&error, &server.name));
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

fn read_error(error: &laravel::Error, server: &str) -> String {
    match error.downcast_ref() {
        Some(NoAppKey::Link | NoAppKey::Unsure(_) | NoAppKey::Several(_) | NoAppKey::TooLong(_)) => error.to_string(),
        _ => format!("Sokmo could not read the app key on {server}. Try again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_a_key_from_a_link_explains_how_to_replace_it() {
        assert_eq!(
            read_error(&NoAppKey::Link.into(), "Shop"),
            "shared/.env is a link. Replace it with the app’s own file, then retry."
        );
        assert_eq!(
            read_error(&laravel::Error::msg("private-output"), "Shop"),
            "Sokmo could not read the app key on Shop. Try again."
        );
    }
}
