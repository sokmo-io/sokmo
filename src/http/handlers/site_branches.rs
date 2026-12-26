use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::actions::server_builds;
use crate::models::{AuditLog, NextPush, Site, SitePolicy, User};
use crate::services::build_file::{Build, build_file};
use crate::services::github::GitHub;
use crate::support::writes::boxed_transaction;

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
            let build_file = (found.workflow == Some(false)).then(|| {
                build_file(&Build {
                    runtime: site.runtime,
                    branch: &branch,
                    program: &site.binary_name,
                    php: site.php_version.as_deref().and_then(|version| version.parse().ok()),
                    go_command: found.go_command.as_deref(),
                    project: found.project.as_ref().filter(|project| project.kind.value.is_some()),
                })
            });
            json!({
                "workflow": found.workflow, "file": found.workflow_file, "builds_branch": found.builds_branch,
                "build_file": build_file.flatten(),
                // Known only when Sokmo read the app, for the file to add.
                "server_build": found.project.is_some().then_some(&found.server_build),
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
    let (site, ended) = boxed_transaction(async || {
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        if site.removing() {
            invalid!(branch => "This site is being removed.");
        }
        let old = site.branch.clone();
        let mut ended = None;
        if old != input.branch {
            update!(site {
                branch: input.branch.as_str(),
                // A push to the old branch that still waits for the server.
                next_push: None::<db::Json<NextPush>>,
                builds_since: laravel::now(),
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
            ended = Box::pin(server_builds::drop_waiting(site.id)).await?;
        }
        Ok((site, ended))
    })
    .await?;
    if let Some(ended) = &ended {
        Box::pin(server_builds::tell(ended)).await;
    }
    inertia::flash("success", format!("{} deploys from {} now.", site.name, site.branch))?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}
