//! Sokmo's GitHub App, through the `sokmo-github` crate.
//!
//! The container holds one [`GitHub`] over `reqwest`. Tests swap in [`GitHub::fake`], which answers
//! from the crate's `FakeHttpClient`, so the code below runs unchanged in tests.

pub mod compare;
mod discovery;
pub use discovery::{Catalog, Detection};

use std::sync::Arc;

use laravel::container::singleton;
use laravel::model::update;
use sokmo_github::{
    AppAuth, AppCredentials, Artifact, FakeHttpClient, GitHubClient, HttpClient, HttpRequest, HttpResponse, RepoName,
    ReqwestClient, RunDetails, Secret, TokenRequest, TransportError, branch_builds, webhook::WorkflowRun,
};

use crate::models::{GitHubApp, Release, Site};

pub enum Transport {
    Live(ReqwestClient),
    Fake(Arc<FakeHttpClient>),
}

impl HttpClient for Transport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        match self {
            Transport::Live(client) => client.send(request).await,
            Transport::Fake(client) => client.send(request).await,
        }
    }
}

/// What the build workflow puts before the commit in the name of its artifact.
const ARTIFACT_PREFIX: &str = "sokmo-";

/// A branch's newest build, from [`GitHub::latest_build`].
pub struct LatestBuild {
    pub message: String,
    pub sha: String,
    pub run_id: u64,
    pub installation_id: u64,
    pub artifact: sokmo_github::Artifact,
}

pub struct GitHub {
    client: GitHubClient<Transport>,
}

#[singleton]
async fn github() -> laravel::Result<GitHub> {
    let client = ReqwestClient::new()?;

    Ok(GitHub {
        client: GitHubClient::new(Transport::Live(client)).with_user_agent("sokmo"),
    })
}

impl GitHub {
    /// A client that answers from `http` and records each request, for tests.
    pub fn fake(http: Arc<FakeHttpClient>) -> Self {
        Self {
            client: GitHubClient::new(Transport::Fake(http)),
        }
    }

    pub async fn owns_installation(app: &GitHubApp, id: u64) -> laravel::Result<bool> {
        use laravel::prelude::*;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(github_error)?;
        let jwt = auth.jwt().map_err(github_error)?;
        let installation: serde_json::Value =
            laravel::http::client::get(format!("https://api.github.com/app/installations/{id}"))
                .header("User-Agent", "sokmo")
                .token(jwt.expose())
                .timeout(10.seconds())
                .await?
                .ensure_successful()?
                .json()?;
        Ok(installation["id"] == id && installation["app_id"] == app.app_id)
    }

    /// Exchanges the manifest flow's code for the new app's credentials.
    pub async fn exchange_manifest_code(&self, code: &str) -> Result<AppCredentials, sokmo_github::Error> {
        self.client.exchange_manifest_code(code).await
    }

    /// The signed download URL of the release's artifact (`sokmo-<sha>`). GitHub's URL expires after
    /// about a minute, so call this right before the download starts. The artifact's id and size are
    /// saved on the release the first time it is found.
    ///
    /// The error is written for the deploy log.
    pub async fn artifact_url(&self, site: &Site, release: &mut Release) -> laravel::Result<Secret> {
        let Some(app) = GitHubApp::query()
            .filter(GitHubApp::team_id.eq(site.team_id))
            .first()
            .await?
        else {
            return Err(laravel::Error::msg(
                "This team has no GitHub App yet. Register one on the GitHub page, then push again.",
            ));
        };
        let Some(installation_id) = release.github_installation_id.or(app.installation_id) else {
            return Err(laravel::Error::msg(format!(
                "The GitHub App is not installed on {}. Install it from the GitHub page.",
                site.repository
            )));
        };
        let repo = RepoName::parse(&site.repository).map_err(github_error)?;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(github_error)?;
        let token = self
            .client
            .installation_token(&auth, installation_id, &TokenRequest::artifacts_for(&repo))
            .await
            .map_err(github_error)?;

        let artifact_id = match (release.build_id.or(release.github_artifact_id), release.github_run_id) {
            (Some(artifact_id), _) => artifact_id,
            (None, None) => {
                let artifact = match self
                    .client
                    .find_repo_artifact(&token.token, &repo, &release.artifact_name())
                    .await
                {
                    Err(sokmo_github::Error::ArtifactNotFound(_)) => {
                        return Err(laravel::Error::msg(format!(
                            "Sokmo has no build for {}. Releases come from GitHub Actions: push the commit to {} \
                             and Sokmo deploys the artifact {} when the workflow succeeds.",
                            release.short_sha(),
                            site.branch,
                            release.artifact_name()
                        )));
                    }
                    result => result.map_err(github_error)?,
                };
                let (run_id, message) = self
                    .trusted_run(&token.token, &repo, &artifact, &release.sha, &site.branch)
                    .await?;
                update!(release {
                    message: if message.is_empty() {
                        release.message.clone()
                    } else {
                        message
                    },
                    github_installation_id: Some(installation_id),
                    github_run_id: Some(run_id),
                    github_artifact_id: Some(artifact.id),
                    artifact_digest: crate::models::artifact_digest(&artifact),
                    artifact_size_bytes: i64::try_from(artifact.size_in_bytes).ok(),
                })
                .await?;
                artifact.id
            }
            (None, Some(run_id)) => {
                let artifact = self
                    .client
                    .find_run_artifact(&token.token, &repo, run_id, &release.artifact_name())
                    .await
                    .map_err(github_error)?;
                update!(release {
                    github_artifact_id: Some(artifact.id),
                    artifact_digest: crate::models::artifact_digest(&artifact),
                    artifact_size_bytes: i64::try_from(artifact.size_in_bytes).ok(),
                })
                .await?;
                artifact.id
            }
        };

        self.client
            .artifact_download_url(&token.token, &repo, artifact_id)
            .await
            .map_err(github_error)
    }

    /// `None`: the team did not install the app.
    pub async fn builds(&self, app: &GitHubApp) -> laravel::Result<Option<Builds<'_>>> {
        let Some(installation_id) = app.installation_id else {
            return Ok(None);
        };
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(github_error)?;
        let token = self
            .client
            .installation_token(&auth, installation_id, &TokenRequest::builds())
            .await
            .map_err(github_error)?;
        Ok(Some(Builds {
            client: &self.client,
            token: token.token,
            installation_id,
        }))
    }

    /// The newest unrecorded successful build of the site's branch: the commit and the artifact Sokmo's build
    /// workflow uploaded for it. `None` when the branch has no unexpired build yet.
    ///
    /// The error is written for a person: no app, the app not installed, or GitHub's answer.
    pub async fn latest_build(&self, site: &Site) -> laravel::Result<Option<LatestBuild>> {
        let Some(app) = GitHubApp::query()
            .filter(GitHubApp::team_id.eq(site.team_id))
            .first()
            .await?
        else {
            return Err(laravel::Error::msg(
                "This team has no GitHub App yet. Register one on the GitHub page first.",
            ));
        };
        let Some(installation_id) = app.installation_id else {
            return Err(laravel::Error::msg(format!(
                "The GitHub App is not installed on {}. Install it from the GitHub page.",
                site.repository
            )));
        };
        let repo = RepoName::parse(&site.repository).map_err(github_error)?;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(github_error)?;
        let token = self
            .client
            .installation_token(&auth, installation_id, &TokenRequest::artifacts_for(&repo))
            .await
            .map_err(github_error)?;

        let builds = self
            .client
            .branch_artifacts(&token.token, &repo, ARTIFACT_PREFIX, &site.branch)
            .await
            .map_err(github_error)?;

        let known = site
            .releases()
            .filter(
                Release::sha.is_in(
                    builds
                        .iter()
                        .filter_map(|a| a.name.strip_prefix(ARTIFACT_PREFIX))
                        .collect::<Vec<_>>(),
                ),
            )
            .get()
            .await?;
        for artifact in builds
            .into_iter()
            .filter(|artifact| {
                !known.iter().any(|release| match release.github_artifact_id {
                    Some(id) => id == artifact.id,
                    None => {
                        release.artifact_name() == artifact.name
                            && release.github_run_id == artifact.workflow_run.as_ref().map(|run| run.id)
                    }
                })
            })
            .take(5)
        {
            let Some(sha) = artifact.name.strip_prefix(ARTIFACT_PREFIX).map(str::to_owned) else {
                continue;
            };
            if let Ok((run_id, message)) = self
                .trusted_run(&token.token, &repo, &artifact, &sha, &site.branch)
                .await
            {
                return Ok(Some(LatestBuild {
                    message,
                    sha,
                    run_id,
                    installation_id,
                    artifact,
                }));
            }
        }

        Ok(None)
    }

    /// Checks that `artifact` is a build a webhook would deploy for this site: its run finished with `success`, a
    /// `push` or `workflow_dispatch` started it, it built this repository rather than a fork, and it built
    /// `sha` on `branch`. Returns the run ID and commit message.
    ///
    /// The error is written for the deploy log.
    async fn trusted_run(
        &self,
        token: &Secret,
        repo: &RepoName,
        artifact: &sokmo_github::Artifact,
        sha: &str,
        branch: &str,
    ) -> laravel::Result<(u64, String)> {
        let untrusted = |why: &str| {
            Err(laravel::Error::msg(format!(
                "Sokmo will not deploy the artifact {}: {why}",
                artifact.name
            )))
        };
        let Some(listed) = &artifact.workflow_run else {
            return untrusted("GitHub does not say which workflow run uploaded it.");
        };
        let details = self
            .client
            .get_workflow_run(token, repo, listed.id)
            .await
            .map_err(github_error)?;
        let run = &details.run;
        if let Some(why) = distrust(&details, sha, branch) {
            return untrusted(&why);
        }

        Ok((
            run.id,
            run.head_commit.as_ref().map(|c| c.message.clone()).unwrap_or_default(),
        ))
    }

    /// Older webhook records used a workflow title when the event omitted head_commit.
    pub async fn commit_message(&self, site: &Site, release: &Release) -> String {
        let message = release.message.trim();
        let title = message
            .rsplit_once(" #")
            .and_then(|(_, tail)| tail.split_once(" on "))
            .is_some_and(|(number, _)| number.parse::<u64>().is_ok());
        if !title && !message.is_empty() {
            return message.to_owned();
        }
        self.run_message(site, release).await.unwrap_or_default()
    }

    async fn run_message(&self, site: &Site, release: &Release) -> Option<String> {
        let run_id = release.github_run_id?;
        let app = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id))
            .await
            .ok()??;
        let repo = RepoName::parse(&site.repository).ok()?;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).ok()?;
        let token = self
            .client
            .installation_token(&auth, app.installation_id?, &TokenRequest::artifacts_for(&repo))
            .await
            .ok()?;
        let details = self.client.get_workflow_run(&token.token, &repo, run_id).await.ok()?;
        if details.run.head_sha != release.sha {
            return None;
        }
        Some(details.run.head_commit?.message)
    }

    /// Whether the workflow run uploaded the release's artifact. A successful run of another
    /// workflow in the repository has none, and is not a build to deploy.
    pub async fn run_has_artifact(
        &self,
        app: &GitHubApp,
        installation_id: u64,
        repository: &str,
        run_id: u64,
        name: &str,
    ) -> Result<Option<sokmo_github::Artifact>, sokmo_github::Error> {
        let repo = RepoName::parse(repository)?;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str()))?;
        let token = self
            .client
            .installation_token(&auth, installation_id, &TokenRequest::artifacts_for(&repo))
            .await?;

        match self.client.find_run_artifact(&token.token, &repo, run_id, name).await {
            Ok(artifact) => Ok(Some(artifact)),
            Err(sokmo_github::Error::ArtifactNotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Why a site of `branch` must not deploy the run as a build of `sha`.
fn distrust(details: &RunDetails, sha: &str, branch: &str) -> Option<String> {
    let run = &details.run;
    if !run.is_deployable(details.repository.id) {
        return Some(
            "its run did not finish with success from a push or a manual run on this repository (a pull request or a fork cannot deploy).".into(),
        );
    }
    if run.head_sha != sha {
        return Some(format!("its run built {}, not {sha}.", run.head_sha));
    }
    (run.head_branch.as_deref() != Some(branch)).then(|| {
        format!(
            "its run built the branch {}, not the site's branch {branch}.",
            run.head_branch.as_deref().unwrap_or("(none)")
        )
    })
}

/// Reads the builds of all repositories of a team, with one token.
pub struct Builds<'a> {
    client: &'a GitHubClient<Transport>,
    token: Secret,
    pub installation_id: u64,
}

/// What stands behind an artifact.
pub enum Found {
    Run(Box<WorkflowRun>),
    NotFinished,
    /// It failed, or a pull request or a fork made it. No site deploys such a run.
    NotForSites,
}

impl Builds<'_> {
    /// The newest artifacts of a repository. `None`: the app may not see it, or it is gone.
    pub async fn artifacts(&self, repository: &str) -> laravel::Result<Option<Vec<Artifact>>> {
        let repo = RepoName::parse(repository).map_err(github_error)?;
        match self.client.list_repo_artifacts(&self.token, &repo, None).await {
            Err(sokmo_github::Error::Api { status: 404, .. }) => Ok(None),
            artifacts => artifacts.map(Some).map_err(github_error),
        }
    }

    /// The builds of a branch among them, newest first.
    pub fn of_branch(&self, artifacts: &[Artifact], branch: &str) -> Vec<Artifact> {
        branch_builds(artifacts, ARTIFACT_PREFIX, branch)
    }

    pub async fn run(&self, repository: &str, artifact: &Artifact, branch: &str) -> laravel::Result<Found> {
        let (Some(run), Some(sha)) = (&artifact.workflow_run, artifact.name.strip_prefix(ARTIFACT_PREFIX)) else {
            return Ok(Found::NotForSites);
        };
        let repo = RepoName::parse(repository).map_err(github_error)?;
        let details = self
            .client
            .get_workflow_run(&self.token, &repo, run.id)
            .await
            .map_err(github_error)?;
        let unfinished = details.run.status != "completed";
        Ok(if unfinished && details.run.is_trusted(details.repository.id) {
            Found::NotFinished
        } else if distrust(&details, sha, branch).is_some() {
            Found::NotForSites
        } else {
            Found::Run(Box::new(details.run))
        })
    }
}

fn github_error(error: sokmo_github::Error) -> laravel::Error {
    laravel::Error::msg(format!("GitHub: {error}"))
}
