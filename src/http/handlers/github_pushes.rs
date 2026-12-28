use laravel::inertia;
use laravel::prelude::*;

use super::github_settings;
use crate::models::{AuditLog, GitHubApp, GitHubAppPolicy, Site, SitePolicy, User};
use crate::services::github::GitHub;

pub async fn show(
    Authenticated(user): Authenticated<User>,
    site: Site,
    github: Inject<GitHub>,
) -> laravel::Result<Json<&'static str>> {
    user.authorize(SitePolicy::view, &site).await?;
    Ok(Json(github.push_status(site.team_id).await?))
}

#[laravel::input]
#[validate(authorize(GitHubAppPolicy::manage))]
pub struct Confirmed {
    app_id: u64,
    #[validate(required, max_length(2048))]
    from: String,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    github: Inject<GitHub>,
    Valid(confirmed): Valid<Confirmed>,
) -> laravel::Result<Redirect> {
    let app = GitHubApp::query()
        .filter(GitHubApp::team_id.eq(user.current_team_id) & GitHubApp::app_id.eq(confirmed.app_id))
        .first_or_fail()
        .await?;
    let moved = github.move_pushes(&app, &confirmed.from).await.is_ok();
    let result = if moved { "succeeded" } else { "failed" };
    AuditLog::user(&user, "github.webhook", &app.name, result, None).await?;
    if moved {
        inertia::flash("success", "GitHub now sends pushes here.")?;
    } else {
        inertia::flash(
            "error",
            "Sokmo could not confirm the change. Check the address on this page before trying again.",
        )?;
    }
    Ok(redirect!(github_settings::show))
}
