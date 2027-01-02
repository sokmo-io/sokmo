use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions;
use crate::models::{AuditLog, DaemonKind, Site, SitePolicy, User};
use crate::services::remote::Remote;

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct RestartSite {
    /// `web` or `worker`. Without one, both restart...
    #[validate(one_of([DaemonKind::Web, DaemonKind::Worker]))]
    pub daemon: Option<DaemonKind>,
}

/// Restarts the app's web server, its worker, or both, so they read a new `.env`...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    remote: Inject<dyn Remote>,
    site: Site,
    Valid(input): Valid<RestartSite>,
) -> laravel::Result<Redirect> {
    let kinds = match input.daemon {
        Some(kind) => vec![kind],
        None => vec![DaemonKind::Web, DaemonKind::Worker],
    };

    let done = match actions::sites::restart_for(&user, &*remote, &site, &kinds).await {
        Ok(done) => done,
        Err(error) if error.is::<actions::deployments::SiteBusy>() => invalid!(daemon => error.to_string()),
        Err(refused) => invalid!(daemon => format!("Couldn't restart it: {refused}")),
    };
    let mut states = Vec::new();
    for (kind, state) in done {
        match state {
            Ok(state) => states.push(format!("{} is {state}", kind.unit_name(&site.slug))),
            Err(error) => {
                AuditLog::user(
                    &user,
                    "daemon.restart",
                    &site.domain,
                    "failed",
                    Some(json!({ "daemon": kind, "reason": error.to_string() })),
                )
                .await?;
                invalid!(daemon => format!("Couldn't restart it: {error}"));
            }
        }
    }

    AuditLog::user(
        &user,
        "daemon.restart",
        &site.domain,
        "succeeded",
        Some(json!({ "daemon": input.daemon })),
    )
    .await?;
    inertia::flash("success", format!("Restarted. {}.", states.join(", ")))?;

    Ok(Redirect::back())
}
