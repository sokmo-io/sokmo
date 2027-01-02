use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db::{Builder, Condition, Json};
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::mysql::main_version;

use crate::models::{
    BackupRestore, Server, Site, SiteBuild, SitePhpChange, SiteRedisChange, StorageConnection, Team, TeamRole, User,
    team_access,
};

/// The team's age key. Servers get the public half. The private half opens every backup of the
/// team, so the panel keeps it encrypted and the owner keeps a copy.
#[model]
pub struct BackupKey {
    pub id: u64,
    pub team_id: u64,
    pub public_key: String,
    #[serde(skip)]
    pub private_key: Encrypted<String>,
    /// When the owner last took a copy. There are no backups before the first one.
    pub downloaded_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
}

pub struct BackupKeyPolicy;

#[policy]
impl BackupKeyPolicy {
    pub async fn download(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, |role| role == TeamRole::Owner).await
    }
}

/// One backup, from the click to the file in the team's bucket. The row outlives its site.
#[model(route_key = "public_id")]
pub struct Backup {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub site_id: Option<u64>,
    /// The server the database is on.
    pub server_id: Option<u64>,
    /// Empty once a failed backup's connection is removed. A connection that holds backups stays.
    pub storage_connection_id: Option<u64>,
    pub kind: BackupKind,
    pub site_name: String,
    pub domain: String,
    pub database_name: String,
    pub actor: String,
    pub status: BackupStatus,
    /// The object's full name in the bucket. Only this exact name is ever deleted.
    pub object_key: Option<String>,
    /// The key it is encrypted for.
    pub public_key: String,
    /// The job on the server.
    pub job_id: Option<Uuid>,
    pub part_mib: Option<i32>,
    #[serde(skip)]
    pub upload_id: Option<String>,
    /// Storage may hold parts of an unfinished upload, which cost money until they are removed.
    #[default]
    pub upload_open: bool,
    /// When to try again to remove those parts.
    pub clean_up_at: Option<Timestamp>,
    /// When a person asked to delete it. Empty for one that Sokmo marked because it is past its time.
    #[serde(skip)]
    pub deletion_asked_at: Option<Timestamp>,
    /// Since when its file may be gone: Sokmo told storage to delete it because it is past its time.
    #[serde(skip)]
    pub deletion_sent_at: Option<Timestamp>,
    /// The PostgreSQL major version that made it. It restores into this one or a newer one.
    pub postgres_version: Option<i16>,
    /// The key of the [`DatabaseKind`] it is of. Read it with [`Backup::program`].
    #[default]
    pub database_kind: String,
    /// The version of MySQL that made it, such as `9.7.4`.
    pub database_release: Option<String>,
    /// Tables that a backup of MySQL cannot hold still while the app writes.
    #[default]
    pub unsteady_tables: Json<Vec<String>>,
    /// The size of the encrypted file, or of the part that storage has while it runs.
    pub bytes: Option<i64>,
    /// Why it failed or stopped, in words safe to show.
    pub error: Option<String>,
    #[default]
    pub trigger: BackupTrigger,
    /// The first one since the schedule was turned on, or a try for it. Its restore test follows at once.
    #[default]
    pub first: bool,
    /// 2 for the second try of a scheduled backup.
    #[default]
    pub attempt: i16,
    /// Only on a second try, also when a person took that over.
    #[serde(skip)]
    pub first_try: Option<Json<FirstTry>>,
    /// How often in a row a deploy stopped this site's backup.
    #[default]
    pub deploy_stops: i16,
    /// Who asked the server to stop it. Saved first, because the panel can hear that it stopped
    /// before the one who asked does.
    pub stopping: Option<StopCause>,
    /// It waits at least until then.
    pub start_after: Option<Timestamp>,
    /// When it last passed a restore test.
    pub restore_tested_at: Option<Timestamp>,
    /// A worker is starting it since then.
    pub claimed_at: Option<Timestamp>,
    pub started_at: Option<Timestamp>,
    /// When its job on the server ended well. From then on it only waits for storage.
    pub job_ended_at: Option<Timestamp>,
    /// How many seconds the server worked on the tries before this one.
    #[default]
    #[serde(skip)]
    pub worked_before: i32,
    /// Since when storage says no to the key, each time.
    #[serde(skip)]
    pub refused_since: Option<Timestamp>,
    /// Storage is not asked to finish the backup before then.
    #[serde(skip)]
    pub store_after: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
    #[belongs_to]
    pub storage_connection: BelongsTo<Option<StorageConnection>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BackupKind {
    Database,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BackupTrigger {
    /// A person asked for it. Only a person deletes it.
    #[default]
    Manual,
    Schedule,
    /// Only a newer panel knows why it was made. It is a backup like any other.
    #[serde(other)]
    Unknown,
}

/// What a second try has to know about the first one, whose entry can be gone from the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstTry {
    /// Where it went.
    pub storage_connection_id: Option<u64>,
    pub database_kind: String,
    /// Why it failed, in words safe to show.
    pub error: Option<String>,
    pub stopped_at: Option<BackupPart>,
}

/// The places a backup passes on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupPart {
    /// It never began to read the database.
    Server,
    Database,
    Bucket,
}

/// Who stops a backup, or a restore test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum StopCause {
    /// It runs again after the deploy, or after whatever else a test makes way for.
    Deploy,
    /// A person, or the removal of the site.
    Person,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BackupStatus {
    /// It waits for a deploy or for another backup on the same server, or it is about to start.
    Queued,
    /// The server has the job.
    Running,
    /// The whole file is in the bucket.
    Succeeded,
    Failed,
    /// A deploy, a removal or a person stopped it.
    Stopped,
    /// It was good and is past its time. Its file is being deleted, and then the row.
    Expired,
    #[serde(other)]
    Unknown,
}

impl BackupStatus {
    pub const ACTIVE: [Self; 2] = [Self::Queued, Self::Running];

    pub fn active(self) -> bool {
        Self::ACTIVE.contains(&self)
    }
}

impl Backup {
    /// A name from a newer panel can be shown in history, but says nothing about the file.
    pub(crate) fn known_status(&self) -> BackupStatus {
        match self.kind {
            BackupKind::Database => self.status,
            BackupKind::Unknown => BackupStatus::Unknown,
        }
    }

    fn known_names() -> Condition {
        let statuses = BackupStatus::VARIANTS
            .iter()
            .copied()
            .filter(|s| *s != BackupStatus::Unknown);
        Self::kind.eq(BackupKind::Database) & Self::status.is_in(statuses)
    }

    pub(crate) fn known() -> Builder<Self> {
        Self::query().filter(Self::known_names())
    }

    pub(crate) fn for_work() -> Builder<Self> {
        Self::known().filter(Self::site_id.is_null() | Self::site_id.is_in(Site::work_ids()))
    }

    pub(crate) fn unknown_work() -> Condition {
        Self::finished_at.is_null() & !Self::known_names()
    }

    pub(crate) fn unknown_on(site_id: u64) -> Builder<Self> {
        Self::query().filter(Self::site_id.eq(site_id) & Self::unknown_work())
    }

    /// One that waits for unknown work, an unknown setup, build, Redis or PHP change on its own site cannot start, so it has
    /// no turn before others.
    pub(crate) fn not_held() -> Condition {
        let held = Self::query()
            .filter(Self::unknown_work() & Self::site_id.is_not_null())
            .select_column(Self::site_id);
        let setups = Site::unfamiliar_setup().select_column(Site::id);
        let waits = Self::site_id.is_in(held)
            | Self::site_id.is_in(setups)
            | Self::site_id.is_in(super::SiteMove::sites())
            | Self::site_id.is_in(SiteBuild::abandoned_sites())
            | Self::site_id.is_in(SiteRedisChange::deferred_sites())
            | Self::site_id.is_in(SitePhpChange::deferred_sites());
        Self::site_id.is_null() | !waits
    }

    pub(crate) fn busy_on(site: &Site) -> Builder<Self> {
        Self::query()
            .filter(Self::site_id.eq(site.id))
            .filter(Self::status.is_in(BackupStatus::ACTIVE) | Self::unknown_work())
    }

    /// The backups that need their storage connection: those with a file, and the ones on their way.
    pub fn is_held() -> impl laravel::db::IntoCondition {
        !Self::status.is_in([BackupStatus::Failed, BackupStatus::Stopped])
    }

    /// Whether a server reads the file now, or will.
    pub async fn being_restored(&self) -> laravel::Result<bool> {
        BackupRestore::reading()
            .filter(BackupRestore::backup_id.eq(self.id))
            .exists()
            .await
    }

    /// How many seconds the server worked on it and on the tries before it. Waiting for storage is no work.
    pub fn worked(&self) -> i64 {
        let own = self.started_at.zip(self.job_ended_at.or(self.finished_at));
        i64::from(self.worked_before) + own.map_or(0, |(from, to)| from.diff_in_seconds(&to))
    }

    pub fn program(&self) -> DatabaseKind {
        DatabaseKind::from_key(&self.database_kind).unwrap_or_default()
    }

    /// Whether this release of MySQL, such as `8.4`, is older than the one that made the backup.
    pub fn newer_than(&self, release: Option<&str>) -> bool {
        let made = self.database_release.as_deref().and_then(main_version);
        let here = release.and_then(main_version);
        made.zip(here).is_some_and(|(made, here)| made > here)
    }

    /// A name for the downloaded file that says what is in it.
    pub fn file_name(&self) -> String {
        self.object_key
            .as_deref()
            .and_then(|key| {
                let mut parts = key.rsplit('/');
                let (file, folder) = (parts.next()?, parts.next()?);
                Some(format!("{folder}-{file}"))
            })
            .unwrap_or_else(|| format!("backup.{}", ending(self.program())))
    }
}

/// What the file is: a dump of its program, encrypted with age.
pub fn ending(program: DatabaseKind) -> &'static str {
    match program {
        DatabaseKind::Postgresql => "dump.age",
        DatabaseKind::Mysql | DatabaseKind::Mariadb => "sql.gz.age",
    }
}

pub struct BackupPolicy;

#[policy]
impl BackupPolicy {
    /// Every member may see which backups there are.
    pub async fn view_any(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_view).await
    }

    /// Who may start a backup may also plan them.
    pub async fn plan(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_deploy).await
    }

    /// Who may start one may stop it.
    pub async fn stop(user: &User, backup: &Backup) -> laravel::Result<Access> {
        team_access(user, backup.team_id, TeamRole::can_deploy).await
    }

    pub async fn download(user: &User, backup: &Backup) -> laravel::Result<Access> {
        team_access(user, backup.team_id, TeamRole::can_manage).await
    }

    /// Reading a backup into a second database shows the data and fills the server's disk.
    pub async fn restore(user: &User, backup: &Backup) -> laravel::Result<Access> {
        team_access(user, backup.team_id, TeamRole::can_manage).await
    }

    pub async fn delete(user: &User, backup: &Backup) -> laravel::Result<Access> {
        team_access(user, backup.team_id, TeamRole::can_manage).await
    }
}
