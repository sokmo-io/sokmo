use laravel::auth::Auth;
use laravel::head::{self, Head};
use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};
use serde::{Deserialize, Serialize};

use crate::http::handlers::sessions;
use crate::models::User;
use crate::services::{trusted_devices, two_factor};

/// The session key for a sign-in that passed the password and waits for its code.
pub const PENDING: &str = "two_factor.login";

/// How long the password counts while the sign-in waits for the second step.
const WAITS_FOR_SECONDS: u64 = 10 * 60;

#[derive(Serialize, Deserialize)]
pub struct PendingLogin {
    pub user_id: u64,
    pub remember: bool,
    challenge_id: String,
    failures: u8,
    started_at: u64,
    /// The password and the sessions this sign-in was made for.
    credentials: String,
}

impl PendingLogin {
    pub fn new(user: &User, remember: bool) -> Self {
        Self {
            user_id: user.id,
            remember,
            challenge_id: laravel::str::random(32),
            failures: 0,
            started_at: now_seconds(),
            credentials: trusted_devices::credentials_hash(user),
        }
    }

    pub fn is_valid_for(&self, user: &User) -> bool {
        self.user_id == user.id
            && now_seconds()
                .checked_sub(self.started_at)
                .is_some_and(|waited| waited <= WAITS_FOR_SECONDS)
            && self.credentials == trusted_devices::credentials_hash(user)
    }

    /// The sign-in that waits in this session. One that ended is forgotten.
    pub async fn find(session: &Session) -> laravel::Result<Option<(Self, User)>> {
        let Some(pending) = session.get::<Self>(PENDING) else {
            return Ok(None);
        };
        let user = User::find(pending.user_id).await?;
        let user = user.filter(|user| user.has_two_factor() && pending.is_valid_for(user));
        if user.is_none() {
            session.forget(PENDING);
        }
        Ok(user.map(|user| (pending, user)))
    }
}

#[laravel::input]
#[validate(anyone)]
pub struct Challenge {
    /// The 6-digit code from the authenticator app.
    #[validate(max_length(12))]
    pub code: Option<String>,
    /// One of the recovery codes, when the authenticator is lost.
    #[validate(max_length(32))]
    pub recovery_code: Option<String>,
}

pub async fn create(session: Session) -> laravel::Result<Response> {
    let Some((_, user)) = PendingLogin::find(&session).await? else {
        return Ok(redirect!(sessions::create).into_response());
    };

    head::merge(Head::new().title("Verify it's you"));

    Ok(inertia::render(
        "Auth/TwoFactorChallenge",
        props! {
            has_totp => user.has_totp(),
            has_passkey => user.passkey_handle.is_some(),
            has_recovery => user.two_factor_recovery_codes.as_deref().is_some_and(|codes| !codes.is_empty()),
        },
    )
    .into_response())
}

pub async fn store(auth: Auth<User>, challenge: ValidRequest<Challenge>) -> laravel::Result<Response> {
    let (input, request) = challenge.into_parts();
    let session = request.session()?;
    let Some((mut pending, _)) = PendingLogin::find(session).await? else {
        return Ok(redirect!(sessions::create).into_response());
    };
    let key = format!("two-factor:{}", pending.user_id);
    if let Err(throttled) = rate_limit::attempt(&key, Limit::per_minute(5)).await? {
        let seconds = std::time::Duration::from(throttled.retry_after()).as_secs().max(1);
        invalid!(code => format!("Too many tries. Please try again in {}.", crate::support::seconds(seconds)));
    }

    let outcome = laravel::db::transaction(async |_| {
        let Some(mut user) = User::query()
            .filter(User::id.eq(pending.user_id))
            .lock_for_update()
            .first()
            .await?
            .filter(|user| user.has_two_factor() && pending.is_valid_for(user))
        else {
            return Ok(Ok(None));
        };
        // The framework limiter refills gradually. Keep a rolling hour under the user lock.
        let hourly = format!("two-factor-hour:{}", user.id);
        let now = now_seconds();
        let mut failures: Vec<(u64, String)> = laravel::cache::get(&hourly).await?.unwrap_or_default();
        failures.retain(|(time, _)| now.saturating_sub(*time) < 3600);
        // Parallel requests may have read the same session before the previous failure was saved.
        let attempts = failures.iter().filter(|(_, id)| *id == pending.challenge_id).count();
        if attempts >= 5 {
            return Ok(Ok(None));
        }
        if failures.len() >= 20 {
            invalid!(code => "Too many tries. Please try again later.");
        }
        if let Some(message) = verify(&mut user, &input).await? {
            failures.push((now, pending.challenge_id.clone()));
            laravel::cache::put(&hourly, failures, 1.hours()).await?;
            if attempts >= 4 || pending.failures >= 4 {
                return Ok(Ok(None));
            }
            return Ok(Err(message));
        }
        Ok(Ok(Some(user)))
    })
    .await?;
    let user = match outcome {
        Ok(Some(user)) => user,
        Ok(None) => {
            session.forget(PENDING);
            return Ok(redirect!(sessions::create).into_response());
        }
        Err(message) => {
            pending.failures += 1;
            session.put(PENDING, &pending);
            if input.code.is_none() && input.recovery_code.is_some() {
                invalid!(recovery_code => message);
            }
            invalid!(code => message);
        }
    };

    rate_limit::clear(&key).await?;
    session.forget(PENDING);
    trusted_devices::sign_in(&auth, &request, &user, pending.remember).await
}

/// Checks a code once and uses it up. The caller holds the user's row lock.
pub async fn verify(user: &mut User, input: &Challenge) -> laravel::Result<Option<&'static str>> {
    if let Some(code) = input.code.as_deref().filter(|code| !code.trim().is_empty()) {
        let Some(secret) = user.two_factor_secret.as_deref().filter(|_| user.has_totp()) else {
            return Ok(Some("Use a passkey to verify your account."));
        };
        let Some(step) = two_factor::verify(secret, code, user.two_factor_last_step, now_seconds()) else {
            return Ok(Some(
                "That code is not valid. Use the newest code from your authenticator app.",
            ));
        };
        update!(user {
            two_factor_last_step: Some(step)
        })
        .await?;
    } else if let Some(recovery_code) = input.recovery_code.as_deref() {
        let hash = two_factor::hash_code(recovery_code);
        let mut hashes = user.two_factor_recovery_codes.as_deref().cloned().unwrap_or_default();
        let Some(index) = hashes.iter().position(|stored| *stored == hash) else {
            return Ok(Some("That recovery code is not valid, or it was used already."));
        };
        hashes.remove(index);
        update!(user {
            two_factor_recovery_codes: Some(hashes)
        })
        .await?;
    } else {
        return Ok(Some("Enter the code from your authenticator app."));
    }

    Ok(None)
}

pub fn now_seconds() -> u64 {
    laravel::now().timestamp().as_second().try_into().unwrap_or_default()
}
