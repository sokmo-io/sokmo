use std::cmp::Reverse;

use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::User;
use crate::services::release_signature::SecurityFix;
use crate::support::version::Version;

/// The newest panel release and how the panel looks for it. The table has exactly one row.
#[model]
pub struct PanelRelease {
    pub id: u64,
    /// Whether Sokmo looks by itself. The name is older than looking every three hours.
    pub check_daily: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub published_at: Option<Timestamp>,
    pub checked_at: Option<Timestamp>,
    pub check_error: Option<String>,
    pub dismissed_version: Option<String>,
    /// What GitHub called its last answer. With it, GitHub sends the list again only when it changed.
    pub etag: Option<String>,
    /// The newest version whose signature was checked.
    pub signed_version: Option<String>,
    /// Every security fix that this version names, also those of the versions before it.
    pub security_fixes: Json<Vec<SecurityFix>>,
    /// The security fixes that the owners got a message about.
    pub told_fixes: Json<Vec<SecurityFix>>,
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

    /// Whether a checked signature says what the version on offer closes. That of a newer version does too: it
    /// names the fixes of all versions before it.
    pub fn is_signed(&self) -> laravel::Result<bool> {
        let version: Option<Version> = self.version.as_deref().map(str::parse).transpose()?;
        Ok(version.is_some() && self.signed()? >= version)
    }

    fn signed(&self) -> laravel::Result<Option<Version>> {
        self.signed_version.as_deref().map(str::parse).transpose()
    }

    /// The security fixes that the running version lacks, newest first.
    pub fn missing_fixes(&self) -> laravel::Result<Vec<&SecurityFix>> {
        let running = Version::running()?;
        let mut missing: Vec<_> = self
            .security_fixes
            .0
            .iter()
            .filter(|fix| fix.concerns(running))
            .collect();
        missing.sort_by_key(|fix| Reverse(fix.version));
        Ok(missing)
    }

    /// The security problems of the running version, and the way out of them.
    pub fn security(&self) -> laravel::Result<Option<Security>> {
        let missing = self.missing_fixes()?;
        let (Some(newest), Some(signed)) = (missing.first(), self.signed()?) else {
            return Ok(None);
        };
        let way_out = self.newer()?.filter(|offered| *offered >= newest.version);
        Ok(Some(Security {
            closed_by: way_out.map_or(signed, |offered| offered.min(signed)).to_string(),
            gone: way_out.is_none(),
            problems: missing.iter().map(|fix| fix.about.clone()).collect(),
        }))
    }
}

/// What is open in the running version, as the pages say it.
#[derive(Clone, Debug, Serialize)]
pub struct Security {
    pub problems: Vec<String>,
    /// A version with all the fixes, by a signature that was checked. The one on offer can be newer.
    pub closed_by: String,
    /// GitHub shows no release with all the fixes any more.
    pub gone: bool,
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
    /// A name from a newer panel. Sokmo went back to this version, and leaves the row as it is.
    #[serde(other)]
    Unknown,
}

impl PanelUpdateStatus {
    pub const ACTIVE: [Self; 2] = [Self::Waiting, Self::Running];
    pub const ENDED: [Self; 3] = [Self::Succeeded, Self::Failed, Self::Cancelled];
}

impl PanelUpdate {
    /// The update that is waiting or running, if any. The database allows only one. One with a status that only
    /// a newer panel knows counts too, until it has an end.
    pub async fn active() -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::finished_at.is_null() & Self::status.is_not_in(PanelUpdateStatus::ENDED))
            .first()
            .await
    }
}
