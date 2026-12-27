//! Webhook deliveries: signature verification and event parsing.
//!
//! Verify first, then parse: [`verify_signature`] on the raw body bytes exactly as received, then [`parse_event`]
//! with the `X-GitHub-Event` header and the same bytes.

use std::collections::BTreeMap;

use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;

use crate::error::{Error, SignatureError};

/// The header that carries the HMAC-SHA256 signature.
pub const SIGNATURE_HEADER: &str = "X-Hub-Signature-256";
/// The header that names the event.
pub const EVENT_HEADER: &str = "X-GitHub-Event";
/// The header with the delivery's unique ID, useful for de-duplicating redeliveries.
pub const DELIVERY_HEADER: &str = "X-GitHub-Delivery";

const SIGNATURE_PREFIX: &str = "sha256=";

/// Checks `X-Hub-Signature-256` against the raw request body.
///
/// `signature_header` is the header's value, or `None` when the header is absent. The comparison runs in constant
/// time. Pass the body bytes exactly as received: re-serialized JSON will not match.
///
/// # Errors
///
/// Returns [`SignatureError`] when no secret is configured, or the header is missing, malformed or does not match.
/// Reject the delivery in every case.
pub fn verify_signature(secret: &[u8], body: &[u8], signature_header: Option<&str>) -> Result<(), SignatureError> {
    if secret.is_empty() {
        // An empty key is public knowledge: anyone could sign a delivery with it.
        return Err(SignatureError::NoSecret);
    }
    let header = signature_header.ok_or(SignatureError::Missing)?;
    let hex_digest = header
        .trim()
        .strip_prefix(SIGNATURE_PREFIX)
        .ok_or(SignatureError::Malformed)?;
    if hex_digest.len() != 64 {
        return Err(SignatureError::Malformed);
    }
    let expected = hex::decode(hex_digest).map_err(|_| SignatureError::Malformed)?;

    // HMAC accepts keys of any length, so this cannot fail.
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).map_err(|_| SignatureError::Mismatch)?;
    mac.update(body);

    // `verify_slice` compares in constant time.
    mac.verify_slice(&expected).map_err(|_| SignatureError::Mismatch)
}

/// Computes the `X-Hub-Signature-256` header value for a body. Useful for tests and for re-signing fixtures.
pub fn sign(secret: &[u8], body: &[u8]) -> String {
    // HMAC accepts keys of any length, so the `else` branch never runs.
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else {
        return String::new();
    };
    mac.update(body);

    format!("{SIGNATURE_PREFIX}{}", hex::encode(mac.finalize().into_bytes()))
}

/// A parsed webhook delivery.
#[derive(Debug, Clone, PartialEq)]
pub enum WebhookEvent {
    /// Sent once when the webhook is created.
    Ping(PingEvent),
    /// A push to a branch or tag.
    Push(PushEvent),
    /// A GitHub Actions workflow run changed state.
    WorkflowRun(WorkflowRunEvent),
    /// The app was installed, uninstalled, suspended or had permissions changed.
    Installation(InstallationEvent),
    /// Any other event; the string is the `X-GitHub-Event` value. Acknowledge and ignore it.
    Other(String),
}

impl WebhookEvent {
    /// The installation the delivery belongs to, when GitHub included one.
    pub fn installation_id(&self) -> Option<u64> {
        match self {
            Self::Push(event) => event.installation.as_ref().map(|installation| installation.id),
            Self::WorkflowRun(event) => event.installation.as_ref().map(|installation| installation.id),
            Self::Installation(event) => Some(event.installation.id),
            Self::Ping(_) | Self::Other(_) => None,
        }
    }
}

/// Parses a verified delivery. `event` is the `X-GitHub-Event` header value.
///
/// # Errors
///
/// Returns [`Error::Payload`] when the body is not valid JSON for a known event.
pub fn parse_event(event: &str, body: &[u8]) -> Result<WebhookEvent, Error> {
    let payload_error = |source| Error::Payload {
        event: event.to_owned(),
        source,
    };

    match event {
        "ping" => serde_json::from_slice(body)
            .map(WebhookEvent::Ping)
            .map_err(payload_error),
        "push" => serde_json::from_slice(body)
            .map(WebhookEvent::Push)
            .map_err(payload_error),
        "workflow_run" => serde_json::from_slice(body)
            .map(WebhookEvent::WorkflowRun)
            .map_err(payload_error),
        "installation" => serde_json::from_slice(body)
            .map(WebhookEvent::Installation)
            .map_err(payload_error),
        other => Ok(WebhookEvent::Other(other.to_owned())),
    }
}

/// The `ping` event.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PingEvent {
    /// A random line of GitHub zen.
    #[serde(default)]
    pub zen: Option<String>,
    /// The webhook's ID.
    #[serde(default)]
    pub hook_id: Option<u64>,
}

/// The `installation` object as it appears on repository events (`installation-lite`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct InstallationRef {
    /// The installation ID, used to create installation access tokens.
    pub id: u64,
}

/// The repository a push or workflow run belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Repository {
    /// The repository ID.
    pub id: u64,
    /// The short name.
    pub name: String,
    /// `owner/name`; matches `sites.repository`.
    pub full_name: String,
    /// Whether the repository is private.
    #[serde(default)]
    pub private: bool,
    /// When the last push came, in seconds since 1970. Only a `push` event has a number here; the others have
    /// a text, which is left out.
    #[serde(default, deserialize_with = "seconds")]
    pub pushed_at: Option<i64>,
}

fn seconds<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    Ok(serde_json::Value::deserialize(deserializer)?.as_i64())
}

/// A commit in a push.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Commit {
    /// The commit SHA.
    pub id: String,
    /// The full commit message.
    pub message: String,
    /// The commit time (ISO 8601).
    pub timestamp: String,
    /// A link to the commit on github.com.
    pub url: String,
    /// The author.
    pub author: CommitAuthor,
}

impl Commit {
    /// The first line of the message, for `releases.message`.
    pub fn title(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }
}

/// A commit author.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CommitAuthor {
    /// The git author name.
    pub name: String,
    /// The GitHub username, when GitHub could match the email.
    #[serde(default)]
    pub username: Option<String>,
}

/// The account that pushed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pusher {
    /// The pusher's name.
    pub name: String,
}

/// The `push` event.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PushEvent {
    /// The full ref, such as `refs/heads/main`.
    #[serde(rename = "ref")]
    pub git_ref: String,
    /// The SHA before the push.
    pub before: String,
    /// The SHA after the push; the commit CI will build.
    pub after: String,
    /// Whether the push created the ref.
    pub created: bool,
    /// Whether the push deleted the ref. A deleted branch has nothing to deploy.
    pub deleted: bool,
    /// Whether the push was forced.
    pub forced: bool,
    /// The commit at the new head; `null` when the ref was deleted.
    pub head_commit: Option<Commit>,
    /// Who pushed.
    pub pusher: Pusher,
    /// The repository.
    pub repository: Repository,
    /// Present when the delivery went to a GitHub App.
    #[serde(default)]
    pub installation: Option<InstallationRef>,
}

impl PushEvent {
    /// The branch name, or `None` for a tag push.
    pub fn branch(&self) -> Option<&str> {
        self.git_ref.strip_prefix("refs/heads/")
    }
}

/// The `action` of a `workflow_run` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRunAction {
    /// The run was requested.
    Requested,
    /// The run started.
    InProgress,
    /// The run finished; check the conclusion.
    Completed,
    /// An action GitHub added later.
    #[serde(other)]
    Unknown,
}

/// The `conclusion` of a finished workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conclusion {
    /// Every job passed. The only conclusion that should deploy.
    Success,
    /// A job failed.
    Failure,
    /// Neutral.
    Neutral,
    /// Cancelled.
    Cancelled,
    /// Skipped.
    Skipped,
    /// Timed out.
    TimedOut,
    /// Needs a person to approve.
    ActionRequired,
    /// Stale.
    Stale,
    /// GitHub could not start the run, such as for a workflow file with a mistake in it.
    StartupFailure,
    /// A conclusion GitHub added later.
    #[serde(other)]
    Unknown,
}

/// The `workflow_run` object.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WorkflowRun {
    /// GitHub can omit the commit on a workflow run.
    #[serde(default)]
    pub head_commit: Option<RunCommit>,
    /// The run ID, used to list its artifacts.
    pub id: u64,
    /// The workflow's file in the repository, such as `.github/workflows/sokmo.yml`.
    #[serde(default)]
    pub path: Option<String>,
    /// The workflow name.
    #[serde(default)]
    pub name: Option<String>,
    /// The branch the run built, or the tag: GitHub puts both here by their short name.
    #[serde(default)]
    pub head_branch: Option<String>,
    /// The commit the run built; becomes `releases.sha`.
    pub head_sha: String,
    /// The event that started the run, such as `push`.
    pub event: String,
    /// `requested`, `in_progress`, `completed`, `queued` or `waiting`.
    pub status: String,
    /// The conclusion; `null` until the run completes.
    pub conclusion: Option<Conclusion>,
    /// The repository whose code the run built. For a pull request from a fork this is the fork; `None` only if
    /// GitHub left it out, which [`WorkflowRunEvent::successful_run`] treats as untrusted.
    #[serde(default)]
    pub head_repository: Option<HeadRepository>,
    /// The REST URL of the run's artifacts. This crate builds the URL from the repository and run ID instead.
    pub artifacts_url: String,
    /// The run's page on github.com.
    pub html_url: String,
    /// The run number.
    pub run_number: u64,
    /// The attempt number (re-runs increase it).
    #[serde(default)]
    pub run_attempt: Option<u64>,
    /// When this attempt began (ISO 8601).
    #[serde(default)]
    pub run_started_at: Option<String>,
    /// When the run last changed (ISO 8601): for a finished run, when it finished.
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// The commit message as reported by the Actions API.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RunCommit {
    /// Full commit message.
    pub message: String,
}

/// The repository a workflow run built (`workflow_run.head_repository`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HeadRepository {
    /// The repository ID; compare it, not the name, which a fork can share.
    pub id: u64,
    /// `owner/name`.
    pub full_name: String,
}

/// The `workflow_run.event` values that may deploy: a push to the repository and a manual run, which both need
/// write access. Everything else, `pull_request` above all, can run code from outside the repository.
pub(crate) const DEPLOYABLE_RUN_EVENTS: [&str; 2] = ["push", "workflow_dispatch"];

/// The `workflow_run` event.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WorkflowRunEvent {
    /// What happened.
    pub action: WorkflowRunAction,
    /// The run.
    pub workflow_run: WorkflowRun,
    /// The repository.
    pub repository: Repository,
    /// Present when the delivery went to a GitHub App.
    #[serde(default)]
    pub installation: Option<InstallationRef>,
}

impl WorkflowRunEvent {
    /// The run, if it may deploy: the signal that CI has published the artifact and a deploy can start.
    ///
    /// That is a run that completed with `success`, was started by a `push` or `workflow_dispatch`, and built the
    /// repository itself rather than a fork. A pull request's run executes the pull request's own workflow files,
    /// so a fork could otherwise upload an artifact with the site's name from a branch it named `main`. The caller
    /// still checks `head_branch` against the site's branch.
    pub fn successful_run(&self) -> Option<&WorkflowRun> {
        let run = &self.workflow_run;
        (self.action == WorkflowRunAction::Completed && run.is_deployable(self.repository.id)).then_some(run)
    }

    /// The run, if it would have deployed but did not succeed: it failed, took too long or could not start. A run
    /// that someone cancelled, that was skipped or that waits for an approval did not fail.
    pub fn failed_run(&self) -> Option<&WorkflowRun> {
        let run = &self.workflow_run;
        let failed = matches!(
            run.conclusion,
            Some(Conclusion::Failure | Conclusion::TimedOut | Conclusion::StartupFailure)
        );
        (self.action == WorkflowRunAction::Completed
            && run.status == "completed"
            && failed
            && run.is_trusted(self.repository.id))
        .then_some(run)
    }
}

impl WorkflowRun {
    /// Whether this run may deploy for the repository `repository_id`: it finished with `success`, a `push` or
    /// `workflow_dispatch` started it, and it built that repository rather than a fork. Webhooks and deploys that
    /// look a build up through the API both use this check. The caller still checks the branch and the commit.
    pub fn is_deployable(&self, repository_id: u64) -> bool {
        self.status == "completed" && self.conclusion == Some(Conclusion::Success) && self.is_trusted(repository_id)
    }

    /// Whether this run may deploy once it finished with success. See [`is_deployable`](Self::is_deployable).
    pub fn is_trusted(&self, repository_id: u64) -> bool {
        let trusted_trigger = DEPLOYABLE_RUN_EVENTS.contains(&self.event.as_str());
        let same_repository = self
            .head_repository
            .as_ref()
            .is_some_and(|head| head.id == repository_id);
        trusted_trigger && same_repository
    }
}

/// The `action` of an `installation` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallationAction {
    /// The app was installed.
    Created,
    /// The app was uninstalled.
    Deleted,
    /// The owner accepted new permissions.
    NewPermissionsAccepted,
    /// The installation was suspended.
    Suspend,
    /// The installation was unsuspended.
    Unsuspend,
    /// An action GitHub added later.
    #[serde(other)]
    Unknown,
}

/// The account an app is installed on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    /// The user or organization login.
    pub login: String,
    /// The account ID.
    pub id: u64,
    /// `User` or `Organization`.
    #[serde(rename = "type", default)]
    pub account_type: Option<String>,
}

/// The full `installation` object of an `installation` event.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Installation {
    /// The installation ID.
    pub id: u64,
    /// Where the app is installed.
    pub account: Account,
    /// `all` or `selected`.
    pub repository_selection: String,
    /// The app's ID.
    pub app_id: u64,
    /// What the account allowed the app, such as `contents` to `read`.
    #[serde(default)]
    pub permissions: BTreeMap<String, String>,
}

/// A repository listed on an `installation` event.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct InstallationRepository {
    /// The repository ID.
    pub id: u64,
    /// `owner/name`.
    pub full_name: String,
    /// Whether it is private.
    #[serde(default)]
    pub private: bool,
}

/// The `installation` event.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct InstallationEvent {
    /// What happened.
    pub action: InstallationAction,
    /// The installation.
    pub installation: Installation,
    /// The repositories the installation can access, when GitHub lists them.
    #[serde(default)]
    pub repositories: Option<Vec<InstallationRepository>>,
}
