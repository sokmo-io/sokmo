//! Sokmo's GitHub App integration.
//!
//! - [`webhook`]: verify `X-Hub-Signature-256` and parse `push`, `workflow_run`, `installation` and `ping` deliveries.
//! - [`manifest`]: register the app through GitHub's manifest flow and exchange the code for its credentials.
//! - [`jwt`]: sign RS256 app JWTs.
//! - [`GitHubClient`]: installation tokens and Actions artifact lookup, over the [`HttpClient`] trait
//!   ([`ReqwestClient`] in production, [`FakeHttpClient`] in tests).
//!
//! A deploy after CI, end to end:
//!
//! 1. A `workflow_run` delivery arrives. Verify it with [`verify_signature`], parse it with [`parse_event`], and
//!    continue only if [`WorkflowRunEvent::successful_run`] returns the run and its `head_branch` is the site's
//!    branch. GitHub signs no timestamp, and a redelivery keeps its `X-GitHub-Delivery` ID, so skip a delivery ID
//!    (or a run ID and attempt) that was already handled: a replayed delivery must not deploy twice.
//! 2. Create a token with [`GitHubClient::installation_token`] and [`TokenRequest::builds`].
//! 3. Find the site's artifact with [`GitHubClient::find_run_artifact`], and continue only if
//!    [`GitHubClient::has_commit`] says that the commit is on the branch: `head_branch` can also be a tag.
//! 4. Resolve its zip URL with [`GitHubClient::artifact_download_url`] and download it within a minute.
//!
//! Every credential is a [`Secret`], whose `Debug` output is `[redacted]`.

mod client;
mod error;
mod http;
pub mod jwt;
pub mod manifest;
mod secret;
pub mod webhook;

pub use client::{
    API_BASE, API_VERSION, AccessibleRepository, Artifact, ArtifactRun, BranchRuns, ContentEntry, GitHubClient,
    GitObject, Head, InstallationToken, MOST_TEXT, RepoName, RunDetails, TokenRequest, TreeEntry,
};
pub use error::{Error, SignatureError};
pub use http::{
    FakeHttpClient, HttpClient, HttpRequest, HttpResponse, MOST_ANSWER, Method, ReqwestClient, TransportError,
};
pub use jwt::{AppAuth, AppClaims};
pub use manifest::{AppCredentials, AppManifest, HookAttributes, registration_url};
pub use secret::Secret;
pub use webhook::{
    InstallationAction, InstallationEvent, PushEvent, WebhookEvent, WorkflowRunAction, WorkflowRunEvent, parse_event,
    verify_signature,
};
