use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::User;
use crate::support::version::Version;

/// The newest panel release and how the panel looks for it. The table has exactly one row.
#[model]
pub struct PanelRelease {
    pub id: u64,
    pub check_daily: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub published_at: Option<Timestamp>,
    pub checked_at: Option<Timestamp>,
    pub check_error: Option<String>,
    pub dismissed_version: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl PanelRelease {
    pub async fn current() -> laravel::Result<Self> {
        Self::query().first_or_fail().await
    }

    /// The version to offer, when it is newer than the one that runs.
    pub fn newer(&self) -> laravel::Result<Option<Version>> {
        let Some(version) = &self.version else {
            return Ok(None);
        };
        let version: Version = version.parse()?;
        Ok((version > Version::running()?).then_some(version))
    }
}

/// One update of the panel itself, started by its owner.
#[model]
pub struct PanelUpdate {
    pub id: u64,
    pub user_id: Option<u64>,
    pub from_version: String,
    pub to_version: String,
    pub status: PanelUpdateStatus,
    pub step: Option<String>,
    pub error: Option<String>,
    pub log: Option<String>,
    /// Deploys and setups are held back and must be let go again.
    #[default]
    pub queues_paused: bool,
    /// The run that asked the updater.
    pub claim_id: Option<Uuid>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PanelUpdateStatus {
    /// Deploys and setups that already run finish first.
    Waiting,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl PanelUpdateStatus {
    pub const ACTIVE: [Self; 2] = [Self::Waiting, Self::Running];
}

impl PanelUpdate {
    /// The update that is waiting or running, if any. The database allows only one.
    pub async fn active() -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::status.is_in(PanelUpdateStatus::ACTIVE))
            .first()
            .await
    }
}
