//! Bearer token verification.

use std::error::Error as StdError;
use std::future::Future;
use std::time::Duration;

use crate::panel::Caller;

/// Why a token got no answer.
#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    /// The token store could not be checked, for example because the database is down.
    #[error("could not verify the token: {0}")]
    Unavailable(#[source] Box<dyn StdError + Send + Sync>),
    /// The token is valid but made too many requests.
    #[error("the token made too many requests")]
    RateLimited {
        /// How long the client should wait.
        retry_after: Duration,
    },
}

/// Checks a personal access token.
///
/// The backend hashes `token` the way `access_tokens.token_hash` was written, looks it up, and
/// returns the token's team, name, scope and sites. It should also update `last_used_at`.
pub trait TokenVerifier: Send + Sync + 'static {
    /// The caller behind `token`, or `None` when the token is unknown or revoked.
    ///
    /// `token` is the secret itself: never log it or store it.
    fn verify(&self, token: &str) -> impl Future<Output = Result<Option<Caller>, VerifyError>> + Send;
}
