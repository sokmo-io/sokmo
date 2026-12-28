//! Error types.

use crate::http::TransportError;

/// Why a webhook delivery failed signature verification.
///
/// Every variant means "reject the delivery" (answer `401`); they are separate so the log can say which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    /// The webhook secret is empty, so no delivery can be trusted.
    #[error("no webhook secret is configured")]
    NoSecret,
    /// The `X-Hub-Signature-256` header is absent.
    #[error("the X-Hub-Signature-256 header is missing")]
    Missing,
    /// The header is not `sha256=` followed by 64 hex characters.
    #[error("the X-Hub-Signature-256 header is malformed")]
    Malformed,
    /// The header is well formed but does not match the body.
    #[error("the webhook signature does not match the payload")]
    Mismatch,
}

impl Error {
    /// Whether the same question can get an answer later: GitHub is away, or the panel asked too often.
    pub fn is_temporary(&self) -> bool {
        match self {
            Self::Transport(_) => true,
            Self::Api { status, message } => {
                *status == 429 || *status >= 500 || (*status == 403 && message.to_lowercase().contains("rate limit"))
            }
            _ => false,
        }
    }
}

/// Errors from this crate, other than signature checks.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The webhook configuration has no usable address or did not confirm the change.
    #[error("GitHub did not confirm the webhook address")]
    WebhookAddress,
    /// A webhook body could not be parsed as the event its header named.
    #[error("the `{event}` webhook payload could not be parsed")]
    Payload {
        /// The `X-GitHub-Event` value.
        event: String,
        /// The JSON error.
        #[source]
        source: serde_json::Error,
    },
    /// A repository name is not `owner/name` with GitHub's allowed characters.
    #[error("`{0}` is not a valid repository name (expected owner/name)")]
    InvalidRepository(String),
    /// An organization login has characters GitHub does not allow.
    #[error("`{0}` is not a valid GitHub organization name")]
    InvalidOrganization(String),
    /// The app's private key is not an RSA key in PEM form.
    #[error("the GitHub App private key is not a valid RSA PEM key")]
    InvalidKey(#[source] jsonwebtoken::errors::Error),
    /// Signing the app JWT failed.
    #[error("could not sign the GitHub App JWT")]
    Jwt(#[source] jsonwebtoken::errors::Error),
    /// The system clock is before 1970, so no JWT can be issued.
    #[error("the system clock is before the Unix epoch")]
    Clock,
    /// A manifest or request body could not be serialized.
    #[error("a GitHub request body could not be serialized")]
    Encode(#[source] serde_json::Error),
    /// The configured API base URL cannot carry a path.
    #[error("`{0}` is not a valid GitHub API base URL")]
    InvalidBaseUrl(String),
    /// The request never got an HTTP answer (DNS, TLS, timeout).
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// GitHub answered with an unexpected status.
    #[error("GitHub answered {status}: {message}")]
    Api {
        /// The HTTP status code.
        status: u16,
        /// GitHub's `message` field, or a short fallback. Never contains credentials.
        message: String,
    },
    /// GitHub's response body did not have the expected shape.
    #[error("GitHub's response could not be parsed")]
    Decode(#[source] serde_json::Error),
    /// The workflow run has no artifact with the wanted name.
    #[error("the workflow run has no artifact named `{0}`")]
    ArtifactNotFound(String),
    /// The artifact exists but GitHub has deleted its contents.
    #[error("the artifact `{0}` has expired")]
    ArtifactExpired(String),
    /// The download endpoint answered `302` without a `Location` header.
    #[error("GitHub did not return an artifact download location")]
    MissingLocation,
    /// The download endpoint redirected somewhere that is not an absolute `https` URL. The location is not kept,
    /// because a signed URL is a credential.
    #[error("GitHub returned an artifact download location that is not an https URL")]
    InvalidLocation,
    /// The manifest flow's `code` is not the short token GitHub issues. The code itself is not kept: it is a
    /// one-time credential.
    #[error("the GitHub App manifest code is malformed")]
    InvalidManifestCode,
}
