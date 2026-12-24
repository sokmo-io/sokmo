use laravel::prelude::*;

use crate::actions::database_programs;
use crate::models::{Server, ServerPolicy, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct NewServerDatabase {
    #[validate(required, max_length(16))]
    pub kind: String,
    #[validate(required, max_length(16))]
    pub version: String,
}

/// Installs a database program. The page shows how it goes.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<NewServerDatabase>,
) -> laravel::Result<Redirect> {
    Box::pin(database_programs::install(&user, &server, &input.kind, &input.version)).await?;
    Ok(redirect!(super::servers::show, &server, "databases"))
}
