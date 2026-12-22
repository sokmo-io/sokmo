//! Settings → Security and the authenticator app lifecycle.

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::db;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use crate::config::sokmo::Sokmo;
use crate::http::handlers::remembered_devices;
use crate::http::handlers::two_factor_challenges::now_seconds;
use crate::models::{AuditLog, Passkey, User};
use crate::services::{trusted_devices, two_factor};

#[laravel::input]
#[validate(authenticated)]
pub struct Confirm {
    #[validate(required, max_length(12))]
    pub code: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct Disable {
    #[validate(required)]
    pub password: Password,
}

#[derive(Serialize)]
struct TwoFactor {
    enabled: bool,
    totp: bool,
    must_keep_factor: bool,
    /// Set up but not confirmed yet: the QR code and secret are shown until it is.
    pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    otpauth_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qr_svg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
    recovery_codes_left: usize,
    /// The panel requires it of this user (an owner or admin) and it is not on yet, so the panel
    /// sends them here until it is.
    required: bool,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    session: Session,
    config: Section<Sokmo>,
) -> laravel::Result<Page> {
    let enabled = user.has_two_factor();
    let pending = !user.has_totp() && user.two_factor_secret.is_some();
    let (otpauth_url, qr_svg, secret) = match (&user.two_factor_secret, pending) {
        (Some(secret), true) => {
            let url = two_factor::otpauth_url(secret, &user.email)?;
            (
                Some(url.clone()),
                Some(two_factor::qr_svg(&url)?),
                Some(secret.to_string()),
            )
        }
        _ => (None, None, None),
    };

    head::merge(Head::new().title("Security"));

    Ok(inertia::render(
        "Settings/Security",
        props! {
            passkeys => Passkey::for_user(user.id).await?,
            devices => remembered_devices::list(&user, &session).await?,
            two_factor => TwoFactor {
                enabled,
                totp: user.has_totp(),
                must_keep_factor: config.require_two_factor,
                pending,
                confirmed_at: user.two_factor_confirmed_at,
                otpauth_url,
                qr_svg,
                secret,
                recovery_codes_left: user.two_factor_recovery_codes.as_deref().map_or(0, Vec::len),
                required: config.require_two_factor
                    && !enabled
                    && user
                        .teams()
                        .joined()
                        .find(user.current_team_id)
                        .await?
                        .is_some_and(|membership| membership.join.role.can_manage()),
            },
        },
    ))
}

/// Starts the setup with a new secret. Sign-in does not ask for codes until it is confirmed.
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    db::transaction(async |_| {
        let mut user = user.lock_for_security().await?;
        if user.has_totp() {
            invalid!(code => "Your authenticator app is already set up.");
        }

        update!(user {
            two_factor_secret: Some(two_factor::new_secret()),
            two_factor_confirmed_at: None::<Timestamp>,
            two_factor_last_step: None::<i64>,
        })
        .await?;

        Ok(())
    })
    .await?;

    Ok(redirect!(show))
}

/// Confirm the authenticator and issue fresh recovery codes.
pub async fn confirm(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<Confirm>,
) -> laravel::Result<Response> {
    let (user, codes) = db::transaction(async |_| {
        let mut user = user.lock_for_security().await?;
        let Some(secret) = user.two_factor_secret.as_deref().cloned() else {
            invalid!(code => "Start the setup first.");
        };
        if user.has_totp() {
            invalid!(code => "Your authenticator app is already set up.");
        }
        let Some(step) = two_factor::verify(&secret, &input.code, None, now_seconds()) else {
            invalid!(code => "That code does not match. Check the time on your phone and try the newest code.");
        };

        let (codes, hashes) = two_factor::recovery_codes();
        update!(user {
            two_factor_confirmed_at: laravel::now(),
            two_factor_last_step: Some(step),
            two_factor_recovery_codes: Some(hashes),
        })
        .await?;

        AuditLog::user(&user, "two_factor.enable", &user.email, "succeeded", None).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        Ok((user, codes))
    })
    .await?;
    inertia::flash("recovery_codes", codes)?;
    inertia::flash(
        "success",
        "Two-factor sign-in is on. Keep the recovery codes somewhere safe: they are shown only once.",
    )?;

    trusted_devices::keep_this_session(&session, &user, redirect!(show))
}

/// Remove the authenticator app and revoke its old recovery codes.
pub async fn destroy(
    auth: Auth<User>,
    Authenticated(user): Authenticated<User>,
    session: Session,
    config: Section<Sokmo>,
    Valid(input): Valid<Disable>,
) -> laravel::Result<Response> {
    if auth.validate(&user.email, &input.password).await?.is_none() {
        invalid!(password => "That password is not right.");
    }

    let user = db::transaction(async |_| {
        let mut user = user.lock_for_security().await?;
        if !user.has_totp() {
            invalid!(password => "No authenticator app is enabled.");
        }
        if config.require_two_factor && user.passkey_handle.is_none() {
            invalid!(password => "Add a passkey before turning off your authenticator app.");
        }
        let hashes = if user.passkey_handle.is_some() {
            let (codes, hashes) = two_factor::recovery_codes();
            inertia::flash("recovery_codes", codes)?;
            Some(hashes)
        } else {
            None
        };
        update!(user {
            two_factor_secret: None::<String>,
            two_factor_confirmed_at: None::<Timestamp>,
            two_factor_recovery_codes: hashes,
            two_factor_last_step: None::<i64>,
        })
        .await?;

        AuditLog::user(&user, "two_factor.disable", &user.email, "succeeded", None).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        Ok(user)
    })
    .await?;
    inertia::flash("success", "Authenticator app removed.")?;

    trusted_devices::keep_this_session(&session, &user, redirect!(show))
}
