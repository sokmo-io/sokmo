use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Site;

#[model]
pub struct Daemon {
    pub id: u64,
    pub site_id: u64,
    pub kind: DaemonKind,
    pub unit_name: String,
    #[default]
    pub status: DaemonStatus,
    // Only scheduler rows track runs and consecutive silent checks.
    pub last_run_at: Option<Timestamp>,
    pub last_run_failed: Option<bool>,
    pub checked_at: Option<Timestamp>,
    pub stopped_at: Option<Timestamp>,
    #[default]
    pub silent_checks: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DaemonKind {
    Web,
    Worker,
    Scheduler,
    #[serde(other)]
    Unknown,
}

/// What `systemctl is-active` last reported for the unit...
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DaemonStatus {
    Active,
    Inactive,
    Failed,
    #[serde(other)]
    Unknown,
}

impl DaemonKind {
    pub const ALL: [DaemonKind; 3] = [Self::Web, Self::Worker, Self::Scheduler];

    /// The unit's name on the server, as `ops/templates` installs it: the web service, the workers'
    /// template unit (each worker is an instance, `<slug>-worker@1.service`, ...), and a timer
    /// for the scheduler...
    pub fn unit_name(self, slug: &str) -> String {
        match self {
            Self::Web => format!("{slug}-web.service"),
            Self::Worker => format!("{slug}-worker@.service"),
            Self::Scheduler => format!("{slug}-scheduler.timer"),
            Self::Unknown => String::new(),
        }
    }

    /// The journal identifier the unit logs under (`SyslogIdentifier=`, or `systemd-cat -t`)...
    pub fn journal_tag(self, slug: &str) -> String {
        match self {
            Self::Web => format!("{slug}-web"),
            Self::Worker => format!("{slug}-worker"),
            Self::Scheduler => format!("{slug}-scheduler"),
            Self::Unknown => String::new(),
        }
    }
}
