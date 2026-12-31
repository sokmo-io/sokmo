//! The Storage page: the buckets the team connected.

use std::collections::HashMap;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;

use crate::actions::storage::{self, Destination, SiteStorage};
use crate::actions::{panel_copies, panel_updates};
use crate::models::{
    AuditLog, Backup, BackupDefault, BackupEvery, BackupPlan, BackupStorage, PANEL_COPY_KEEP_DAYS, PanelCopy,
    StorageConnection, StorageConnectionPolicy, User,
};
use crate::services::public_http::Resolver;
use crate::support::counted;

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
    /// The backups it holds. While there are any, it keeps its endpoint and bucket.
    backups: u64,
    /// The good copies in it.
    copies: Copies,
    /// The domains of the sites with this bucket in their `.env`.
    sites: Vec<String>,
    /// The domains of the sites that reach the backups there with their `.env`.
    sites_with_key: Vec<String>,
}

/// What a bucket holds of the sites, and of Sokmo itself.
#[derive(Clone, Default, Serialize)]
struct Copies {
    /// Also those that are on their way in or out.
    #[serde(skip)]
    held: u64,
    sites: i64,
    bytes: i64,
    newest: Option<Timestamp>,
    /// Copies of Sokmo are there too. Only owners of the panel get to know.
    panel: bool,
}

impl Copies {
    /// By connection. One question for all, because an old team has many backups.
    async fn of_team(user: &User) -> laravel::Result<HashMap<i64, Self>> {
        let team = i64::try_from(user.current_team_id)?;
        let with_panel = panel_updates::is_panel_owner(user).await?;
        let rows: Vec<(i64, i64, i64, i64, Option<Timestamp>, bool)> = db::query!(
            "SELECT connection, count(*) FILTER (WHERE NOT panel), count(DISTINCT site) FILTER (WHERE good),
                 COALESCE(sum(bytes) FILTER (WHERE good), 0)::bigint, max(at) FILTER (WHERE good), bool_or(panel)
             FROM (
                 SELECT storage_connection_id AS connection, COALESCE(site_id::text, domain) AS site, bytes,
                     started_at AS at, kind = 'database' AND status = 'succeeded' AS good, false AS panel
                 FROM backups WHERE status NOT IN ('failed', 'stopped')
                 UNION ALL
                 SELECT storage_connection_id, NULL, bytes, started_at, true, true
                 FROM panel_copies WHERE status = 'succeeded' AND {with_panel}
             ) AS copies
             WHERE connection IN (SELECT id FROM storage_connections WHERE team_id = {team})
             GROUP BY connection"
        )
        .select_as()
        .await?;
        Ok(rows
            .into_iter()
            .map(|(connection, held, sites, bytes, newest, panel)| {
                let copies = Self {
                    held: u64::try_from(held).unwrap_or_default(),
                    sites,
                    bytes,
                    newest,
                    panel,
                };
                (connection, copies)
            })
            .collect())
    }
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(StorageConnectionPolicy::view_any, ()).await?;

    let backups = BackupStorage::of(user.current_team_id).await?;
    let sites = SiteStorage::of_team(user.current_team_id).await?;
    let sites_that = |yes: &dyn Fn(&SiteStorage) -> bool| -> Vec<String> {
        let sites = sites.iter().filter(|site| yes(site));
        sites.map(|site| site.domain.clone()).collect()
    };
    let mut copies = Copies::of_team(&user).await?;
    let connections: Vec<ConnectionRow> = StorageConnection::query()
        .filter(StorageConnection::team_id.eq(user.current_team_id))
        .order_by(StorageConnection::id)
        .get()
        .await?
        .into_iter()
        .map(|connection| {
            let id = i64::try_from(connection.id).unwrap_or_default();
            let copies = copies.remove(&id).unwrap_or_default();
            let kept = backups.uses(&connection);
            ConnectionRow {
                backups: copies.held,
                copies,
                sites: sites_that(&|site| site.uses(&connection)),
                sites_with_key: sites_that(&|site| kept && site.reaches(&connection)),
                key_hint: connection.keys.hint(),
                id: connection.public_id,
                name: connection.name,
                endpoint: connection.endpoint,
                region: connection.region,
                bucket: connection.bucket,
                prefix: connection.prefix,
                tested_at: connection.tested_at,
                test_error: connection.test_error,
            }
        })
        .collect();
    let can_manage = user.can(StorageConnectionPolicy::create, ()).await?;

    head::merge(Head::new().title("Storage"));

    Ok(inertia::render("Storage/Index", props! { connections, can_manage }))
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
    /// Keep it although the test fails, with the reason in the list.
    #[serde(default)]
    pub save_anyway: bool,
}

/// Tests the connection, then saves it. When the test fails, the form stays open with the reason.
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
    if !input.save_anyway {
        Box::pin(storage::try_out(&checked, &resolver)).await?;
    }

    let connection = db::transaction(async |_| {
        let connection = create!(StorageConnection {
            team_id: user.current_team_id,
            name: input.name.trim(),
            endpoint: checked.endpoint,
            region: checked.region,
            bucket: checked.bucket,
            prefix: checked.prefix,
            keys: checked.keys,
            tested_at: (!input.save_anyway).then(|| laravel::now().timestamp()),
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
        Ok(connection)
    })
    .await?;

    if input.save_anyway {
        flash_test(&user, &connection, &resolver, "Added").await?;
    } else {
        flash_works(&user, &connection, "Added").await?;
    }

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
    #[serde(default)]
    pub save_anyway: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    storage_connection: StorageConnection,
    resolver: Inject<Resolver>,
    Valid(input): Valid<ConnectionChanges>,
) -> laravel::Result<Redirect> {
    let before = storage_connection;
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
    let moved = (&checked.endpoint, &checked.bucket) != (&before.endpoint, &before.bucket);
    let tried = changed && !input.save_anyway;
    if tried {
        if moved {
            stays_while_it_holds_backups(&before).await?;
        }
        Box::pin(storage::try_out(&checked, &resolver)).await?;
    }
    // A result about the old settings says nothing about the new ones.
    let (tested_at, test_error) = match (tried, changed) {
        (true, _) => (Some(laravel::now().timestamp()), None),
        (_, true) => (None, None),
        _ => (before.tested_at, before.test_error.clone()),
    };

    let connection = db::transaction(async |_| {
        let mut connection = StorageConnection::query()
            .filter(StorageConnection::id.eq(before.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // The test took a while. What was compared above has to be what is still there.
        let place = |one: &StorageConnection| {
            let (endpoint, region) = (one.endpoint.clone(), one.region.clone());
            (endpoint, region, one.bucket.clone(), one.prefix.clone())
        };
        if place(&connection) != place(&before) || *connection.keys != *before.keys {
            invalid!(test => "Somebody else changed this connection a moment ago. Look at it again before you save.");
        }
        if moved {
            stays_while_it_holds_backups(&connection).await?;
        }
        storage::check_edit(&connection, &checked).await?;
        update!(connection {
            name: input.name.trim(),
            endpoint: checked.endpoint.clone(),
            region: checked.region.clone(),
            bucket: checked.bucket.clone(),
            prefix: checked.prefix.clone(),
            keys: checked.keys.clone(),
            tested_at: tested_at,
            test_error: test_error.clone(),
        })
        .await?;
        Ok(connection)
    })
    .await?;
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
    if moved || connection.prefix != before.prefix {
        Box::pin(panel_copies::place_changed(&connection)).await?;
    }

    if tried {
        flash_works(&user, &connection, "Saved").await?;
    } else if changed {
        flash_test(&user, &connection, &resolver, "Saved").await?;
    } else {
        inertia::flash("success", format!("Saved {}.", connection.name))?;
    }

    Ok(redirect!(index))
}

/// "There are 3 backups", or `None`. A connection that holds backups stays where it is, because it
/// is the only way to them.
async fn held(connection: &StorageConnection) -> laravel::Result<Option<String>> {
    let count = Backup::query()
        .filter(Backup::storage_connection_id.eq(connection.id))
        .filter(Backup::is_held())
        .count()
        .await?;
    Ok(match count {
        0 => None,
        1 => Some("There is 1 backup".to_owned()),
        count => Some(format!("There are {count} backups")),
    })
}

const PARTS_LEFT: &str = "A copy of Sokmo broke off, and parts of it can still be in this bucket. Sokmo removes them within a few hours. If it cannot, you can go on after three days.";

async fn stays_while_it_holds_backups(connection: &StorageConnection) -> laravel::Result<()> {
    if let Some(held) = held(connection).await? {
        invalid!(bucket => format!("{held} in this bucket. Add another connection for the new place."));
    }
    if PanelCopy::count_in(connection.id).await? > 0 {
        invalid!(bucket => "Sokmo's copies of itself are in this bucket. Add another connection for the new place.");
    }
    if PanelCopy::left_in(connection.id).await? {
        invalid!(bucket => PARTS_LEFT);
    }
    Ok(())
}

/// Sites keep the keys they were given: those live in each site's own `.env`.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    storage_connection: StorageConnection,
) -> laravel::Result<Redirect> {
    user.authorize(StorageConnectionPolicy::delete, &storage_connection)
        .await?;

    let name = storage_connection.name.clone();
    db::transaction(async |_| {
        let connection = StorageConnection::query()
            .filter(StorageConnection::id.eq(storage_connection.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if let Some(held) = held(&connection).await? {
            invalid!(storage => format!("{held} in {name}. Delete them first."));
        }
        if PanelCopy::count_in(connection.id).await? > 0 {
            invalid!(storage => format!(
                "Sokmo's copies of itself are in {name}. Choose another storage for them on the Backups page. The \
                 old ones go once there are three newer ones, after {PANEL_COPY_KEEP_DAYS} days."
            ));
        }
        if PanelCopy::left_in(connection.id).await? {
            invalid!(storage => PARTS_LEFT);
        }
        let planned = BackupPlan::query()
            .filter(BackupPlan::storage_connection_id.eq(connection.id) & BackupPlan::every.ne(BackupEvery::Off))
            .count()
            .await?;
        if planned > 0 {
            invalid!(storage => format!(
                "The backups of {} go to {name}. Choose another place for them, or turn them off first.",
                counted(planned, "site")
            ));
        }
        if BackupDefault::query()
            .filter(BackupDefault::storage_connection_id.eq(connection.id))
            .exists()
            .await?
        {
            invalid!(storage => format!("The backups of new sites go to {name}. Choose another place for them first."));
        }
        // What is left are backups that failed. They stay in the list without a place.
        update!(Backup::query().filter(Backup::storage_connection_id.eq(connection.id)) {
            storage_connection_id: None::<u64>,
            upload_open: false,
        })
        .await?;
        update!(PanelCopy::query().filter(PanelCopy::storage_connection_id.eq(connection.id)) {
            storage_connection_id: None::<u64>,
            upload_open: false,
        })
        .await?;
        connection.delete().await
    })
    .await?;
    AuditLog::user(&user, "storage.delete", &name, "succeeded", None).await?;
    inertia::flash("success", format!("Removed {name}."))?;

    Ok(redirect!(index))
}

/// For a connection whose test passed before it was saved.
async fn flash_works(user: &User, connection: &StorageConnection, done: &str) -> laravel::Result<()> {
    let name = &connection.name;
    AuditLog::user(user, "storage.test", name, "succeeded", None).await?;
    inertia::flash(
        "success",
        format!("{done} {name}. Sokmo can write, read and delete there."),
    )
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
            format!("{done} {name}, but the test failed. Open it to see why."),
        ),
        None => inertia::flash(
            "error",
            format!("{done} {name}, but it changed during the test. Test it again."),
        ),
    }
}
