//! Bearer token verification.

use std::error::Error as StdError;
use std::future::Future;

use crate::panel::Caller;

/// The token store could not be checked, for example because the database is down.
#[derive(Debug, thiserror::Error)]
#[error("could not verify the token: {0}")]
pub struct VerifyError(#[source] pub Box<dyn StdError + Send + Sync>);

/// Checks a personal access token.
///
/// The backend hashes `token` the way `access_tokens.token_hash` was written, looks it up, and
/// returns the token's team, name and scope. It should also update `last_used_at`.
pub trait TokenVerifier: Send + Sync + 'static {
    /// The caller behind `token`, or `None` when the token is unknown or revoked.
    ///
    /// `token` is the secret itself: never log it or store it.
    fn verify(&self, token: &str) -> impl Future<Output = Result<Option<Caller>, VerifyError>> + Send;
}
