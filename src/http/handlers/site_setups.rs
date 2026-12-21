use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::sites;
use crate::jobs::SetUpSite;
use crate::models::{AuditLog, SetupStatus, Site, SitePolicy, User};

/// Runs the site setup again: after a failure, or to rewrite the units and Caddy block...
pub async fn store(Authenticated(user): Authenticated<User>, site: Site) -> laravel::Result<Redirect> {
    user.authorize(SitePolicy::update, &site).await?;

    retry(&user, site).await
}

pub(super) async fn retry(user: &User, site: Site) -> laravel::Result<Redirect> {
    if site.environment_pending_at.is_some() {
        invalid!(setup => "Wait for the environment update to finish.");
    }
    if site.setup_status == SetupStatus::Running {
        invalid!(setup => "The setup is already running.");
    }

    let (id, domain) = (site.public_id, site.domain.clone());
    SetUpSite { site }.dispatch().await?;
    AuditLog::user(user, "site.setup", &domain, "queued", None).await?;

    inertia::flash("success", format!("Setting up {domain} again."))?;

    Ok(redirect!(sites::show, id))
}
