//! "Confirm it's you": the dialog before a sensitive action. See `services::confirmation`.

use laravel::auth::Auth;
use laravel::db;
use laravel::hash::Password;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::invalid;

use crate::http::handlers::two_factor_challenges::{self, Challenge};
use crate::models::User;
use crate::services::confirmation;

#[laravel::input]
#[validate(authenticated)]
pub struct Proof {
    password: Option<Password>,
    /// The 6-digit code. Recovery codes are for signing in without the phone, not for this.
    #[validate(max_length(12))]
    code: Option<String>,
}

pub async fn store(
    auth: Auth<User>,
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<Proof>,
) -> laravel::Result<StatusCode> {
    // Counted before the check, so parallel guesses from a taken-over session cannot slip past.
    let minute = format!("confirm:{}", user.id);
    let hour = format!("confirm-hour:{}", user.id);
    let is_code = input.code.is_some();
    for (key, limit) in [(&minute, Limit::per_minute(5)), (&hour, Limit::per_hour(20))] {
        if let Err(throttled) = rate_limit::attempt(key, limit).await? {
            let seconds = std::time::Duration::from(throttled.retry_after()).as_secs().max(1);
            let message = format!(
                "Too many tries. Please try again in {}.",
                crate::support::seconds(seconds)
            );
            if is_code {
                invalid!(code => message);
            }
            invalid!(password => message);
        }
    }

    if let Some(code) = input.code {
        let refused = db::transaction(async |_| {
            let mut user = user.lock_for_security().await?;
            let challenge = Challenge {
                code: Some(code),
                recovery_code: None,
            };
            two_factor_challenges::verify(&mut user, &challenge).await
        })
        .await?;
        if let Some(message) = refused {
            invalid!(code => message);
        }
    } else {
        let Some(password) = input.password else {
            invalid!(password => "Enter your password.");
        };
        if !auth.check_password(&password).await? {
            invalid!(password => "That password is not right.");
        }
    }

    rate_limit::clear(&minute).await?;
    rate_limit::clear(&hour).await?;
    confirmation::record(&session);
    Ok(StatusCode::NO_CONTENT)
}

pub mod passkey {
    use super::*;
    use crate::http::handlers::passkey_sessions;
    use crate::services::passkeys;
    use serde_json::Value;

    #[laravel::input]
    #[validate(authenticated)]
    pub struct Assertion {
        #[validate(required, max_length(65536))]
        credential: String,
    }

    pub async fn create(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Json<Value>> {
        Ok(Json(passkeys::authentication(&session, Some(user.id)).await?))
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        session: Session,
        Valid(input): Valid<Assertion>,
    ) -> laravel::Result<StatusCode> {
        let assertion = passkeys::identify(&session, &input.credential).await?;
        if assertion.expected != Some(user.id) {
            invalid!(passkey => passkeys::INVALID);
        }
        passkey_sessions::verify(assertion, false, |_| true).await?;
        confirmation::record(&session);
        Ok(StatusCode::NO_CONTENT)
    }
}
