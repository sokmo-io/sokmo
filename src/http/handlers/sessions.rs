use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Inertia, Page};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::{ValidRequest, invalid};

use crate::http::handlers::two_factor_challenges::{self, PendingLogin};
use crate::models::User;
use crate::services::trusted_devices;

/// Sign-in attempts per email and client IP. One IPv6 customer has a whole /64, so that counts as one.
const LOGIN_PER_CLIENT: Limit = Limit::per_minute(5);

/// Sign-in attempts per email from all IPs together. Someone who fails this often on purpose
/// can keep the owner out for a while, so it stays well above what a person mistyping reaches.
const LOGIN_PER_EMAIL: Limit = Limit::per_hour(20);

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

#[laravel::auth::page(login)]
pub async fn create() -> Page {
    head::merge(Head::new().title("Sign in"));

    inertia::render("Auth/Login", ())
}

/// Checks the password. An owner with two-factor sign-in on is not signed in yet: the session
/// remembers who they are for the code page.
pub async fn store(auth: Auth<User>, login: ValidRequest<Login>) -> laravel::Result<Response> {
    let (form, request) = login.into_parts();
    // Both limits count before the password is checked, so parallel guesses cannot slip past.
    // Per email and IP first: one client guessing stops there without using up the email's
    // limit. The per-email limit then caps guessing one account from many IPs. Both are keyed by
    // the email as typed, whether or not an account has it, and give the same message, so the
    // limits do not tell which emails have accounts.
    let email = form.email.trim();
    let keys = [
        (format!("login:{email}|{}", request.ip_network()), LOGIN_PER_CLIENT),
        (format!("login-email:{email}"), LOGIN_PER_EMAIL),
    ];
    for (key, limit) in &keys {
        if let Err(throttled) = rate_limit::attempt(key, *limit).await? {
            let seconds = std::time::Duration::from(throttled.retry_after()).as_secs().max(1);
            invalid!(email => format!("Too many login attempts. Please try again in {}.", crate::support::seconds(seconds)));
        }
    }

    let Some(user) = auth.validate(&form.email, &form.password).await? else {
        invalid!(email => "These credentials do not match our records.");
    };
    // Only this client's count is cleared. The per-email count stays, so the owner signing in
    // does not hand someone guessing from elsewhere a fresh allowance.
    rate_limit::clear(&keys[0].0).await?;

    if user.has_two_factor() {
        let session = request.session()?;
        session.regenerate()?;
        session.forget(crate::services::passkeys::AUTHENTICATION);
        session.put(
            two_factor_challenges::PENDING,
            PendingLogin {
                user_id: user.id,
                remember: form.remember,
                challenge_id: laravel::str::random(32),
                failures: 0,
            },
        );

        return Ok(redirect!(two_factor_challenges::create).into_response());
    }

    trusted_devices::sign_in(&auth, &request, &user, form.remember).await
}

/// Signs out this browser, and forgets it if it was remembered.
pub async fn destroy(
    auth: Auth<User>,
    Authenticated(user): Authenticated<User>,
    session: Session,
    inertia: Inertia,
) -> laravel::Result<Response> {
    trusted_devices::forget_current(&session, &user).await?;
    end(&auth, &inertia).await
}

/// Ends this session and drops the device cookie with it.
pub async fn end(auth: &Auth<User>, inertia: &Inertia) -> laravel::Result<Response> {
    auth.logout().await?;

    inertia.clear_history();

    Ok(trusted_devices::without_cookie(redirect!(create)))
}
