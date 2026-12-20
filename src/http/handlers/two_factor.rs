//! Settings → Security: turn two-factor sign-in on (scan, confirm with a code, keep the recovery
//! codes) or off (with the password).

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use crate::config::sokmo::Sokmo;
use crate::http::handlers::two_factor_challenges::now_seconds;
use crate::models::{AuditLog, User};
use crate::services::two_factor;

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

pub async fn show(Authenticated(user): Authenticated<User>, config: Section<Sokmo>) -> laravel::Result<Page> {
    let enabled = user.has_two_factor();
    let pending = !enabled && user.two_factor_secret.is_some();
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
            two_factor => TwoFactor {
                enabled,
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
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    if user.has_two_factor() {
        invalid!(code => "Two-factor sign-in is already on.");
    }

    update!(user {
        two_factor_secret: Some(two_factor::new_secret()),
        two_factor_confirmed_at: None::<Timestamp>,
        two_factor_recovery_codes: None::<Vec<String>>,
        two_factor_last_step: None::<i64>,
    })
    .await?;

    Ok(redirect!(show))
}

/// Turns two-factor sign-in on once a code from the app matches, and shows the recovery codes once.
pub async fn confirm(
    Authenticated(mut user): Authenticated<User>,
    Valid(input): Valid<Confirm>,
) -> laravel::Result<Redirect> {
    let Some(secret) = user.two_factor_secret.as_deref().cloned() else {
        invalid!(code => "Start the setup first.");
    };
    if user.has_two_factor() {
        invalid!(code => "Two-factor sign-in is already on.");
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
    inertia::flash("recovery_codes", codes)?;
    inertia::flash(
        "success",
        "Two-factor sign-in is on. Keep the recovery codes somewhere safe: they are shown only once.",
    )?;

    Ok(redirect!(show))
}

/// Turns two-factor sign-in off, after checking the password.
pub async fn destroy(
    auth: Auth<User>,
    Authenticated(mut user): Authenticated<User>,
    Valid(input): Valid<Disable>,
) -> laravel::Result<Redirect> {
    if auth.validate(&user.email, &input.password).await?.is_none() {
        invalid!(password => "That password is not right.");
    }

    update!(user {
        two_factor_secret: None::<String>,
        two_factor_confirmed_at: None::<Timestamp>,
        two_factor_recovery_codes: None::<Vec<String>>,
        two_factor_last_step: None::<i64>,
    })
    .await?;

    AuditLog::user(&user, "two_factor.disable", &user.email, "succeeded", None).await?;
    inertia::flash("success", "Two-factor sign-in is off.")?;

    Ok(redirect!(show))
}
