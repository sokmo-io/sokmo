use laravel::crypt::Encrypted;
use laravel::db;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::{BackupEvery, BackupPlan, BackupStatus, BackupTrigger, StorageConnection};

/// How long the copies of the panel stay.
pub const PANEL_COPY_KEEP_DAYS: i16 = 14;
/// How long what a failed copy left keeps its storage connection.
const SWEEP_DAYS: i64 = 3;
/// A copy that runs gives a sign of life far more often than this. After it, its worker is gone.
pub const PANEL_COPY_LOST_MINUTES: i64 = 10;

/// The nightly copy of the panel's own database, and the key that opens it. There is one row at most, and it
/// comes when the panel's owner turns the copy on.
#[model]
pub struct PanelCopyPlan {
    pub id: u64,
    /// Its fixed minute of the night comes from this.
    #[default]
    pub public_id: Uuid,
    /// Of the first team. Empty when that storage was removed.
    pub storage_connection_id: Option<u64>,
    pub public_key: String,
    /// It opens the secrets of every team, so no key of a team opens a copy.
    #[serde(skip)]
    pub private_key: Encrypted<String>,
    /// When the browser of the owner last had the whole recovery file.
    pub downloaded_at: Option<Timestamp>,
    /// Fingerprints of the panel's keys and of the place of the copies, as that file has them.
    #[serde(skip)]
    pub file_keys: Option<String>,
    #[serde(skip)]
    pub file_place: Option<String>,
    pub time_zone: String,
    pub turned_on_at: Timestamp,
    pub turned_on_by: String,
    pub next_run_at: Timestamp,
    /// Since when no copy worked, counted from the end of a second try.
    pub failing_since: Option<Timestamp>,
    /// When the first team last heard "Copy of Sokmo failed". Newer than `failing_since`: it knows.
    pub failed_told_at: Option<Timestamp>,
    /// When it last heard "No good copy of Sokmo". Newer than the last good one: it knows.
    pub missing_told_at: Option<Timestamp>,
    pub recovered_told_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub storage_connection: BelongsTo<Option<StorageConnection>>,
}

impl PanelCopyPlan {
    pub async fn current() -> laravel::Result<Option<Self>> {
        Self::query().first().await
    }

    /// The first run after `after`, in the hours of the sites' backups.
    pub fn next_run(zone: &str, plan: Uuid, after: Timestamp) -> laravel::Result<Timestamp> {
        BackupPlan::next_run(BackupEvery::Daily, zone, plan, after)?
            .ok_or_else(|| laravel::Error::msg("a daily copy has no next run"))
    }
}

/// One copy of the panel's database, from its place in line to the file in the bucket.
#[model]
pub struct PanelCopy {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub storage_connection_id: Option<u64>,
    pub trigger: BackupTrigger,
    pub actor: String,
    /// 2 for the second try of a scheduled copy.
    #[default]
    pub attempt: i16,
    pub status: BackupStatus,
    /// The version of the panel that made it. A new server starts with this one.
    pub release: String,
    /// The object's full name in the bucket. Only this exact name is ever deleted.
    pub object_key: Option<String>,
    #[serde(skip)]
    pub upload_id: Option<String>,
    /// Storage may hold something of a copy that is no good one.
    #[default]
    pub upload_open: bool,
    /// Of the encrypted file, as storage gave it back.
    pub bytes: Option<i64>,
    pub sha256: Option<String>,
    /// Why it failed, in words safe to show.
    pub error: Option<String>,
    /// It waits at least until then.
    pub start_after: Option<Timestamp>,
    /// The worker's last sign of life.
    pub seen_at: Option<Timestamp>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    /// When to try again to remove its file or what is left of it.
    pub clean_up_at: Option<Timestamp>,
    /// Since when its file may be gone: Sokmo told storage to delete it.
    #[serde(skip)]
    pub deletion_sent_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub storage_connection: BelongsTo<Option<StorageConnection>>,
}

impl PanelCopy {
    /// The copies on their way, also one with a status that only a newer panel knows.
    pub fn active() -> db::Builder<Self> {
        Self::query().filter(Self::status.is_in(BackupStatus::ACTIVE) | Self::unknown_work())
    }

    /// A copy that a newer panel left behind. Nobody works on it once it gave no sign for a while, and then it
    /// no longer keeps the next night waiting.
    pub(crate) fn unknown_work() -> db::Condition {
        let known = BackupStatus::VARIANTS
            .iter()
            .copied()
            .filter(|status| *status != BackupStatus::Unknown);
        let lost = Self::lost_before();
        let lately = Self::created_at.gt(lost) | Self::seen_at.gt(lost) | Self::start_after.gt(lost);
        Self::finished_at.is_null() & Self::status.is_not_in(known) & lately
    }

    /// The same as [`PanelCopy::active`], for one that was read.
    pub fn is_active(&self) -> bool {
        let lately = [Some(self.created_at), self.seen_at, self.start_after]
            .into_iter()
            .flatten()
            .any(|at| at > Self::lost_before());
        self.status.active() || (self.status == BackupStatus::Unknown && self.finished_at.is_none() && lately)
    }

    fn lost_before() -> Timestamp {
        laravel::now().minus(PANEL_COPY_LOST_MINUTES.minutes()).timestamp()
    }

    /// The good copies, newest first.
    pub fn good() -> db::Builder<Self> {
        Self::query()
            .filter(Self::status.eq(BackupStatus::Succeeded))
            .order_by(Self::started_at.desc())
            .order_by(Self::id.desc())
    }

    /// How many copies a storage holds, or is about to get.
    pub async fn count_in(storage_connection_id: u64) -> laravel::Result<u64> {
        Self::query()
            .filter(Self::storage_connection_id.eq(storage_connection_id) & Self::status.ne(BackupStatus::Failed))
            .count()
            .await
    }

    /// Whether a storage may hold parts of a copy that broke off, and Sokmo still tries to remove them. After
    /// some days it does not count any more: the bucket or its key can be gone for good.
    pub async fn left_in(storage_connection_id: u64) -> laravel::Result<bool> {
        let lately = laravel::now().minus(SWEEP_DAYS.days()).timestamp();
        Self::query()
            .filter(Self::storage_connection_id.eq(storage_connection_id) & Self::status.eq(BackupStatus::Failed))
            .filter(Self::upload_open.eq(true) & Self::finished_at.gt(lately))
            .exists()
            .await
    }
}
