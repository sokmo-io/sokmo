//! Sokmo's GitHub App, through the `sokmo-github` crate.
//!
//! The container holds one [`GitHub`] over `reqwest`. Tests swap in [`GitHub::fake`], which answers
//! from the crate's `FakeHttpClient`, so the code below runs unchanged in tests.

use std::sync::Arc;

use laravel::container::singleton;
use laravel::model::update;
use sokmo_github::{
    AppAuth, AppCredentials, FakeHttpClient, GitHubClient, HttpClient, HttpRequest, HttpResponse, RepoName,
    ReqwestClient, Secret, TokenRequest, TransportError,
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
                "This team has no GitHub App yet. Register one under Settings → GitHub, then push again.",
            ));
        };
        let Some(installation_id) = release.github_installation_id.or(app.installation_id) else {
            return Err(laravel::Error::msg(format!(
                "The GitHub App is not installed on {}. Install it from Settings → GitHub.",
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

        let artifact_id = match (release.github_artifact_id, release.github_run_id) {
            (Some(artifact_id), _) => artifact_id,
            (None, None) => {
                return Err(laravel::Error::msg(format!(
                    "Sokmo has no build for {}. Releases come from GitHub Actions: push the commit to {} and \
                     Sokmo deploys the artifact {} when the workflow succeeds.",
                    release.short_sha(),
                    site.branch,
                    release.artifact_name()
                )));
            }
            (None, Some(run_id)) => {
                let artifact = self
                    .client
                    .find_run_artifact(&token.token, &repo, run_id, &release.artifact_name())
                    .await
                    .map_err(github_error)?;
                update!(release {
                    github_artifact_id: Some(artifact.id),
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

fn github_error(error: sokmo_github::Error) -> laravel::Error {
    laravel::Error::msg(format!("GitHub: {error}"))
}
