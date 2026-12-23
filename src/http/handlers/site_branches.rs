use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::models::{AuditLog, Site, SitePolicy, User};
use crate::services::github::GitHub;

#[laravel::query]
pub struct Candidate {
    #[validate(max_length(200))]
    pub branch: Option<String>,
}

/// The branches of the site's repository, or what a push to one of them would do.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    site: Site,
    github: Inject<GitHub>,
    Query(query): Query<Candidate>,
) -> laravel::Result<Json<Value>> {
    user.authorize(SitePolicy::update, &site).await?;
    Ok(Json(match query.branch {
        None => json!({ "branches": github.branches(site.team_id, &site.repository).await? }),
        Some(branch) => {
            let found = github.build_workflow(site.team_id, &site.repository, &branch).await?;
            json!({
                "workflow": found.workflow, "file": found.workflow_file, "builds_branch": found.builds_branch,
            })
        }
    }))
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewBranch {
    #[validate(required, max_length(200), regex(r"\A[A-Za-z0-9._/-]+\z").message("Enter a branch name, like main."))]
    pub branch: String,
}

/// Only what comes next follows the branch. The live release stays until a build of the new one.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewBranch>,
) -> laravel::Result<Redirect> {
    let site = db::transaction(async |_| {
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        if site.removing() {
            invalid!(branch => "This site is being removed.");
        }
        let old = site.branch.clone();
        if old != input.branch {
            update!(site {
                branch: input.branch.as_str()
            })
            .await?;
            let meta = json!({ "from": old, "to": input.branch });
            AuditLog::for_team(
                &user,
                site.team_id,
                "site.branch",
                &site.domain,
                "succeeded",
                Some(meta),
            )
            .await?;
        }
        Ok(site)
    })
    .await?;
    inertia::flash("success", format!("{} deploys from {} now.", site.name, site.branch))?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}
