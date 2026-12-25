//! "Confirm it's you" before a sensitive action, when the last proof is too old.

use laravel::prelude::*;

use crate::http::handlers::two_factor_challenges::now_seconds;
use crate::models::User;

/// How long a password, code or passkey counts for sensitive actions.
pub const VALID_FOR_SECONDS: u64 = 15 * 60;

/// On a refusal, lists how this user can confirm. The panel opens its dialog when it sees it.
pub const HEADER: &str = "x-sokmo-confirm";

const CONFIRMED_AT: &str = "security.confirmed_at";

pub fn record(session: &Session) {
    session.put(CONFIRMED_AT, now_seconds());
}

pub fn forget(session: &Session) {
    session.forget(CONFIRMED_AT);
}

pub fn is_recent(session: &Session) -> bool {
    session.get::<u64>(CONFIRMED_AT).is_some_and(|at| {
        now_seconds()
            .checked_sub(at)
            .is_some_and(|elapsed| elapsed <= VALID_FOR_SECONDS)
    })
}

pub fn require(session: &Session, user: &User) -> laravel::Result<()> {
    if is_recent(session) {
        return Ok(());
    }
    let mut methods = vec!["password"];
    if user.has_totp() {
        methods.push("code");
    }
    if user.passkey_handle.is_some() {
        methods.push("passkey");
    }
    Err(laravel::abort(423).with_header(HEADER, methods.join(" ")))
}
