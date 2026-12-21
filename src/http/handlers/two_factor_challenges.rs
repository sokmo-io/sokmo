use laravel::auth::Auth;
use laravel::head::{self, Head};
use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::http::handlers::{overview, sessions};
use crate::models::User;
use crate::services::two_factor;

/// The session key for a sign-in that passed the password and waits for its code.
pub const PENDING: &str = "two_factor.login";

#[derive(Serialize, Deserialize)]
pub struct PendingLogin {
    pub user_id: u64,
    pub remember: bool,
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
    let Some(pending) = session.get::<PendingLogin>(PENDING) else {
        return Ok(redirect!(sessions::create).into_response());
    };
    let Some(user) = User::find(pending.user_id).await?.filter(User::has_two_factor) else {
        session.forget(PENDING);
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

pub async fn store(auth: Auth<User>, session: Session, Valid(input): Valid<Challenge>) -> laravel::Result<Redirect> {
    let Some(pending) = session.get::<PendingLogin>(PENDING) else {
        return Ok(redirect!(sessions::create));
    };
    let key = format!("two-factor:{}", pending.user_id);
    if let Err(throttled) = rate_limit::attempt(&key, Limit::per_minute(5)).await? {
        let seconds = std::time::Duration::from(throttled.retry_after()).as_secs().max(1);
        invalid!(code => format!("Too many tries. Please try again in {seconds} seconds."));
    }

    let user = laravel::db::transaction(async |_| {
        let Some(mut user) = User::query()
            .filter(User::id.eq(pending.user_id))
            .lock_for_update()
            .first()
            .await?
            .filter(User::has_two_factor)
        else {
            return Ok(None);
        };
        verify(&mut user, &input).await?;
        Ok(Some(user))
    })
    .await?;
    let Some(user) = user else {
        session.forget(PENDING);
        return Ok(redirect!(sessions::create));
    };

    rate_limit::clear(&key).await?;
    session.forget(PENDING);
    auth.login(&user).remember(pending.remember).await?;

    Ok(Redirect::intended(overview::show, ()))
}

async fn verify(user: &mut User, input: &Challenge) -> laravel::Result<()> {
    if let Some(code) = input.code.as_deref().filter(|code| !code.trim().is_empty()) {
        let Some(secret) = user.two_factor_secret.as_deref().filter(|_| user.has_totp()) else {
            invalid!(code => "Use a passkey to verify your account.");
        };
        let Some(step) = two_factor::verify(secret, code, user.two_factor_last_step, now_seconds()) else {
            invalid!(code => "That code is not valid. Use the newest code from your authenticator app.");
        };
        update!(user {
            two_factor_last_step: Some(step)
        })
        .await?;
    } else if let Some(recovery_code) = input.recovery_code.as_deref() {
        let hash = two_factor::hash_code(recovery_code);
        let mut hashes = user.two_factor_recovery_codes.as_deref().cloned().unwrap_or_default();
        let Some(index) = hashes.iter().position(|stored| *stored == hash) else {
            invalid!(recovery_code => "That recovery code is not valid, or it was used already.");
        };
        hashes.remove(index);
        update!(user {
            two_factor_recovery_codes: Some(hashes)
        })
        .await?;
    } else {
        invalid!(code => "Enter the code from your authenticator app.");
    }

    Ok(())
}

pub fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}
