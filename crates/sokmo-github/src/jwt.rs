//! App JWTs: the short-lived RS256 token that authenticates as the GitHub App itself.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::secret::Secret;

/// How far `iat` is backdated, to absorb clock drift (GitHub recommends 60 seconds).
pub const IAT_BACKDATE_SECS: u64 = 60;
/// How long the JWT lives from now. GitHub's limit is 10 minutes; 9 leaves room for clock drift.
pub const JWT_LIFETIME_SECS: u64 = 9 * 60;

/// The JWT claims GitHub reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppClaims {
    /// Issued at, backdated by [`IAT_BACKDATE_SECS`].
    pub iat: u64,
    /// Expires at, [`JWT_LIFETIME_SECS`] from now.
    pub exp: u64,
    /// The app's client ID (recommended) or app ID.
    pub iss: String,
}

/// Signs app JWTs with the app's private key.
#[derive(Clone)]
pub struct AppAuth {
    issuer: String,
    key: EncodingKey,
}

impl AppAuth {
    /// Loads the app's PEM private key (as returned by the manifest exchange). `issuer` is the client ID or app ID;
    /// see [`crate::AppCredentials::jwt_issuer`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidKey`] when the PEM is not an RSA private key.
    pub fn from_pem(issuer: impl Into<String>, pem: &Secret) -> Result<Self, Error> {
        let key = EncodingKey::from_rsa_pem(pem.expose().as_bytes()).map_err(Error::InvalidKey)?;

        Ok(Self {
            issuer: issuer.into(),
            key,
        })
    }

    /// The issuer this signer puts in `iss`.
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// Creates a JWT valid from 60 seconds ago until 9 minutes from now.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Clock`] if the clock is before 1970, or [`Error::Jwt`] if signing fails.
    pub fn jwt(&self) -> Result<Secret, Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Clock)?
            .as_secs();
        self.jwt_at(now)
    }

    /// Creates a JWT as if the time were `now` (Unix seconds).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Clock`] if `now` is under 60, or [`Error::Jwt`] if signing fails.
    pub fn jwt_at(&self, now: u64) -> Result<Secret, Error> {
        let claims = AppClaims {
            iat: now.checked_sub(IAT_BACKDATE_SECS).ok_or(Error::Clock)?,
            exp: now.saturating_add(JWT_LIFETIME_SECS),
            iss: self.issuer.clone(),
        };

        jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &self.key)
            .map(Secret::from)
            .map_err(Error::Jwt)
    }
}

impl fmt::Debug for AppAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppAuth")
            .field("issuer", &self.issuer)
            .field("key", &"[redacted]")
            .finish()
    }
}
