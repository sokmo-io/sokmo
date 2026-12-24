use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Deployment;

/// What was new in a deploy that went live. Written once, a moment after it.
#[model]
pub struct DeploymentChange {
    pub id: u64,
    pub deployment_id: u64,
    pub source: CommitSource,
    /// The newest first.
    pub commits: Json<Vec<DeployCommit>>,
    pub total: Option<i32>,
    pub files: Option<Json<FileCounts>>,
    pub settings: Json<SettingFacts>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub deployment: BelongsTo<Deployment>,
}

/// Whether there is a list of commits, and if not, why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CommitSource {
    Listed,
    /// Nothing was live before it.
    First,
    /// The commit that was live already.
    Same,
    Rollback,
    /// An older commit than the one that was live.
    Older,
    /// The commit that was live is not in the history of this one.
    Rewritten,
    /// The team or the release has no GitHub App.
    NotGithub,
    /// GitHub does not have both commits.
    NotFound,
    /// GitHub did not answer.
    Missing,
}

/// Text that other people wrote. It is short and clean already, and still never a link or a class.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployCommit {
    pub sha: String,
    pub title: String,
    pub author: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCounts {
    pub app: usize,
    pub pages: usize,
    pub tests: usize,
    pub database: usize,
    /// GitHub names at most 300 files.
    pub more: bool,
}

/// What people changed on the site between two releases.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingFacts {
    pub keys: Vec<KeyFact>,
    /// Keys that are not in the list.
    pub more_keys: usize,
    pub php: Vec<PhpFact>,
}

/// The name of an environment key, never its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyFact {
    pub name: String,
    pub what: KeyChange,
    pub by: String,
    pub agent: bool,
    pub at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyChange {
    New,
    Changed,
    Removed,
    /// Written before the Diary said whether a key was new.
    Set,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpFact {
    /// "PHP 8.4 to 8.5", "Upload size from 8 MB to 64 MB".
    pub what: String,
    pub by: String,
    pub at: Timestamp,
}
