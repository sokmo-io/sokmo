use laravel::auth::Auth;
use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::http::handlers::overview;
use crate::http::handlers::two_factor_challenges::{PENDING, PendingLogin};
use crate::models::{AuditLog, Passkey, User};
use crate::services::passkeys;

#[laravel::input]
#[validate(anyone)]
pub struct Options {
    #[serde(default)]
    second_factor: bool,
}

#[laravel::input]
#[validate(anyone)]
pub struct Assertion {
    #[validate(required, max_length(65536))]
    credential: String,
}

pub async fn create(session: Session, Valid(input): Valid<Options>) -> laravel::Result<Json<Value>> {
    let expected = if input.second_factor {
        let Some(pending) = session.get::<PendingLogin>(PENDING) else {
            invalid!(passkey => "Sign in with your password again.");
        };
        Some(pending.user_id)
    } else {
        None
    };
    Ok(Json(passkeys::authentication(&session, expected).await?))
}

pub async fn store(auth: Auth<User>, session: Session, Valid(input): Valid<Assertion>) -> laravel::Result<Redirect> {
    let assertion = passkeys::identify(&session, &input.credential).await?;
    let remember = if let Some(id) = assertion.expected {
        let Some(pending) = session.get::<PendingLogin>(PENDING).filter(|login| login.user_id == id) else {
            invalid!(passkey => "Sign in with your password again.");
        };
        pending.remember
    } else {
        false
    };

    let limit = format!("passkey:{}", assertion.handle);
    if rate_limit::attempt(&limit, Limit::per_hour(20)).await?.is_err() {
        invalid!(passkey => "Too many attempts. Please try again later.");
    }

    let user = db::transaction(async |_| {
        let Some(user) = User::query()
            .filter(User::passkey_handle.eq(assertion.handle))
            .lock_for_update()
            .first()
            .await?
            .filter(|user| assertion.expected.is_none_or(|id| user.id == id))
        else {
            invalid!(passkey => passkeys::INVALID);
        };
        let Some(mut key) = Passkey::query()
            .filter(Passkey::user_id.eq(user.id) & Passkey::credential_id.eq(&assertion.id))
            .lock_for_update()
            .first()
            .await?
        else {
            invalid!(passkey => passkeys::INVALID);
        };
        let credential = assertion.verify(&key.credential)?;
        update!(key {
            credential,
            last_used_at: laravel::now()
        })
        .await?;
        AuditLog::user(
            &user,
            "login",
            &user.email,
            "succeeded",
            Some(json!({"method": "passkey"})),
        )
        .await?;
        Ok(user)
    })
    .await?;

    session.forget(PENDING);
    auth.login(&user).remember(remember).await?;
    Ok(Redirect::intended(overview::show, ()))
}
