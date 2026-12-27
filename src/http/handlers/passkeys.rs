use laravel::config::Section;
use laravel::db;
use laravel::hash::Password;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::Value;

use crate::config::sokmo::Sokmo;
use crate::http::handlers::two_factor;
use crate::models::{AuditLog, Passkey, User};
use crate::services::{passkeys, trusted_devices, two_factor::recovery_codes};

const MAX_PASSKEYS: usize = 10;

#[laravel::input]
#[validate(authenticated)]
pub struct Registration {
    #[validate(required, max_length(80))]
    name: String,
    #[validate(required, max_length(65536))]
    credential: String,
}

pub async fn create(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Json<Value>> {
    let keys = Passkey::for_user(user.id).await?;
    if keys.len() >= MAX_PASSKEYS {
        invalid!(passkey => "You can have up to 10 passkeys.");
    }
    let options = passkeys::registration(&session, &user, keys).await?;
    Ok(Json(options))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<Registration>,
) -> laravel::Result<Response> {
    // Without a `Referer` a refusal would go back to the page that was loaded last, which does not show it.
    session.put("_previous.url", route!(two_factor::show)?);
    let (handle, id, key) = passkeys::register(&session, user.id, &input.credential).await?;
    let user = save(&user, handle, input.name, id, key).await?;
    inertia::flash("success", "Passkey added.")?;
    trusted_devices::keep_this_session(&session, &user, redirect!(two_factor::show))
}

#[laravel::input]
#[validate(authenticated)]
pub struct Rename {
    #[validate(required, max_length(80))]
    name: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct Remove {
    #[validate(required, current_password)]
    pub password: Password,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut passkey: Passkey,
    Valid(input): Valid<Rename>,
) -> laravel::Result<Redirect> {
    if passkey.user_id != user.id {
        return Err(laravel::abort(404));
    }
    update!(passkey { name: input.name }).await?;

    Ok(redirect!(two_factor::show))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    passkey: Passkey,
    session: Session,
    config: Section<Sokmo>,
    Valid(_input): Valid<Remove>,
) -> laravel::Result<Response> {
    let user = db::transaction(async |_| {
        let mut user = user.lock_for_security().await?;
        let key = Passkey::query()
            .filter(Passkey::user_id.eq(user.id) & Passkey::id.eq(passkey.id))
            .first_or_fail()
            .await?;
        let name = key.name.clone();
        key.delete().await?;
        if !Passkey::query().filter(Passkey::user_id.eq(user.id)).exists().await? {
            if !user.has_totp() {
                if config.require_two_factor {
                    invalid!(password => "Add another passkey or set up an authenticator app first.");
                }
                update!(user {
                    two_factor_recovery_codes: None::<Vec<String>>
                })
                .await?;
            }
            update!(user {
                passkey_handle: None::<Uuid>
            })
            .await?;
        }
        AuditLog::user(&user, "passkey.remove", &name, "succeeded", None).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        Ok(user)
    })
    .await?;

    inertia::flash("success", "Passkey removed.")?;
    trusted_devices::keep_this_session(&session, &user, redirect!(two_factor::show))
}

async fn save(
    user: &User,
    handle: Uuid,
    name: String,
    credential_id: String,
    credential: Value,
) -> laravel::Result<User> {
    db::transaction(async |_| {
        let mut user = user.lock_for_security().await?;
        if user.passkey_handle.is_some_and(|current| current != handle) {
            invalid!(passkey => "Your passkeys changed. Please start again.");
        }
        if Passkey::query().filter(Passkey::user_id.eq(user.id)).count().await? >= MAX_PASSKEYS as u64 {
            invalid!(passkey => "You can have up to 10 passkeys.");
        }
        if Passkey::query()
            .filter(Passkey::credential_id.eq(&credential_id))
            .exists()
            .await?
        {
            invalid!(passkey => "That passkey is already registered.");
        }
        if !user.has_two_factor() {
            let (codes, hashes) = recovery_codes();
            update!(user {
                two_factor_recovery_codes: Some(hashes)
            })
            .await?;
            inertia::flash("recovery_codes", codes)?;
        }
        update!(user {
            passkey_handle: Some(handle)
        })
        .await?;
        let key = create!(Passkey {
            user_id: user.id,
            name,
            credential_id,
            credential
        })
        .await?;
        AuditLog::user(&user, "passkey.add", &key.name, "succeeded", None).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        Ok(user)
    })
    .await
}
