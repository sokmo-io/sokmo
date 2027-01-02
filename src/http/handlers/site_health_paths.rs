use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::sites::health_path_problem;
use crate::models::{AuditLog, Site, SitePolicy, User};
use crate::services::remote::Remote;
use crate::support::writes::boxed_transaction;

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewHealthPath {
    #[validate(
        required,
        max_length(200),
        regex(r"\A/[A-Za-z0-9/_.-]*\z").message("Enter a path that starts with /, like /up.")
    )]
    pub health_path: String,
    /// Save it although the live release does not answer there.
    #[serde(default)]
    pub anyway: bool,
}

/// Tries the path on the live release first: a wrong one marks a healthy site as down within a minute
/// and takes back the next deploy.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    remote: Inject<dyn Remote>,
    Valid(input): Valid<NewHealthPath>,
) -> laravel::Result<Redirect> {
    let path = input.health_path.as_str();
    if let Some(problem) = health_path_problem(path) {
        invalid!(health_path => problem);
    }
    if site.current_release_id.is_some() && path != site.health_path && !input.anyway {
        crate::actions::site_move::check(&site, "health_path").await?;
        match remote.health().check(&format!("https://{}{path}", site.domain)).await {
            Ok(answer) if answer.is_up() => {}
            Ok(answer) => invalid!(unanswered => format!("{path} answered HTTP {}, not 200.", answer.status)),
            Err(_) => invalid!(unanswered => format!("{path} did not answer.")),
        }
    }
    let site = boxed_transaction(async || {
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        crate::actions::site_move::check(&site, "health_path").await?;
        if site.removing() {
            invalid!(health_path => "This site is being removed.");
        }
        let old = site.health_path.clone();
        if old != path {
            update!(site { health_path: path }).await?;
            let meta = json!({ "from": old, "to": path, "unanswered": input.anyway });
            AuditLog::for_team(
                &user,
                site.team_id,
                "site.health_path",
                &site.domain,
                "succeeded",
                Some(meta),
            )
            .await?;
        }
        Ok(site)
    })
    .await?;
    inertia::flash("success", format!("Sokmo checks {path} from now on."))?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}
