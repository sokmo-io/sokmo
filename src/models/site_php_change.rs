use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::php::settings::PhpSettings;

use crate::models::{LineTone, Site};

/// One change of a site's PHP version, or of its PHP settings. The server does it as a job of its own.
#[model]
pub struct SitePhpChange {
    pub id: u64,
    pub site_id: u64,
    /// Who asked for it.
    pub actor: String,
    pub from_version: String,
    pub to_version: String,
    /// Only when the settings change. The version is then the same before and after.
    pub from_settings: Option<Json<PhpSettings>>,
    pub to_settings: Option<Json<PhpSettings>>,
    #[default]
    pub state: PhpChangeState,
    /// The job on the server. Saved before it is sent, so a lost connection never loses it.
    pub job_id: Option<Uuid>,
    /// What happened, for the page: our own words, and between them what apt said on the server.
    #[default]
    pub log: Json<Vec<PhpLine>>,
    /// Why it failed, or why the panel waits.
    pub error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    /// Whether the server got the version by this try, or by an earlier one that failed. `None` when
    /// the server did not say.
    pub brought: Option<bool>,
    /// How many lines of the job's output are in `log` by now.
    pub output_seen: Option<i32>,
    /// Set when the try failed and nothing uses what it installed.
    pub leftover: Option<PhpLeftover>,
    /// The job that removes it. Saved before it is sent, like `job_id`.
    pub removal_job_id: Option<Uuid>,
    pub removal_sent_at: Option<Timestamp>,
    /// Why it stays, or why the panel waits.
    pub removal_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PhpChangeState {
    Queued,
    Running,
    Done,
    /// The site stayed on, or went back to, its old version.
    Failed,
}

impl PhpChangeState {
    pub const MOVING: [Self; 2] = [Self::Queued, Self::Running];
}

/// A PHP version that a failed try left on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PhpLeftover {
    Offered,
    /// Somebody wants it removed.
    Queued,
    Removing,
    Removed,
    /// The removal did not work, and can be tried again.
    Kept,
}

impl PhpLeftover {
    pub const MOVING: [Self; 2] = [Self::Queued, Self::Removing];
    pub const OPEN: [Self; 2] = [Self::Offered, Self::Kept];
}

/// A line of output of an installation or a change of version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpLine {
    pub at: Timestamp,
    pub tone: LineTone,
    pub text: String,
}

impl PhpLine {
    pub fn new(tone: LineTone, text: impl Into<String>) -> Self {
        Self {
            at: laravel::now().timestamp(),
            tone,
            text: text.into(),
        }
    }
}

impl SitePhpChange {
    pub async fn latest(site_id: u64) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::site_id.eq(site_id))
            .order_by(Self::id.desc())
            .first()
            .await
    }

    pub fn moving(&self) -> bool {
        PhpChangeState::MOVING.contains(&self.state)
    }

    /// Whether the version that it left is being removed.
    pub fn removing(&self) -> bool {
        self.leftover.is_some_and(|left| PhpLeftover::MOVING.contains(&left))
    }
}
