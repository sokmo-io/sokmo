use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{LineTone, Site};

/// One change of a site's PHP version. The server does it as a job of its own.
#[model]
pub struct SitePhpChange {
    pub id: u64,
    pub site_id: u64,
    /// Who asked for it.
    pub actor: String,
    pub from_version: String,
    pub to_version: String,
    #[default]
    pub state: PhpChangeState,
    /// The job on the server. Saved before it is sent, so a lost connection never loses it.
    pub job_id: Option<Uuid>,
    /// What happened, for the page. Only our own words.
    #[default]
    pub log: Json<Vec<PhpLine>>,
    /// Why it failed, or why the panel waits.
    pub error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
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
}
