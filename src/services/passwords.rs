//! Checks a password at sign-in. `Auth::validate` does the same and counts the tries by itself, for one email in
//! one network. That count cannot be turned off and does not know a browser that signed in before, so somebody
//! else's guesses in the same network would keep the owner out. Sign-in has its own limits for both cases.

use laravel::db;
use laravel::hash::{self, Password};
use laravel::model::update;

use crate::models::User;

/// The account with this email, if the password is right. A wrong answer takes as long without an account.
pub async fn check(email: &str, password: &Password) -> laravel::Result<Option<User>> {
    let user = User::query().filter(User::email.eq(email)).first().await?;
    let Some(user) = user else {
        hash::make(password).await?;
        return Ok(None);
    };
    if !hash::needs_rehash(&user.password) {
        return Ok(hash::check(password, &user.password).await.then_some(user));
    }
    // The stored hash is from another BCRYPT_ROUNDS, and may be faster to check.
    let (right, hashed) = tokio::join!(hash::check(password, &user.password), hash::make(password));
    let hashed = hashed?;
    if !right {
        return Ok(None);
    }
    db::transaction(async |_| {
        let mut now = user.lock_for_security().await?;
        if now.password.as_str() == user.password.as_str() {
            update!(now {
                password: hashed.clone()
            })
            .await?;
        }
        Ok(now)
    })
    .await
    .map(Some)
}
