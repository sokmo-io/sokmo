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
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::sokmo::Sokmo;
use crate::http::handlers::remembered_devices;
use crate::http::handlers::two_factor_challenges::now_seconds;
use crate::models::{AuditLog, Passkey, User};
use crate::services::{confirmation, trusted_devices, two_factor, wanted_page};
use crate::support::user_agent;

/// How long a setup waits for its first code.
const SETUP_FOR_SECONDS: u64 = 15 * 60;

/// The session key for the setup that this browser started.
const SETUP: &str = "two_factor.setup";

#[derive(Serialize, Deserialize)]
struct Setup {
    secret_hash: String,
    started_at: u64,
}

impl Setup {
    fn start(session: &Session, secret: &str) {
        let setup = Self {
            secret_hash: hex::encode(Sha256::digest(secret)),
            started_at: now_seconds(),
        };
        session.put(SETUP, setup);
    }

    /// The secret that waits for its first code, only in the browser that started the setup, and the seconds
    /// that it still waits.
    fn waiting<'a>(session: &Session, user: &'a User) -> Option<(&'a String, u64)> {
        let secret = user.two_factor_secret.as_deref().filter(|_| !user.has_totp())?;
        let setup = session.get::<Self>(SETUP)?;
        let waited = now_seconds().checked_sub(setup.started_at)?;
        let left = SETUP_FOR_SECONDS.checked_sub(waited)?;
        (setup.secret_hash == hex::encode(Sha256::digest(secret))).then_some((secret, left))
    }
}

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

/// The session value with the person whose second factors went with a new password from the panel's server.
pub const REMOVED: &str = "second_factor_removed";

#[derive(Serialize)]
struct TwoFactor {
    enabled: bool,
    totp: bool,
    must_keep_factor: bool,
    /// Set up but not confirmed yet: the QR code and secret are shown until it is.
    pending: bool,
    /// Set up in this browser, but the last confirmation is too old to show the secret again.
    paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_at: Option<Timestamp>,
    /// How long the page still shows the QR code. Seconds, because the clock of the computer can be wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_seconds_left: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    otpauth_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qr_svg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
    recovery_codes_left: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_version: Option<String>,
    /// The panel requires it of this user (an owner or admin) and it is not on yet, so the panel
    /// sends them here until it is.
    required: bool,
    /// The page to go on to: while it is required, and once after it was turned on.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// The link of `sokmo-rescue` removed them in this browser, and there is no new one yet.
    removed: bool,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    session: Session,
    config: Section<Sokmo>,
    request: Request,
) -> laravel::Result<Page> {
    let enabled = user.has_two_factor();
    let required = config.require_two_factor
        && !enabled
        && user
            .teams()
            .joined()
            .find(user.current_team_id)
            .await?
            .is_some_and(|membership| membership.join.role.can_manage());
    let next = if required {
        Some(wanted_page::wait(&session, user.id))
    } else {
        wanted_page::take(&session, user.id).filter(|_| enabled)
    };
    if enabled {
        session.forget(REMOVED);
    }
    let removed = session.get::<u64>(REMOVED) == Some(user.id);
    let waiting = Setup::waiting(&session, &user);
    let paused = waiting.is_some() && !confirmation::is_recent(&session);
    let waiting = waiting.filter(|_| !paused);
    let pending = waiting.is_some();
    let setup_seconds_left = waiting.map(|(_, left)| left);
    let (otpauth_url, qr_svg, secret) = match waiting {
        Some((secret, _)) => {
            let url = two_factor::otpauth_url(secret, &user.email)?;
            (
                Some(url.clone()),
                Some(two_factor::qr_svg(&url)?),
                Some(secret.to_string()),
            )
        }
        None => (None, None, None),
    };

    head::merge(Head::new().title("Security"));

    // One step without the menu, until the second factor is on and its recovery codes are saved.
    let page = if next.is_some() {
        "Auth/SecondFactor"
    } else {
        "Settings/Security"
    };
    Ok(inertia::render(
        page,
        props! {
            passkeys => Passkey::for_user(user.id).await?,
            devices => remembered_devices::list(&user, &session).await?,
            two_factor => TwoFactor {
                enabled,
                removed,
                totp: user.has_totp(),
                must_keep_factor: config.require_two_factor,
                pending,
                paused,
                confirmed_at: user.two_factor_confirmed_at,
                setup_seconds_left,
                otpauth_url,
                qr_svg,
                secret,
                recovery_codes_left: user.two_factor_recovery_codes.as_deref().map_or(0, Vec::len),
                recovery_version: enabled.then(|| recovery_codes::version(&user)),
                required,
                next,
            },
            this_device => user_agent::device_name(request.header("user-agent").unwrap_or_default()),
        },
    ))
}

/// Starts the setup with a new secret. Sign-in does not ask for codes until it is confirmed.
pub async fn store(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Redirect> {
    let secret = two_factor::new_secret();
    db::transaction(async |_| {
        let mut user = user.lock_for_security().await?;
        if user.has_totp() {
            invalid!(code => "Your authenticator app is already set up.");
        }

        update!(user {
            two_factor_secret: Some(secret.as_str()),
            two_factor_confirmed_at: None::<Timestamp>,
            two_factor_last_step: None::<i64>,
        })
        .await?;

        Ok(())
    })
    .await?;
    Setup::start(&session, &secret);

    Ok(redirect!(show))
}

/// Shows the setup of this browser again. The confirmation before it is all that was missing.
pub async fn resume(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Redirect> {
    if Setup::waiting(&session, &user).is_none() {
        invalid!(code => "This setup has ended. Start it again.");
    }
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
        if user.has_totp() {
            invalid!(code => "Your authenticator app is already set up.");
        }
        let Some(secret) = Setup::waiting(&session, &user).map(|(secret, _)| secret.clone()) else {
            invalid!(code => "This setup has ended. Start it again.");
        };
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

        AuditLog::user(&user, "two_factor.enable", "", "succeeded", None).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        Ok((user, codes))
    })
    .await?;
    session.forget(SETUP);
    inertia::flash("recovery_codes", codes)?;
    inertia::flash(
        "success",
        "Two-factor sign-in is on. Keep the recovery codes somewhere safe: they are shown only once.",
    )?;

    trusted_devices::keep_this_session(&session, &user, redirect!(show))
}

pub mod recovery_codes {
    use super::*;

    #[laravel::input]
    #[validate(authenticated)]
    pub struct Replacement {
        #[validate(required, max_length(64))]
        recovery_version: String,
    }

    // Bind the page to the unused set without exposing a verifier for the last code.
    pub(super) fn version(user: &User) -> String {
        let mut version = Sha256::new().chain_update(trusted_devices::credentials_hash(user));
        if let Some(hashes) = user.two_factor_recovery_codes.as_deref() {
            for hash in hashes {
                version.update(hash);
            }
        }
        hex::encode(version.finalize())
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        Valid(input): Valid<Replacement>,
    ) -> laravel::Result<Redirect> {
        let codes = db::transaction(async |_| {
            let mut user = user.lock_for_security().await?;
            if !user.has_two_factor() {
                invalid!(recovery_version => "There is no second factor. Turn on two-factor sign-in first.");
            }
            if input.recovery_version != version(&user) {
                invalid!(recovery_version => "Your sign-in changed since this page was opened. Check it, then try again.");
            }

            let (codes, hashes) = two_factor::recovery_codes();
            update!(user {
                two_factor_recovery_codes: Some(hashes)
            })
            .await?;
            AuditLog::user(&user, "two_factor.recovery_codes", "", "succeeded", None).await?;
            Ok(codes)
        })
        .await?;
        inertia::flash("recovery_codes", codes)?;
        inertia::flash("success", "Your recovery codes have been replaced.")?;
        Ok(redirect!(super::show))
    }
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

        AuditLog::user(&user, "two_factor.disable", "", "succeeded", None).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        Ok(user)
    })
    .await?;
    inertia::flash("success", "Authenticator app removed.")?;

    trusted_devices::keep_this_session(&session, &user, redirect!(show))
}
