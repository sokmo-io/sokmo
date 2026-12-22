use laravel::auth::{Access, policy};
use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Backup, Server, Site, Team, TeamRole, User, team_access};

/// A backup that was restored beside the site's database, until its copy is removed. The site has at
/// most one, because each needs room for a second database.
#[model(route_key = "public_id")]
pub struct BackupRestore {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub backup_id: Option<u64>,
    pub site_id: Option<u64>,
    /// The server the database is on.
    pub server_id: Option<u64>,
    pub site_name: String,
    pub domain: String,
    pub database_name: String,
    /// Who asked for it.
    pub actor: String,
    pub status: RestoreStatus,
    /// When the backup began. What the app wrote later is not in it.
    pub backup_at: Timestamp,
    pub backup_bytes: i64,
    /// The name of the restored database while the site does not use it.
    pub restored_name: String,
    /// The name of the site's own database while it uses the restored one.
    pub kept_name: Option<String>,
    /// The job on the server for the current status.
    pub job_id: Option<Uuid>,
    /// What happened, for the page. Only our own words.
    #[default]
    pub log: Json<Vec<RestoreLine>>,
    /// How much of the backup the server has read.
    pub bytes: Option<i64>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    pub restored_bytes: Option<i64>,
    /// The site's own database when the restore began.
    pub live_tables: Option<i32>,
    pub live_bytes: Option<i64>,
    /// Why the last thing did not work, in words safe to show.
    pub error: Option<String>,
    /// A worker is sending the job since then.
    pub claimed_at: Option<Timestamp>,
    /// When the current job was sent.
    pub sent_at: Option<Timestamp>,
    pub ready_at: Option<Timestamp>,
    pub switched_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub backup: BelongsTo<Option<Backup>>,
    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreLine {
    pub at: Timestamp,
    pub tone: LineTone,
    pub text: String,
    /// Which part of the work begins here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<RestoreStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStep {
    Check,
    Read,
    Index,
    Count,
    Switch,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineTone {
    Step,
    Good,
    Bad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStatus {
    /// It waits for another job on the server, or it is about to start.
    Queued,
    /// The server makes the new database.
    Restoring,
    /// The restored database is there, and the site uses its own.
    Ready,
    /// The two change their names.
    Switching,
    /// The site uses the restored database, and its own is kept.
    Live,
    /// The two change their names back.
    Returning,
    /// The copy that the site does not use is being removed.
    Removing,
    /// Only the database the site uses is left.
    Removed,
    Failed,
    Stopped,
}

impl RestoreStatus {
    /// A server works for it, or will.
    pub const MOVING: [Self; 5] = [
        Self::Queued,
        Self::Restoring,
        Self::Switching,
        Self::Returning,
        Self::Removing,
    ];
    pub const OVER: [Self; 3] = [Self::Removed, Self::Failed, Self::Stopped];
    /// For some seconds the site's database can be away.
    pub const SWITCHES: [Self; 2] = [Self::Switching, Self::Returning];
}

impl BackupRestore {
    /// What it was before the current job, and is again when that job fails.
    pub fn resting(&self) -> RestoreStatus {
        if self.kept_name.is_some() && self.switched_at.is_some() {
            RestoreStatus::Live
        } else {
            RestoreStatus::Ready
        }
    }

    /// The copy beside the site's database.
    pub fn copy(&self) -> &str {
        match (&self.kept_name, self.switched_at) {
            (Some(kept), Some(_)) => kept,
            _ => &self.restored_name,
        }
    }
}

pub struct BackupRestorePolicy;

#[policy]
impl BackupRestorePolicy {
    /// It changes which data the site has, so it is for those who may also delete the site.
    pub async fn change(user: &User, restore: &BackupRestore) -> laravel::Result<Access> {
        team_access(user, restore.team_id, TeamRole::can_manage).await
    }
}
