//! The Backups page: every backup of the team, also those of removed sites, and the backup key.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::backups;
use crate::http::resources::BackupRow;
use crate::models::{Backup, BackupKey, BackupKeyPolicy, BackupPolicy, TeamRole, User, team_access};
use crate::services::public_http::Resolver;

/// What the page says about the key. The private half never leaves through here.
#[derive(Serialize)]
pub struct KeyState {
    pub public_key: String,
    pub downloaded_at: Option<laravel::time::Timestamp>,
}

impl KeyState {
    pub async fn of(team_id: u64) -> laravel::Result<Option<Self>> {
        let key = BackupKey::first_where(BackupKey::team_id.eq(team_id)).await?;
        Ok(key.map(|key| Self {
            public_key: key.public_key,
            downloaded_at: key.downloaded_at,
        }))
    }
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(BackupPolicy::view_any, ()).await?;
    let team_id = user.current_team_id;

    let page = Backup::query()
        .filter(Backup::team_id.eq(team_id))
        .with((Backup::site, Backup::storage_connection))
        .order_by(Backup::id.desc())
        .cursor_paginate(50)
        .await?;
    let (newer_page, older_page) = (page.previous_page_url(), page.next_page_url());
    let rows: Vec<BackupRow> = page.into_items().iter().map(BackupRow::from).collect();
    let backup_key = KeyState::of(team_id).await?;
    let can_download_key = user.can(BackupKeyPolicy::download, ()).await?;
    let can_stop = team_access(&user, team_id, TeamRole::can_deploy).await?.allowed();
    let can_manage = team_access(&user, team_id, TeamRole::can_manage).await?.allowed();

    head::merge(Head::new().title("Backups"));

    Ok(inertia::render(
        "Backups/Index",
        props! {
            backups => rows,
            newer_page,
            older_page,
            backup_key,
            can_download_key,
            can_stop,
            can_manage,
        },
    ))
}

#[laravel::input]
#[validate(authorize(BackupPolicy::delete, route))]
pub struct RemoveBackup {
    /// Only forget it, for a bucket that cannot be reached any more.
    #[serde(default)]
    pub keep_file: bool,
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    mut backup: Backup,
    resolver: Inject<Resolver>,
    Valid(input): Valid<RemoveBackup>,
) -> laravel::Result<Redirect> {
    if backup.status.active() {
        invalid!(backup => "This backup is still on its way. Stop it first.");
    }
    backup.load(Backup::storage_connection).await?;
    match Box::pin(backups::remove(&user, &resolver, &backup, input.keep_file)).await? {
        Ok(()) if input.keep_file => inertia::flash(
            "success",
            format!("Removed the backup of {} from the list.", backup.domain),
        )?,
        Ok(()) => inertia::flash("success", format!("Deleted the backup of {}.", backup.domain))?,
        Err(error) => invalid!(backup => format!("{error} The backup is still there.")),
    }

    Ok(Redirect::back())
}
