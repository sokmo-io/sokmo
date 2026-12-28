//! GitHub REST calls: manifest code exchange, installation tokens and Actions artifacts.

mod discovery;
pub use discovery::{AccessibleRepository, ContentEntry, GitObject, Head, MOST_TEXT, TreeEntry};

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::error::Error;
use crate::http::{HttpClient, HttpRequest, HttpResponse, MOST_ANSWER, Method};
use crate::jwt::AppAuth;
use crate::manifest::AppCredentials;
use crate::secret::Secret;

/// The REST API base URL.
pub const API_BASE: &str = "https://api.github.com";
/// The REST API version sent in `X-GitHub-Api-Version`.
pub const API_VERSION: &str = "2026-03-10";
/// The media type sent in `Accept`.
pub const ACCEPT: &str = "application/vnd.github+json";

const PER_PAGE: usize = 100;
const MAX_PAGES: u32 = 10;
const MAX_ERROR_MESSAGE: usize = 200;

/// A validated `owner/name` repository, safe to put in a URL path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoName {
    owner: String,
    name: String,
}

impl RepoName {
    /// Parses `owner/name`, as stored in `sites.repository` and sent in `repository.full_name`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidRepository`] unless both parts are 1 to 100 characters of letters, digits, `-`, `_`
    /// or `.`, and neither is `.` or `..`.
    pub fn parse(full_name: &str) -> Result<Self, Error> {
        let invalid = || Error::InvalidRepository(full_name.to_owned());
        let (owner, name) = full_name.split_once('/').ok_or_else(invalid)?;
        if !is_valid_part(owner) || !is_valid_part(name) {
            return Err(invalid());
        }

        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    /// The owner login.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The repository name without the owner.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for RepoName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// The manifest flow's code: GitHub issues a short hex token. Anything else is refused before it becomes a path
/// segment.
fn is_valid_manifest_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 100
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn is_valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 100
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// What an installation token may access. The default is everything the installation allows.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct TokenRequest {
    /// Repository names (without the owner) the token is limited to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<String>,
    /// IDs of the repositories the token is limited to. They stay when a repository is renamed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repository_ids: Vec<u64>,
    /// Permission name to level, at most what the app was granted.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub permissions: BTreeMap<String, String>,
}

impl TokenRequest {
    /// A token to look for builds: it reads Actions, and contents to know which commits a branch has.
    pub fn builds() -> Self {
        Self::reads(&["actions", "contents"])
    }

    /// A token that only reads Actions artifacts: the least a download needs.
    pub fn artifacts() -> Self {
        Self::reads(&["actions"])
    }

    fn reads(permissions: &[&str]) -> Self {
        Self {
            permissions: permissions
                .iter()
                .map(|name| ((*name).to_owned(), "read".to_owned()))
                .collect(),
            ..Self::default()
        }
    }

    /// The same for one repository, by its short name. The owner is not part of the question: compare
    /// [`InstallationToken::repositories`].
    #[must_use]
    pub fn of_name(mut self, repo: &RepoName) -> Self {
        self.repositories = vec![repo.name().to_owned()];
        self
    }

    /// The same for one repository, whatever its name is now.
    #[must_use]
    pub fn of_id(mut self, id: u64) -> Self {
        self.repository_ids = vec![id];
        self
    }
}

/// An installation access token. It expires one hour after creation; create one per deploy instead of storing it.
#[derive(Debug, Clone, Deserialize)]
pub struct InstallationToken {
    /// The token, sent as `Authorization: Bearer`.
    pub token: Secret,
    /// When it expires (ISO 8601).
    pub expires_at: String,
    /// `all` or `selected`.
    #[serde(default)]
    pub repository_selection: Option<String>,
    /// The repositories it reads, when the request named some.
    #[serde(default)]
    pub repositories: Vec<crate::webhook::InstallationRepository>,
}

/// The workflow run an artifact came from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ArtifactRun {
    /// The run ID.
    pub id: u64,
    /// The branch the run built.
    #[serde(default)]
    pub head_branch: Option<String>,
    /// The commit the run built.
    #[serde(default)]
    pub head_sha: Option<String>,
    /// The repository that has the run.
    #[serde(default)]
    pub repository_id: Option<u64>,
    /// The repository whose code it built: another one for a pull request from a fork.
    #[serde(default)]
    pub head_repository_id: Option<u64>,
}

impl ArtifactRun {
    fn is_of_fork(&self) -> bool {
        self.head_repository_id != self.repository_id
    }
}

/// An Actions artifact.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Artifact {
    /// The artifact ID.
    pub id: u64,
    /// The name the workflow gave it in `actions/upload-artifact`.
    pub name: String,
    /// The zip size in bytes; becomes `releases.artifact_size_bytes`.
    pub size_in_bytes: u64,
    /// Whether GitHub has deleted its contents.
    pub expired: bool,
    /// The REST URL that redirects to the zip.
    pub archive_download_url: String,
    /// When it was created.
    #[serde(default)]
    pub created_at: Option<String>,
    /// When it expires.
    #[serde(default)]
    pub expires_at: Option<String>,
    /// The run that uploaded it.
    #[serde(default)]
    pub workflow_run: Option<ArtifactRun>,
    /// `sha256:<hex>` of the zip, when GitHub recorded one (artifacts uploaded with `upload-artifact` v4 and
    /// later). The deploy checks the download against it.
    #[serde(default)]
    pub digest: Option<String>,
}

/// A workflow run as `GET /repos/{owner}/{repo}/actions/runs/{run_id}` returns it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RunDetails {
    /// The run itself, in the same shape a `workflow_run` webhook carries.
    #[serde(flatten)]
    pub run: crate::webhook::WorkflowRun,
    /// The repository the run belongs to.
    pub repository: crate::webhook::Repository,
}

#[derive(Deserialize)]
struct RunPage {
    total_count: usize,
    workflow_runs: Vec<RunDetails>,
}

/// Runs of a branch, from [`GitHubClient::successful_runs`].
#[derive(Debug)]
pub struct BranchRuns {
    /// The runs that may deploy, the last finished one first.
    pub runs: Vec<RunDetails>,
    /// Whether GitHub has more than were read.
    pub more: bool,
}

#[derive(Deserialize)]
struct ArtifactPage {
    total_count: usize,
    artifacts: Vec<Artifact>,
}

#[derive(Deserialize)]
struct ApiMessage {
    message: Option<String>,
}

/// GitHub REST client over an [`HttpClient`].
#[derive(Debug, Clone)]
pub struct GitHubClient<C> {
    http: C,
    api_base: String,
    user_agent: String,
}

impl<C: HttpClient> GitHubClient<C> {
    /// A client for `api.github.com`.
    pub fn new(http: C) -> Self {
        Self {
            http,
            api_base: API_BASE.to_owned(),
            user_agent: "sokmo".to_owned(),
        }
    }

    /// Points the client at another base URL (GitHub Enterprise Server, or a test server).
    #[must_use]
    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        self.api_base = api_base.into().trim_end_matches('/').to_owned();
        self
    }

    /// Sets the `User-Agent` header, which GitHub requires. The default is `sokmo`.
    #[must_use]
    pub fn with_user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = user_agent.into();
        self
    }

    /// The underlying HTTP client.
    pub fn http(&self) -> &C {
        &self.http
    }

    /// Exchanges the manifest flow's temporary `code` for the new app's credentials
    /// (`POST /app-manifests/{code}/conversions`). The code works once and expires after one hour.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidManifestCode`] before sending anything when `code` is not 1 to 100 letters, digits,
    /// `-` or `_` (it comes from the redirect's query string), [`Error::Api`] on a non-`201` answer,
    /// [`Error::Decode`] on an unexpected body, or [`Error::Transport`].
    pub async fn exchange_manifest_code(&self, code: &str) -> Result<AppCredentials, Error> {
        if !is_valid_manifest_code(code) {
            return Err(Error::InvalidManifestCode);
        }
        let url = self.url(&["app-manifests", code, "conversions"], &[])?;
        let mut request = self.request(Method::Post, url, None);
        request.url_is_secret = true;

        let response = self.http.send(request).await?;
        decode(&expect_status(response, 201)?)
    }

    /// Where GitHub sends this app's events, without a usual port and with the host in lower case.
    ///
    /// # Errors
    ///
    /// Fails if GitHub cannot be reached or does not return a usable webhook URL.
    pub async fn webhook_url(&self, app: &AppAuth) -> Result<String, Error> {
        let url = self.url(&["app", "hook", "config"], &[])?;
        let request = self.request(Method::Get, url, Some(app.jwt()?));
        Ok(parse_webhook(&webhook_address(self.http.send(request).await?)?)?.into())
    }

    /// Move deliveries and their signing secret together, checking the receiver's certificate.
    ///
    /// # Errors
    ///
    /// Fails if the request fails or GitHub does not confirm the new address.
    pub async fn update_webhook(&self, app: &AppAuth, address: &str, secret: &Secret) -> Result<(), Error> {
        let url = self.url(&["app", "hook", "config"], &[])?;
        let here = parse_webhook(address)?;
        if here.scheme() != "https" {
            return Err(Error::WebhookAddress);
        }
        let mut request = self.request(Method::Patch, url, Some(app.jwt()?));
        request.headers.push(("content-type", "application/json".to_owned()));
        request.body = Some(
            serde_json::to_vec(&serde_json::json!({
                "url": address, "secret": secret.expose(), "content_type": "json", "insecure_ssl": "0"
            }))
            .map_err(Error::Encode)?,
        );
        if parse_webhook(&webhook_address(self.http.send(request).await?)?)? != here {
            return Err(Error::WebhookAddress);
        }
        Ok(())
    }

    /// Creates an installation access token (`POST /app/installations/{installation_id}/access_tokens`), signing a
    /// fresh app JWT for the call.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`] on a non-`201` answer (for example `404` when the app was uninstalled),
    /// [`Error::Decode`], [`Error::Jwt`] or [`Error::Transport`].
    pub async fn installation_token(
        &self,
        app: &AppAuth,
        installation_id: u64,
        scope: &TokenRequest,
    ) -> Result<InstallationToken, Error> {
        let jwt = app.jwt()?;
        let id = installation_id.to_string();
        let url = self.url(&["app", "installations", &id, "access_tokens"], &[])?;
        let body = serde_json::to_vec(scope).map_err(Error::Encode)?;

        let mut request = self.request(Method::Post, url, Some(jwt));
        request.headers.push(("content-type", "application/json".to_owned()));
        request.body = Some(body);

        let response = self.http.send(request).await?;
        decode(&expect_status(response, 201)?)
    }

    /// Lists a workflow run's artifacts (`GET /repos/{owner}/{repo}/actions/runs/{run_id}/artifacts`), following
    /// pages. `name` filters on GitHub's side.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`], [`Error::Decode`] or [`Error::Transport`].
    pub async fn list_run_artifacts(
        &self,
        token: &Secret,
        repo: &RepoName,
        run_id: u64,
        name: Option<&str>,
    ) -> Result<Vec<Artifact>, Error> {
        let run = run_id.to_string();
        let per_page = PER_PAGE.to_string();
        let mut artifacts = Vec::new();

        for page in 1..=MAX_PAGES {
            let page = page.to_string();
            let mut query = vec![("per_page", per_page.as_str()), ("page", page.as_str())];
            if let Some(name) = name {
                query.push(("name", name));
            }
            let url = self.url(
                &["repos", repo.owner(), repo.name(), "actions", "runs", &run, "artifacts"],
                &query,
            )?;

            let response = self
                .http
                .send(self.request(Method::Get, url, Some(token.clone())))
                .await?;
            let batch: ArtifactPage = decode(&expect_status(response, 200)?)?;
            let last = batch.artifacts.len() < PER_PAGE;
            artifacts.extend(batch.artifacts);

            if last || artifacts.len() >= batch.total_count {
                break;
            }
        }

        Ok(artifacts)
    }

    /// Finds the artifact named `name` in a workflow run, such as the one named for a site.
    ///
    /// When several match (a re-run uploads again), the newest unexpired one wins.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ArtifactNotFound`], [`Error::ArtifactExpired`] when every match has expired, or the errors
    /// of [`GitHubClient::list_run_artifacts`].
    pub async fn find_run_artifact(
        &self,
        token: &Secret,
        repo: &RepoName,
        run_id: u64,
        name: &str,
    ) -> Result<Artifact, Error> {
        let artifacts = self.list_run_artifacts(token, repo, run_id, Some(name)).await?;
        pick_artifact(artifacts, name)
    }

    /// Lists the repository's newest artifacts (`GET /repos/{owner}/{repo}/actions/artifacts`), one page of
    /// up to 100, newest first. `name` filters on GitHub's side.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`], [`Error::Decode`] or [`Error::Transport`].
    pub async fn list_repo_artifacts(
        &self,
        token: &Secret,
        repo: &RepoName,
        name: Option<&str>,
    ) -> Result<Vec<Artifact>, Error> {
        let per_page = PER_PAGE.to_string();
        let mut query = vec![("per_page", per_page.as_str())];
        if let Some(name) = name {
            query.push(("name", name));
        }
        let url = self.url(&["repos", repo.owner(), repo.name(), "actions", "artifacts"], &query)?;

        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        let page: ArtifactPage = decode(&expect_status(response, 200)?)?;

        Ok(page.artifacts)
    }

    /// Finds the artifact named `name` anywhere in the repository, for a release whose workflow run
    /// Sokmo never saw. When several match, the newest unexpired one wins.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ArtifactNotFound`], [`Error::ArtifactExpired`], or the errors of
    /// [`GitHubClient::list_repo_artifacts`].
    pub async fn find_repo_artifact(&self, token: &Secret, repo: &RepoName, name: &str) -> Result<Artifact, Error> {
        let mut artifacts = self.list_repo_artifacts(token, repo, Some(name)).await?;
        artifacts.retain(|artifact| !artifact.workflow_run.as_ref().is_some_and(ArtifactRun::is_of_fork));
        pick_artifact(artifacts, name)
    }

    /// The runs that finished with success on what GitHub calls `branch` and that a push or a person started
    /// (`GET /repos/{owner}/{repo}/actions/runs`), up to `pages` of 100 for each of the two events. GitHub
    /// leaves out all others, so no number of pull requests can hide one. With `since` (ISO 8601) only runs
    /// that were created after it.
    ///
    /// A tag can have the name of the branch: ask [`GitHubClient::has_commit`] too.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`], [`Error::Decode`] or [`Error::Transport`].
    pub async fn successful_runs(
        &self,
        token: &Secret,
        repo: &RepoName,
        branch: &str,
        since: Option<&str>,
        pages: usize,
    ) -> Result<BranchRuns, Error> {
        let created = since.map(|since| format!(">={since}"));
        let per_page = PER_PAGE.to_string();
        let mut found = BranchRuns {
            runs: Vec::new(),
            more: false,
        };
        for event in crate::webhook::DEPLOYABLE_RUN_EVENTS {
            let mut read = 0;
            for page in 1..=pages {
                let number = page.to_string();
                let mut query = vec![
                    ("branch", branch),
                    ("event", event),
                    ("status", "success"),
                    ("per_page", &per_page),
                    ("page", &number),
                ];
                if let Some(created) = &created {
                    query.push(("created", created));
                }
                let url = self.url(&["repos", repo.owner(), repo.name(), "actions", "runs"], &query)?;
                let response = self
                    .http
                    .send(self.request(Method::Get, url, Some(token.clone())))
                    .await?;
                let batch: RunPage = decode(&expect_status(response, 200)?)?;
                let last = batch.workflow_runs.len() < PER_PAGE;
                read += batch.workflow_runs.len();
                found.runs.extend(batch.workflow_runs);
                if last || read >= batch.total_count {
                    break;
                }
                found.more |= page == pages;
            }
        }
        found.runs.retain(|details| {
            details.run.is_deployable(details.repository.id) && details.run.head_branch.as_deref() == Some(branch)
        });
        found.runs.sort_by(|a, b| {
            let when = |details: &RunDetails| (details.run.updated_at.clone(), details.run.id);
            when(b).cmp(&when(a))
        });
        Ok(found)
    }

    /// The newest run of one workflow on what GitHub calls `branch`, however it goes, that a push or a person started
    /// (`GET /repos/{owner}/{repo}/actions/workflows/{file}/runs`). `None` too when Actions does not know the workflow
    /// yet. It reads one page, because this only tells a person how the build goes.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`], [`Error::Decode`] or [`Error::Transport`].
    pub async fn newest_run(
        &self,
        token: &Secret,
        repo: &RepoName,
        file: &str,
        branch: &str,
    ) -> Result<Option<crate::webhook::WorkflowRun>, Error> {
        let path = ["repos", repo.owner(), repo.name(), "actions", "workflows", file, "runs"];
        let url = self.url(&path, &[("branch", branch), ("per_page", "20")])?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        if response.status == 404 {
            return Ok(None);
        }
        let page: RunPage = decode(&expect_status(response, 200)?)?;
        let own = page.workflow_runs.into_iter().filter(|details| {
            details.run.is_trusted(details.repository.id) && details.run.head_branch.as_deref() == Some(branch)
        });
        Ok(own.map(|details| details.run).max_by_key(|run| run.id))
    }

    /// Whether `branch` has the commit `sha`: as its newest one, which takes one question, or further back,
    /// which takes a second one. `false` too when there is no such branch.
    ///
    /// The branch name of a run does not say that. A tag called `main` gives its runs the same name.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`], [`Error::Decode`] or [`Error::Transport`].
    pub async fn has_commit(&self, token: &Secret, repo: &RepoName, branch: &str, sha: &str) -> Result<bool, Error> {
        #[derive(Deserialize)]
        struct Reference {
            #[serde(rename = "ref")]
            name: String,
            object: Tip,
        }
        #[derive(Deserialize)]
        struct Tip {
            sha: String,
        }
        #[derive(Deserialize)]
        struct Comparison {
            status: Position,
        }
        // Another word is an answer that nobody understood. It must not read as "not on the branch".
        #[derive(Deserialize)]
        #[serde(rename_all = "lowercase")]
        enum Position {
            Ahead,
            Behind,
            Diverged,
            Identical,
        }

        let mut path = vec!["repos", repo.owner(), repo.name(), "git", "ref", "heads"];
        path.extend(branch.split('/'));
        let url = self.url(&path, &[])?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        if response.status == 404 {
            return Ok(false);
        }
        let reference: Reference = decode(&expect_status(response, 200)?)?;
        if reference.name != format!("refs/heads/{branch}") {
            return Ok(false);
        }
        let tip = reference.object.sha;
        if tip.eq_ignore_ascii_case(sha) {
            return Ok(true);
        }

        // Only the first page names the changed files, and nobody needs them here.
        let url = self.url(
            &["repos", repo.owner(), repo.name(), "compare", &format!("{sha}...{tip}")],
            &[("per_page", "1"), ("page", "2")],
        )?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        // The two have no commit in common.
        if response.status == 404 {
            return Ok(false);
        }
        let comparison: Comparison = decode(&expect_status(response, 200)?)?;
        Ok(match comparison.status {
            Position::Ahead | Position::Identical => true,
            Position::Behind | Position::Diverged => false,
        })
    }

    /// One workflow run (`GET /repos/{owner}/{repo}/actions/runs/{run_id}`), to check that a build found through
    /// the API is one a webhook would have deployed: see [`crate::webhook::WorkflowRun::is_deployable`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`], [`Error::Decode`] or [`Error::Transport`].
    pub async fn get_workflow_run(&self, token: &Secret, repo: &RepoName, run_id: u64) -> Result<RunDetails, Error> {
        let run = run_id.to_string();
        let url = self.url(&["repos", repo.owner(), repo.name(), "actions", "runs", &run], &[])?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        decode(&expect_status(response, 200)?)
    }

    /// Resolves an artifact's zip download URL (`GET /repos/{owner}/{repo}/actions/artifacts/{id}/zip`).
    ///
    /// GitHub answers `302` with a signed URL in `Location` that expires after one minute and needs no
    /// `Authorization` header. Start the download right away, and do not log the URL.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ArtifactExpired`] on `410`, [`Error::MissingLocation`] when a redirect has no `Location`,
    /// [`Error::InvalidLocation`] when it is not an absolute `https` URL, [`Error::Api`] on any other status
    /// (including `304`), or [`Error::Transport`].
    pub async fn artifact_download_url(
        &self,
        token: &Secret,
        repo: &RepoName,
        artifact_id: u64,
    ) -> Result<Secret, Error> {
        let id = artifact_id.to_string();
        let url = self.url(
            &["repos", repo.owner(), repo.name(), "actions", "artifacts", &id, "zip"],
            &[],
        )?;

        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        match response.status {
            410 => Err(Error::ArtifactExpired(id)),
            _ => signed_url(response),
        }
    }

    /// Resolves the address of a commit's files as a `.tar.gz` (`GET /repos/{owner}/{repo}/tarball/{ref}`).
    ///
    /// GitHub answers `302` with a URL that needs no `Authorization` header. That of a private repository is
    /// signed and expires after five minutes. Ask right before the download, and do not log or store the URL.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`GitHubClient::artifact_download_url`], but for the expired artifact.
    pub async fn archive_url(&self, token: &Secret, repo: &RepoName, sha: &str) -> Result<Secret, Error> {
        let url = self.url(&["repos", repo.owner(), repo.name(), "tarball", sha], &[])?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        signed_url(response)
    }

    fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> Result<String, Error> {
        let bad_base = || Error::InvalidBaseUrl(self.api_base.clone());
        let mut url = Url::parse(&self.api_base).map_err(|_| bad_base())?;
        url.path_segments_mut()
            .map_err(|()| bad_base())?
            .pop_if_empty()
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }

        Ok(url.into())
    }

    fn request(&self, method: Method, url: String, bearer: Option<Secret>) -> HttpRequest {
        HttpRequest {
            method,
            url,
            url_is_secret: false,
            headers: vec![
                ("accept", ACCEPT.to_owned()),
                ("x-github-api-version", API_VERSION.to_owned()),
                ("user-agent", self.user_agent.clone()),
            ],
            bearer,
            body: None,
            most: MOST_ANSWER,
        }
    }
}

fn parse_webhook(address: &str) -> Result<Url, Error> {
    if address.len() > 2048 || address.contains(char::is_whitespace) {
        return Err(Error::WebhookAddress);
    }
    let url = Url::parse(address).map_err(|_| Error::WebhookAddress)?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::WebhookAddress);
    }
    Ok(url)
}

fn webhook_address(response: HttpResponse) -> Result<String, Error> {
    #[derive(Deserialize)]
    struct Config {
        url: String,
    }
    Ok(decode::<Config>(&expect_status(response, 200)?)?.url)
}

/// Picks the artifact named `name`: the newest (highest ID) unexpired one.
fn pick_artifact(artifacts: Vec<Artifact>, name: &str) -> Result<Artifact, Error> {
    let mut matches = artifacts
        .into_iter()
        .filter(|artifact| artifact.name == name)
        .peekable();
    if matches.peek().is_none() {
        return Err(Error::ArtifactNotFound(name.to_owned()));
    }

    matches
        .filter(|artifact| !artifact.expired)
        .max_by_key(|artifact| artifact.id)
        .ok_or_else(|| Error::ArtifactExpired(name.to_owned()))
}

/// The address that a redirect leads to. It is a secret: its signature is the only key it needs.
fn signed_url(response: HttpResponse) -> Result<Secret, Error> {
    if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
        return Err(api_error(&response));
    }
    let location = response.location.ok_or(Error::MissingLocation)?;
    let is_https = Url::parse(&location).is_ok_and(|url| url.scheme() == "https" && url.has_host());
    if is_https {
        Ok(Secret::from(location))
    } else {
        Err(Error::InvalidLocation)
    }
}

fn expect_status(response: HttpResponse, expected: u16) -> Result<HttpResponse, Error> {
    if response.status == expected {
        Ok(response)
    } else {
        Err(api_error(&response))
    }
}

fn decode<T: DeserializeOwned>(response: &HttpResponse) -> Result<T, Error> {
    serde_json::from_slice(&response.body).map_err(Error::Decode)
}

/// Builds [`Error::Api`] from GitHub's `message` field. Error bodies never carry credentials, but the message is
/// still cut short so a surprising body cannot flood the logs.
fn api_error(response: &HttpResponse) -> Error {
    let message = serde_json::from_slice::<ApiMessage>(&response.body)
        .ok()
        .and_then(|body| body.message)
        .map_or_else(
            || "no message".to_owned(),
            |message| message.chars().take(MAX_ERROR_MESSAGE).collect(),
        );

    Error::Api {
        status: response.status,
        message,
    }
}
