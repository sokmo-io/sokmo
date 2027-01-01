use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::copies::{ClearJob, temporary_name};
use sokmo_engine::database::DatabaseKind;

use crate::models::Site;

/// A restore or a test that ended without a word of the server. Its temporary database and login may still be
/// there, and the panel asks until they are gone. It stays when the site goes, because they do too.
#[model]
pub struct RestoreLeftover {
    pub id: u64,
    pub server_id: u64,
    pub site_id: Option<u64>,
    pub job_id: Uuid,
    /// The site's own database, which nothing here touches.
    pub database_name: String,
    /// The mark of the site on the server.
    pub owner: String,
    /// The key of a `DatabaseKind`.
    pub kind: String,
    /// Why it is still there. Empty until the panel has asked.
    pub reason: Option<LeftoverReason>,
    pub next_try_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum LeftoverReason {
    /// The server's agent does not know how to remove it.
    OldAgent,
    /// The job or PostgreSQL still works on it.
    Working,
    /// The server cannot prove that it is of this site.
    Unproven,
    /// The server does not answer.
    Silent,
    #[serde(other)]
    Unknown,
}

impl RestoreLeftover {
    /// The name of the database and of the login.
    pub fn name(&self) -> String {
        temporary_name(&self.job_id.to_string())
    }

    pub fn request(&self) -> ClearJob {
        ClearJob {
            id: self.job_id.to_string(),
            database: DatabaseIdentity {
                name: self.database_name.clone(),
                owner: self.owner.clone(),
                kind: DatabaseKind::from_key(&self.kind).unwrap_or_default(),
            },
        }
    }
}
