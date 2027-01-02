use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Inertia, Page};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit, Quota, TooManyAttempts};
use laravel::validation::{ValidRequest, invalid};

use crate::http::handlers::two_factor_challenges::{self, PendingLogin};
use crate::models::User;
use crate::services::{known_browsers, passwords, trusted_devices};

/// Sign-in attempts per email and client IP. One IPv6 customer has a whole /64, so that counts as one.
const LOGIN_PER_CLIENT: Limit = Limit::per_minute(5);

/// Sign-in attempts per email from all IPs together. Someone who fails this often on purpose
/// can keep the owner out of a new browser for a while, so it stays well above what a person
/// mistyping reaches. A browser that signed in to the account before counts for itself.
const LOGIN_PER_EMAIL: Limit = Limit::per_hour(20);

/// Failed sign-ins from one network, for all emails together. An office behind one address has room
/// for 30 people who mistype in the same minute, and for 200 in an hour.
const FAILED_PER_NETWORK: [(&str, Limit); 2] = [("minute", Limit::per_minute(30)), ("hour", Limit::per_hour(200))];

/// All sign-ins from one network, as each costs the panel a slow password check.
const LOGIN_PER_NETWORK: Limit = Limit::per_minute(60);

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
    // These limits count before the password is checked, so parallel guesses cannot slip past.
    // Per email and IP first: one client guessing stops there without using up the email's
    // limit. The per-email limit then caps guessing one account from many IPs. Both are keyed by
    // the email as typed, whether or not an account has it, and give the same message, so the
    // limits do not tell which emails have accounts.
    let email = form.email.trim();
    let network = request.ip_network();
    let known = known_browsers::id(&request, email);
    let failed = FAILED_PER_NETWORK.map(|(span, limit)| (format!("login-failed-{span}:{network}"), limit));
    let keys = match &known {
        Some(browser) => per_browser(browser, email).into(),
        None => vec![
            (per_client(email, &network), LOGIN_PER_CLIENT),
            (format!("login-network:{network}"), LOGIN_PER_NETWORK),
            (per_email(email), LOGIN_PER_EMAIL),
        ],
    };
    if known.is_none() {
        for (key, limit) in &failed {
            within(rate_limit::check(key, *limit).await?)?;
        }
    }
    for (key, limit) in &keys {
        within(rate_limit::attempt(key, *limit).await?)?;
    }

    let Some(user) = passwords::check(email, &form.password).await? else {
        for (key, limit) in &failed {
            rate_limit::hit(key, *limit).await?;
        }
        invalid!(email => "The email or password is not right. Check both and try again.");
    };
    // Only this client's count is cleared. The per-email count stays, so the owner signing in
    // does not hand someone guessing from elsewhere a fresh allowance.
    rate_limit::clear(&keys[0].0).await?;

    if user.has_two_factor() {
        let session = request.session()?;
        session.regenerate()?;
        session.forget(crate::services::passkeys::AUTHENTICATION);
        session.put(two_factor_challenges::PENDING, PendingLogin::new(&user, form.remember));

        return Ok(redirect!(two_factor_challenges::create).into_response());
    }

    trusted_devices::sign_in(&auth, &request, &user, form.remember).await
}

/// After a new password from the panel's server, the wrong tries of before keep the person out no longer. What
/// a network has for all accounts together stays. The password is new by now, so an error only means a wait.
pub async fn forget_tries(request: &Request, email: &str) {
    let mut keys = vec![per_email(email), per_client(email, &request.ip_network())];
    if let Some(browser) = known_browsers::id(request, email) {
        keys.extend(per_browser(&browser, email).map(|(key, _)| key));
    }
    for key in keys {
        if let Err(error) = rate_limit::clear(&key).await {
            tracing::error!(%error, "the wrong tries of before a rescue still count");
        }
    }
}

/// The counts of a browser that signed in to this account before.
fn per_browser(browser: &str, email: &str) -> [(String, Limit); 2] {
    [
        (format!("login-known:{browser}|{email}"), LOGIN_PER_CLIENT),
        (format!("login-known-hour:{browser}|{email}"), LOGIN_PER_EMAIL),
    ]
}

fn per_client(email: &str, network: &str) -> String {
    format!("login:{email}|{network}")
}

fn per_email(email: &str) -> String {
    format!("login-email:{email}")
}

fn within(outcome: Result<Quota, TooManyAttempts>) -> laravel::Result<()> {
    if let Err(throttled) = outcome {
        let seconds = std::time::Duration::from(throttled.retry_after()).as_secs().max(1);
        invalid!(email => format!("Too many login attempts. Please try again in {}.", crate::support::seconds(seconds)));
    }
    Ok(())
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
