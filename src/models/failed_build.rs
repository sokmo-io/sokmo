use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Site;

/// The site's newest build that failed on GitHub, so it never became a release. See [`crate::actions::failed_builds`].
#[model]
pub struct FailedBuild {
    pub id: u64,
    pub site_id: u64,
    pub github_run_id: u64,
    pub github_run_attempt: u64,
    /// `owner/name` in lowercase.
    pub repository: String,
    pub branch: String,
    pub sha: String,
    pub message: String,
    pub reason: BuildFailure,
    pub failed_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BuildFailure {
    TimedOut,
    /// GitHub could not start it, such as for a workflow file with a mistake in it.
    NotStarted,
    /// Even when only a newer panel knows why, the build failed.
    #[serde(other)]
    Failed,
}
