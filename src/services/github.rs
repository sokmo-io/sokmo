//! Sokmo's GitHub App, through the `sokmo-github` crate.
//!
//! The container holds one [`GitHub`] over `reqwest`. Tests swap in [`GitHub::fake`], which answers
//! from the crate's `FakeHttpClient`, so the code below runs unchanged in tests.

pub mod clock;
mod code;
pub use code::CodeToBuild;
pub mod compare;
mod connection;
pub use connection::Connection;
mod discovery;
pub use discovery::{BUILD_FILE, Catalog, Detection, FirstBuild};
mod on_a_server;
pub use on_a_server::{ForAServer, ONLY_THE_TOP, ServerBuild};
mod repositories;
pub use repositories::{Repository, RepositoryLost};

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;

use laravel::container::singleton;
use laravel::model::update;
use laravel::time::Timestamp;
use sokmo_github::{
    AppAuth, AppCredentials, Artifact, FakeHttpClient, GitHubClient, HttpClient, HttpRequest, HttpResponse, RepoName,
    ReqwestClient, RunDetails, Secret, TokenRequest, TransportError, webhook::WorkflowRun,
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

/// Nobody can say what is on GitHub: the team has no app there, or took it away.
#[derive(Debug, thiserror::Error)]
#[error("The GitHub App is not connected, so Sokmo cannot check the branch. Connect it on the GitHub page.")]
pub struct NotConnected;

/// What the build workflow puts before the commit in the name of its artifact.
const ARTIFACT_PREFIX: &str = "sokmo-";
/// Runs that Deploy now looks into, one question each. Other workflows of a push count too, and a push rarely
/// starts more than a handful.
const RUNS_FOR_A_PERSON: usize = 20;
/// Each of the five questions may take 30 seconds. Below the two minutes of the job, which then asks again later.
const TIME_FOR_A_BUILD: Duration = Duration::from_secs(90);
/// Pages of 100 runs that a check reads for a branch and an event: 300 in a week.
const RUN_PAGES: usize = 3;

/// A branch's newest build, from [`GitHub::latest_build`].
pub struct LatestBuild {
    pub message: String,
    pub sha: String,
    pub run_id: u64,
    pub run_attempt: u64,
    /// When this attempt began, if GitHub said it.
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub installation_id: u64,
    pub artifact: sokmo_github::Artifact,
}

pub struct GitHub {
    client: GitHubClient<Transport>,
    /// For all questions about one build together.
    answers_within: Duration,
}

#[singleton]
async fn github() -> laravel::Result<GitHub> {
    let client = ReqwestClient::new()?;

    Ok(GitHub {
        client: GitHubClient::new(Transport::Live(client)).with_user_agent("sokmo"),
        answers_within: TIME_FOR_A_BUILD,
    })
}

impl GitHub {
    /// A client that answers from `http` and records each request, for tests.
    pub fn fake(http: Arc<FakeHttpClient>) -> Self {
        Self {
            client: GitHubClient::new(Transport::Fake(http)),
            answers_within: TIME_FOR_A_BUILD,
        }
    }

    pub fn answering_within(self, answers_within: Duration) -> Self {
        Self { answers_within, ..self }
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
        // Only a build that is still to be found has to be compared with the branch.
        let found = release
            .build_id
            .or(release.github_artifact_id)
            .or(release.github_run_id);
        let scope = if found.is_some() {
            TokenRequest::artifacts()
        } else {
            TokenRequest::builds()
        };
        let (token, repository) = self.open(&app, installation_id, site, scope).await?;
        let repo = repository.name;

        let artifact_id = match (release.build_id.or(release.github_artifact_id), release.github_run_id) {
            (Some(artifact_id), _) => artifact_id,
            (None, None) => {
                let artifact = match self
                    .client
                    .find_repo_artifact(&token, &repo, &release.artifact_name())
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
                    .trusted_run(&token, &repo, &artifact, &release.sha, &site.branch)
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
                    .find_run_artifact(&token, &repo, run_id, &release.artifact_name())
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
            .artifact_download_url(&token, &repo, artifact_id)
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
            .map_err(github_error)?
            .token;
        let repositories = self.client.repositories(&token).await.map_err(github_error)?;
        Ok(Some(Builds {
            client: &self.client,
            token,
            installation_id,
            repositories: repositories.iter().filter_map(Repository::listed).collect(),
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
        let (token, repository) = self.open(&app, installation_id, site, TokenRequest::builds()).await?;
        let found = self
            .client
            .successful_runs(&token, &repository.name, &site.branch, None, 1)
            .await
            .map_err(github_error)?;

        let ids: Vec<_> = found.runs.iter().map(|details| details.run.id).collect();
        let known = site.releases().filter(Release::github_run_id.is_in(ids)).get().await?;
        // Only a run that somebody started again can have another build than the one that is known.
        let mut new = found.runs.into_iter().map(|details| details.run).filter(|run| {
            run.run_attempt.is_some_and(|attempt| attempt > 1)
                || !known.iter().any(|release| release.github_run_id == Some(run.id))
        });
        let mut looked = Vec::new();
        for run in new.by_ref().take(RUNS_FOR_A_PERSON) {
            looked.push(run.id);
            let build = self.new_build(&token, &repository.name, installation_id, site, run, &known);
            if let Some(build) = build.await? {
                return Ok(Some(build));
            }
        }
        // The runs of many other workflows can stand before the build. The step for the first deploy finds it there, so
        // Deploy now has to find it too.
        if !found.more && new.next().is_none() {
            return Ok(None);
        }
        let run = self.newest_build_run(&token, &repository.name, &site.branch).await?;
        let Some(run) = run.filter(|run| !looked.contains(&run.id)) else {
            return Ok(None);
        };
        let known = site.releases().filter(Release::github_run_id.eq(run.id)).get().await?;
        self.new_build(&token, &repository.name, installation_id, site, run, &known)
            .await
    }

    /// The build of a run that ended well. `None` when the site has it already or its commit is not on the branch.
    async fn new_build(
        &self,
        token: &Secret,
        repo: &RepoName,
        installation_id: u64,
        site: &Site,
        run: WorkflowRun,
        known: &[Release],
    ) -> laravel::Result<Option<LatestBuild>> {
        let sha = run.head_sha.to_lowercase();
        let attempt = run.run_attempt.unwrap_or(1);
        let RunBuild::Ready(artifact) = build_of(&self.client, token, repo, run.id, attempt, &sha).await? else {
            return Ok(None);
        };
        let deployed = known.iter().any(|release| {
            release.github_run_id == Some(run.id) && release.github_artifact_id.is_none_or(|id| id == artifact.id)
        });
        if deployed
            || !self
                .client
                .has_commit(token, repo, &site.branch, &sha)
                .await
                .map_err(github_error)?
        {
            return Ok(None);
        }
        let time = |at: &Option<String>| at.as_deref().and_then(|at| at.parse().ok());
        Ok(Some(LatestBuild {
            started_at: time(&run.run_started_at),
            finished_at: time(&run.updated_at).or_else(|| time(&artifact.created_at)),
            message: run.head_commit.map(|commit| commit.message).unwrap_or_default(),
            sha,
            run_id: run.id,
            run_attempt: attempt,
            installation_id,
            artifact: *artifact,
        }))
    }

    /// Whether the site's branch has the commit now. Fails with [`NotConnected`] when there is nobody to ask.
    pub async fn on_branch(&self, site: &Site, sha: &str) -> laravel::Result<bool> {
        let app = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await?;
        let Some((app, installation_id)) = app.and_then(|app| app.installation_id.map(|id| (app, id))) else {
            return Err(NotConnected.into());
        };
        let (token, repository) = self.open(&app, installation_id, site, TokenRequest::builds()).await?;
        self.client
            .has_commit(&token, &repository.name, &site.branch, sha)
            .await
            .map_err(github_error)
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
        if !self
            .client
            .has_commit(token, repo, branch, sha)
            .await
            .map_err(github_error)?
        {
            return untrusted(&format!("its commit is not on the branch {branch}."));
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
        let (token, repository) = self
            .open(&app, app.installation_id?, site, TokenRequest::artifacts())
            .await
            .ok()?;
        let details = self
            .client
            .get_workflow_run(&token, &repository.name, run_id)
            .await
            .ok()?;
        if details.run.head_sha != release.sha {
            return None;
        }
        Some(details.run.head_commit?.message)
    }

    /// The build of a workflow run, if the site may deploy it: the run uploaded `sokmo-<sha>`, which a run of
    /// another workflow did not, and the site's branch has that commit.
    pub async fn build_of_run(
        &self,
        app: &GitHubApp,
        installation_id: u64,
        site: &Site,
        run: (u64, u64),
        sha: &str,
    ) -> laravel::Result<RunBuild> {
        let asked = self.ask_for_build(app, installation_id, site, run, sha);
        tokio::time::timeout(self.answers_within, asked)
            .await
            .unwrap_or_else(|_| Err(too_slow()))
    }

    async fn ask_for_build(
        &self,
        app: &GitHubApp,
        installation_id: u64,
        site: &Site,
        run: (u64, u64),
        sha: &str,
    ) -> laravel::Result<RunBuild> {
        let (token, repository) = self.open(app, installation_id, site, TokenRequest::builds()).await?;
        self.build_on_branch(&token, &repository.name, &site.branch, run, sha)
            .await
    }

    async fn build_on_branch(
        &self,
        token: &Secret,
        repo: &RepoName,
        branch: &str,
        (run_id, attempt): (u64, u64),
        sha: &str,
    ) -> laravel::Result<RunBuild> {
        let build = build_of(&self.client, token, repo, run_id, attempt, sha).await?;
        if !matches!(build, RunBuild::Ready(_)) {
            return Ok(build);
        }
        let on_branch = self
            .client
            .has_commit(token, repo, branch, sha)
            .await
            .map_err(github_error)?;
        Ok(if on_branch { build } else { RunBuild::NotOnBranch })
    }
}

pub enum RunBuild {
    Ready(Box<Artifact>),
    /// Such as the build of a tag with the name of the branch, or of a commit that a forced push took away.
    NotOnBranch,
    /// The run has a newer attempt, and its artifact can be of that one. How it ends is the answer to wait for.
    StartedAgain,
    /// GitHub still answers about an earlier attempt, or that this one runs. It knows the end soon.
    NotYet,
    /// The run is no build, or GitHub has deleted what it made.
    None,
}

/// What this attempt of a run uploaded. GitHub lists the artifacts of all attempts together, so the run is read
/// after them: while this attempt is the last one and ended well, no other can have uploaded one.
async fn build_of(
    client: &GitHubClient<Transport>,
    token: &Secret,
    repo: &RepoName,
    run_id: u64,
    attempt: u64,
    sha: &str,
) -> laravel::Result<RunBuild> {
    let name = format!("{ARTIFACT_PREFIX}{sha}");
    let artifact = match client.find_run_artifact(token, repo, run_id, &name).await {
        Err(
            sokmo_github::Error::ArtifactNotFound(_)
            | sokmo_github::Error::ArtifactExpired(_)
            // The repository has no such run.
            | sokmo_github::Error::Api { status: 404, .. },
        ) => return Ok(RunBuild::None),
        artifact => artifact.map_err(github_error)?,
    };
    let now = client
        .get_workflow_run(token, repo, run_id)
        .await
        .map_err(github_error)?;
    Ok(match now.run.run_attempt.unwrap_or(attempt).cmp(&attempt) {
        Ordering::Greater => RunBuild::StartedAgain,
        Ordering::Less => RunBuild::NotYet,
        Ordering::Equal if now.run.status != "completed" => RunBuild::NotYet,
        Ordering::Equal if now.run.is_deployable(now.repository.id) => RunBuild::Ready(Box::new(artifact)),
        Ordering::Equal => RunBuild::None,
    })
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
    repositories: Vec<Repository>,
}

impl Builds<'_> {
    /// The site's repository. `None`: the app may not see it, or it is gone.
    pub async fn repository_of(&self, site: &Site) -> laravel::Result<Option<Repository>> {
        let Some(found) = repositories::of_site(site, &self.repositories) else {
            if site.repository_id.is_some() {
                repositories::lose(site).await?;
            }
            return Ok(None);
        };
        if found.remember(site).await? {
            return Ok(Some(found.clone()));
        }
        let now = Site::find(site.id).await?;
        Ok(now.and_then(|now| repositories::of_site(&now, &self.repositories).cloned()))
    }

    /// The runs since then that may have built the branch, the last finished one first.
    pub async fn runs(
        &self,
        repository: &Repository,
        branch: &str,
        since: Timestamp,
    ) -> laravel::Result<Vec<WorkflowRun>> {
        let found = self
            .client
            .successful_runs(
                &self.token,
                &repository.name,
                branch,
                Some(&since.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()),
                RUN_PAGES,
            )
            .await
            .map_err(github_error)?;
        if found.more {
            tracing::warn!(repository = %repository.name, branch, "GitHub has more runs of this branch than Sokmo reads");
        }
        let own = found
            .runs
            .into_iter()
            .filter(|details| details.repository.id == repository.id);
        Ok(own.map(|details| details.run).collect())
    }

    /// What the run uploaded. The branch is another question: [`Self::on_branch`].
    pub async fn artifact(&self, repository: &Repository, run: &WorkflowRun) -> laravel::Result<RunBuild> {
        let (sha, attempt) = (run.head_sha.to_lowercase(), run.run_attempt.unwrap_or(1));
        build_of(self.client, &self.token, &repository.name, run.id, attempt, &sha).await
    }

    pub async fn on_branch(&self, repository: &Repository, branch: &str, sha: &str) -> laravel::Result<bool> {
        self.client
            .has_commit(&self.token, &repository.name, branch, sha)
            .await
            .map_err(github_error)
    }
}

/// GitHub's error with its cause, so that a job can see whether another try is worth it.
#[derive(Debug, thiserror::Error)]
#[error("GitHub: {0}")]
pub struct GitHubError(#[from] sokmo_github::Error);

impl GitHubError {
    pub fn is_temporary(error: &laravel::Error) -> bool {
        error
            .downcast_ref::<Self>()
            .is_some_and(|Self(error)| error.is_temporary())
    }
}

fn github_error(error: sokmo_github::Error) -> laravel::Error {
    GitHubError(error).into()
}

fn too_slow() -> laravel::Error {
    github_error(TransportError("GitHub took too long to answer".to_owned()).into())
}
