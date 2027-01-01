use laravel::prelude::*;
use serde::Serialize;
use sokmo_github::webhook::Conclusion;

use super::site_deployments::target;
use crate::actions::server_builds;
use crate::models::{Site, SitePolicy, User};
use crate::services::github::{self, BUILD_FILE, GitHub, GitHubError, RunBuild};

/// How far a site is on the way to its first build on GitHub.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NoFile,
    /// The name of the build file belongs to a workflow that builds nothing for Sokmo.
    OtherFile,
    /// The branch has the file, and a push to it does not start it.
    OtherBranch,
    NoRun,
    Running,
    Failed,
    /// Cancelled or skipped, or it waits for an approval.
    Stopped,
    /// The run ended well, and GitHub has no build of it, or not any more.
    Empty,
    /// The branch has the commit of the last build no more.
    Gone,
    /// Deploy now would take it.
    Built,
}

#[derive(Serialize)]
pub struct FirstBuild {
    state: State,
    repository: String,
    branch: String,
    /// The workflow's file name.
    file: Option<String>,
    /// The page of its newest run.
    run: Option<String>,
    /// Without a workflow: the one to add.
    build_file: Option<String>,
}

/// Asked when the page opens and when a person asks again.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    site: Site,
    github: Inject<GitHub>,
) -> laravel::Result<Json<Option<FirstBuild>>> {
    user.authorize(SitePolicy::deploy, &site).await?;
    if site.builds_on == crate::models::BuildsOn::Unknown || server_builds::builds_here(&site) {
        return Ok(Json(None));
    }
    // As Deploy now: a build that Sokmo knows counts while the branch has its commit.
    if target(&github, &site).await.map_err(unreadable)?.0.is_some() {
        return Ok(Json(Some(FirstBuild {
            state: State::Built,
            repository: site.repository.clone(),
            branch: site.branch.clone(),
            file: None,
            run: None,
            build_file: None,
        })));
    }
    let github::FirstBuild {
        repository,
        found,
        run,
        build,
    } = github.first_build(&site).await.map_err(unreadable)?;
    let state = match (found.workflow, &run) {
        (None, _) => return Err(laravel::abort(502)),
        // A file for an app that nobody read could not build it.
        (Some(false), _) if found.undecided() => return Err(laravel::abort(502)),
        (Some(false), _) if found.name_taken => State::OtherFile,
        (Some(false), _) => State::NoFile,
        (Some(true), None) => State::NoRun,
        (Some(true), Some(run)) if run.status != "completed" => State::Running,
        (Some(true), Some(run)) => match (run.conclusion, build) {
            (Some(Conclusion::Success), RunBuild::Ready(_)) => State::Built,
            (Some(Conclusion::Success), RunBuild::StartedAgain | RunBuild::NotYet) => State::Running,
            (Some(Conclusion::Success), RunBuild::NotOnBranch) => State::Gone,
            (Some(Conclusion::Success), RunBuild::None) => State::Empty,
            (Some(Conclusion::Failure | Conclusion::TimedOut | Conclusion::StartupFailure), _) => State::Failed,
            _ => State::Stopped,
        },
    };
    let state = match state {
        State::NoRun | State::Failed | State::Stopped | State::Empty | State::Gone
            if found.builds_branch == Some(false) =>
        {
            State::OtherBranch
        }
        state => state,
    };
    Ok(Json(Some(FirstBuild {
        // Starting such a run again would help nobody.
        run: run
            .filter(|_| !matches!(state, State::OtherBranch | State::Gone))
            .map(|run| run.html_url),
        build_file: found.file_to_add(&site, &site.branch),
        file: match state {
            State::OtherFile => Some(BUILD_FILE.to_owned()),
            _ => found.workflow_file,
        },
        state,
        repository,
        branch: site.branch,
    })))
}

/// The page tells a silent GitHub from one that Sokmo may not read.
fn unreadable(error: laravel::Error) -> laravel::Error {
    laravel::abort(if GitHubError::is_temporary(&error) { 502 } else { 409 })
}
