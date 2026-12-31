//! The answer for a server that was in Sokmo before: connect it again. "Use another server" is in `found_programs`.

use laravel::prelude::*;

use super::found_programs::{answered, waiting};
use crate::actions::{found_programs, sokmo_before};
use crate::models::{Server, ServerPolicy, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Reconnect {
    /// The fingerprint of the old key that the page was about.
    #[validate(required, max_length(64))]
    key: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<Reconnect>,
) -> laravel::Result<Redirect> {
    let started = laravel::db::transaction(async |_| {
        let mut current = waiting(&server).await?;
        sokmo_before::agree(&user, &mut current, &input.key).await?;
        // The programs on it are the next question.
        if current.needs_an_answer() {
            return Ok(false);
        }
        found_programs::start_when_ready(current).await
    })
    .await?;
    answered(&server, started).await
}
