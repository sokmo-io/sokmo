use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use super::backups::KeyState;
use crate::actions::backups;
use crate::http::resources::BackupRow;
use crate::models::{
    Backup, BackupKeyPolicy, BackupStatus, Site, SitePolicy, StorageConnection, StorageOption, TeamRole, User,
    team_access,
};

const SHOWN: u64 = 20;

/// The Backups tab of a site.
#[derive(Serialize)]
pub struct SiteBackups {
    rows: Vec<BackupRow>,
    /// The newest backup that is complete, also when it is too old to be in `rows`.
    last_good: Option<BackupRow>,
    backup_key: Option<KeyState>,
    can_download_key: bool,
    /// The connections to choose from. The first one is what the site used last.
    storage: Vec<StorageOption>,
    can_start: bool,
    can_manage: bool,
}

impl SiteBackups {
    /// `None` for a site without a database.
    pub async fn load(site: &Site, user: &User) -> laravel::Result<Option<Self>> {
        if site.database == "none" {
            return Ok(None);
        }
        let of_site = || {
            Backup::query()
                .filter(Backup::site_id.eq(site.id))
                .with((Backup::site, Backup::storage_connection))
                .order_by(Backup::id.desc())
        };
        let recent = of_site().limit(SHOWN).get().await?;
        let good = of_site()
            .filter(Backup::status.eq(BackupStatus::Succeeded))
            .first()
            .await?;
        let mut storage = StorageConnection::options(site.team_id).await?;
        let used = recent
            .iter()
            .find_map(|backup| backup.storage_connection.as_ref())
            .map(|connection| connection.public_id);
        storage.sort_by_key(|option| Some(option.id) != used);
        Ok(Some(Self {
            rows: recent.iter().map(BackupRow::from).collect(),
            last_good: good.as_ref().map(BackupRow::from),
            backup_key: KeyState::of(site.team_id).await?,
            can_download_key: user.can(BackupKeyPolicy::download, ()).await?,
            storage,
            can_start: user.can(SitePolicy::deploy, site).await?,
            can_manage: team_access(user, site.team_id, TeamRole::can_manage).await?.allowed(),
        }))
    }
}

#[laravel::input]
#[validate(authorize(SitePolicy::deploy, route))]
pub struct NewBackup {
    /// The storage connection the backup goes to.
    #[validate(required)]
    pub storage: Uuid,
}

/// Backs up the site's database now.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewBackup>,
) -> laravel::Result<Redirect> {
    Box::pin(backups::request(&user, &site, input.storage)).await?;
    inertia::flash(
        "started",
        format!("Backing up {}. The Backups tab shows when it is done.", site.name),
    )?;

    Ok(Redirect::back())
}
