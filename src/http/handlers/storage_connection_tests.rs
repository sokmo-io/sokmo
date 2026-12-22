use laravel::inertia;
use laravel::prelude::*;

use crate::actions::storage;
use crate::http::handlers::storage_connections;
use crate::models::{StorageConnection, StorageConnectionPolicy, User};
use crate::services::public_http::Resolver;

/// Tests the saved connection. Why it failed shows on its row.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    storage_connection: StorageConnection,
    resolver: Inject<Resolver>,
) -> laravel::Result<Redirect> {
    user.authorize(StorageConnectionPolicy::update, &storage_connection)
        .await?;

    let name = &storage_connection.name;
    match Box::pin(storage::test(&user, &storage_connection, &resolver)).await? {
        Some(Ok(())) => inertia::flash(
            "success",
            format!("{name} works. Sokmo can write, read and delete there."),
        )?,
        Some(Err(_)) => inertia::flash(
            "error",
            format!("The test of {name} failed. The reason is in the list."),
        )?,
        None => inertia::flash("error", format!("{name} changed during the test. Test it again."))?,
    }

    Ok(redirect!(storage_connections::index))
}
