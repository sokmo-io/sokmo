//! A browser that signed in to an account before keeps its own count of tries for it, so nobody else
//! can use up the tries of the owner. It is no sign-in: the password is asked as always.

use laravel::cookie::{Cookie, SameSite};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::services::trusted_devices::is_secure;

/// Accounts that one browser remembers. The oldest goes first.
const ACCOUNTS: usize = 5;
const DAYS: i64 = 365;

/// Encrypted like every cookie of the panel, so nobody can make one.
#[derive(Default, Serialize, Deserialize)]
struct Known {
    browser: String,
    accounts: Vec<String>,
}

fn cookie_name() -> &'static str {
    if is_secure() {
        "__Host-sokmo_known"
    } else {
        "sokmo_known"
    }
}

fn account(email: &str) -> String {
    hex::encode(&Sha256::digest(email.trim().to_lowercase())[..16])
}

fn read(request: &Request) -> Option<Known> {
    serde_json::from_str(&request.cookie(cookie_name())?).ok()
}

/// The browser's own name for its count, when it signed in to this account before.
pub fn id(request: &Request, email: &str) -> Option<String> {
    let known = read(request)?;
    known.accounts.contains(&account(email)).then_some(known.browser)
}

/// Notes the account that just signed in here.
pub fn remember(request: &Request, email: &str) -> laravel::Result<Cookie> {
    let mut known = read(request).unwrap_or_else(|| Known {
        browser: laravel::str::random(32),
        accounts: vec![],
    });
    let account = account(email);
    known.accounts.retain(|known| *known != account);
    known.accounts.push(account);
    let more = known.accounts.len().saturating_sub(ACCOUNTS);
    known.accounts.drain(..more);
    let cookie = Cookie::new(cookie_name(), serde_json::to_string(&known)?)
        .path("/")
        .secure(is_secure())
        .http_only(true)
        .same_site(SameSite::Lax)
        .max_age(DAYS.days());
    Ok(match laravel::config().session.domain {
        Some(_) => cookie.domain(""),
        None => cookie,
    })
}
