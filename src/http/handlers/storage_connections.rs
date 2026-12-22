//! Settings → Storage: the buckets the team connected.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use crate::actions::storage::{self, Destination};
use crate::models::{AuditLog, StorageConnection, StorageConnectionPolicy, User};
use crate::services::public_http::Resolver;

#[derive(Serialize)]
struct ConnectionRow {
    id: Uuid,
    name: String,
    endpoint: String,
    region: String,
    bucket: String,
    prefix: Option<String>,
    /// The end of the access key, never the key.
    key_hint: Option<String>,
    tested_at: Option<Timestamp>,
    test_error: Option<String>,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(StorageConnectionPolicy::view_any, ()).await?;

    let connections: Vec<ConnectionRow> = StorageConnection::query()
        .filter(StorageConnection::team_id.eq(user.current_team_id))
        .order_by(StorageConnection::id)
        .get()
        .await?
        .into_iter()
        .map(|connection| ConnectionRow {
            key_hint: connection.keys.hint(),
            id: connection.public_id,
            name: connection.name,
            endpoint: connection.endpoint,
            region: connection.region,
            bucket: connection.bucket,
            prefix: connection.prefix,
            tested_at: connection.tested_at,
            test_error: connection.test_error,
        })
        .collect();
    let can_manage = user.can(StorageConnectionPolicy::create, ()).await?;

    head::merge(Head::new().title("Storage"));

    Ok(inertia::render("Settings/Storage", props! { connections, can_manage }))
}

#[laravel::input]
#[validate(authorize(StorageConnectionPolicy::create))]
pub struct NewConnection {
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(required, max_length(255))]
    pub endpoint: String,
    #[validate(required, max_length(64))]
    pub region: String,
    #[validate(required, max_length(63))]
    pub bucket: String,
    #[validate(max_length(200))]
    pub prefix: Option<String>,
    #[validate(required, max_length(256))]
    pub access_key: String,
    #[validate(required, max_length(256))]
    pub secret_key: String,
}

/// Saves the connection, then tests it. One that fails stays, so nobody types the keys again.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    resolver: Inject<Resolver>,
    Valid(input): Valid<NewConnection>,
) -> laravel::Result<Redirect> {
    let checked = Destination {
        endpoint: input.endpoint,
        region: input.region,
        bucket: input.bucket,
        prefix: input.prefix,
        access_key: Some(input.access_key),
        secret_key: Some(input.secret_key),
    }
    .check(None)?;

    let connection = create!(StorageConnection {
        team_id: user.current_team_id,
        name: input.name.trim(),
        endpoint: checked.endpoint,
        region: checked.region,
        bucket: checked.bucket,
        prefix: checked.prefix,
        keys: checked.keys,
    })
    .await?;
    AuditLog::user(
        &user,
        "storage.create",
        &connection.name,
        "succeeded",
        Some(json!({ "endpoint": connection.endpoint, "bucket": connection.bucket })),
    )
    .await?;

    flash_test(&user, &connection, &resolver, "Added").await?;

    Ok(redirect!(index))
}

/// The whole form. Empty keys keep the saved ones.
#[laravel::input]
#[validate(authorize(StorageConnectionPolicy::update, route))]
pub struct ConnectionChanges {
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(required, max_length(255))]
    pub endpoint: String,
    #[validate(required, max_length(64))]
    pub region: String,
    #[validate(required, max_length(63))]
    pub bucket: String,
    #[validate(max_length(200))]
    pub prefix: Option<String>,
    #[validate(max_length(256))]
    pub access_key: Option<String>,
    #[validate(max_length(256))]
    pub secret_key: Option<String>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut storage_connection: StorageConnection,
    resolver: Inject<Resolver>,
    Valid(input): Valid<ConnectionChanges>,
) -> laravel::Result<Redirect> {
    let before = storage_connection.clone();
    let checked = Destination {
        endpoint: input.endpoint,
        region: input.region,
        bucket: input.bucket,
        prefix: input.prefix,
        access_key: input.access_key,
        secret_key: input.secret_key,
    }
    .check(Some(&before.keys))?;

    let changed = (&checked.endpoint, &checked.region, &checked.bucket)
        != (&before.endpoint, &before.region, &before.bucket)
        || checked.prefix != before.prefix
        || checked.keys != *before.keys;
    // A result about the old settings says nothing about the new ones.
    let (tested_at, test_error) = if changed {
        (None, None)
    } else {
        (before.tested_at, before.test_error.clone())
    };

    update!(storage_connection {
        name: input.name.trim(),
        endpoint: checked.endpoint,
        region: checked.region,
        bucket: checked.bucket,
        prefix: checked.prefix,
        keys: checked.keys,
        tested_at: tested_at,
        test_error: test_error,
    })
    .await?;
    let connection = storage_connection;
    AuditLog::user(
        &user,
        "storage.update",
        &connection.name,
        "succeeded",
        Some(json!({
            "destination_changed": changed,
            "keys_changed": *connection.keys != *before.keys,
        })),
    )
    .await?;

    if changed {
        flash_test(&user, &connection, &resolver, "Saved").await?;
    } else {
        inertia::flash("success", format!("Saved {}.", connection.name))?;
    }

    Ok(redirect!(index))
}

/// Sites keep the keys they were given: those live in each site's own `.env`.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    storage_connection: StorageConnection,
) -> laravel::Result<Redirect> {
    user.authorize(StorageConnectionPolicy::delete, &storage_connection)
        .await?;

    let name = storage_connection.name.clone();
    storage_connection.delete().await?;
    AuditLog::user(&user, "storage.delete", &name, "succeeded", None).await?;
    inertia::flash("success", format!("Removed {name}."))?;

    Ok(redirect!(index))
}

async fn flash_test(
    user: &User,
    connection: &StorageConnection,
    resolver: &Resolver,
    done: &str,
) -> laravel::Result<()> {
    let name = &connection.name;
    match Box::pin(storage::test(user, connection, resolver)).await? {
        Some(Ok(())) => inertia::flash(
            "success",
            format!("{done} {name}. Sokmo can write, read and delete there."),
        ),
        Some(Err(_)) => inertia::flash(
            "error",
            format!("{done} {name}, but the test failed. The reason is in the list."),
        ),
        None => inertia::flash(
            "error",
            format!("{done} {name}, but it changed during the test. Test it again."),
        ),
    }
}
