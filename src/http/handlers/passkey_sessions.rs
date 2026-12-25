use laravel::auth::Auth;
use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};
use serde_json::{Value, json};

use crate::http::handlers::two_factor_challenges::{PENDING, PendingLogin};
use crate::models::{AuditLog, Passkey, User};
use crate::services::{passkeys, trusted_devices};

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
    /// "Stay signed in" on the sign-in page. As a second factor, the password form already said.
    #[serde(default)]
    remember: bool,
}

pub async fn create(session: Session, Valid(input): Valid<Options>) -> laravel::Result<Json<Value>> {
    let expected = if input.second_factor {
        let Some((pending, _)) = PendingLogin::find(&session).await? else {
            invalid!(passkey => "Sign in with your password again.");
        };
        Some(pending.user_id)
    } else {
        None
    };
    Ok(Json(passkeys::authentication(&session, expected).await?))
}

pub async fn store(auth: Auth<User>, input: ValidRequest<Assertion>) -> laravel::Result<Response> {
    let (input, request) = input.into_parts();
    let session = request.session()?;
    let assertion = passkeys::identify(session, &input.credential).await?;
    let pending = if let Some(id) = assertion.expected {
        let pending = PendingLogin::find(session).await?.map(|(login, _)| login);
        let Some(pending) = pending.filter(|login| login.user_id == id) else {
            invalid!(passkey => "Sign in with your password again.");
        };
        Some(pending)
    } else {
        None
    };
    let remember = pending.as_ref().map_or(input.remember, |login| login.remember);

    let user = verify(assertion, true, |user| {
        pending.as_ref().is_none_or(|login| login.is_valid_for(user))
    })
    .await?;

    session.forget(PENDING);
    trusted_devices::sign_in(&auth, &request, &user, remember).await
}

/// Checks the signature and returns the passkey's owner, if `allows` agrees under the lock. Only a
/// sign-in goes in the Diary.
pub async fn verify(
    assertion: passkeys::Assertion,
    signs_in: bool,
    allows: impl Fn(&User) -> bool,
) -> laravel::Result<User> {
    let limit = format!("passkey:{}", assertion.handle);
    if rate_limit::attempt(&limit, Limit::per_hour(20)).await?.is_err() {
        invalid!(passkey => "Too many attempts. Please try again later.");
    }

    db::transaction(async |_| {
        let Some(user) = User::query()
            .filter(User::passkey_handle.eq(assertion.handle))
            .lock_for_update()
            .first()
            .await?
            .filter(|user| assertion.expected.is_none_or(|id| user.id == id) && allows(user))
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
        // Not in the Diary of a team they left.
        if signs_in && user.teams().joined().find(user.current_team_id).await?.is_some() {
            AuditLog::user(&user, "login", "", "succeeded", Some(json!({"method": "passkey"}))).await?;
        }
        Ok(user)
    })
    .await
}
