use laravel::crypt::Encrypted;
use laravel::db::Builder;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Site;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PasswordChangeState {
    Queued,
    Running,
    /// The old password goes back to every place, until it is there.
    Undoing,
    Done,
    /// The app has its old password.
    Kept,
}

/// One new password for the login that an app uses for its database. Until it is `Done`, the site's
/// environment in the panel holds the old one.
#[model]
pub struct SitePasswordChange {
    pub id: u64,
    pub site_id: u64,
    /// The new password. Nothing when the change is over.
    #[serde(skip)]
    pub password: Option<Encrypted<String>>,
    #[default]
    pub state: PasswordChangeState,
    /// Why the old password stays, in our own words.
    pub error: Option<String>,
    /// Whether it keeps deploys and other changes away from the site, through the lock of its environment.
    #[default]
    pub holds_site: bool,
    /// The run that works on it, and when that last said so.
    pub claim_id: Option<Uuid>,
    pub seen_at: Option<Timestamp>,
    /// The team has to hear how it stands, and did not yet.
    #[default]
    pub to_tell: bool,
    /// When the team last heard about it.
    pub told_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl SitePasswordChange {
    pub async fn latest(site_id: u64) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::site_id.eq(site_id))
            .order_by(Self::id.desc())
            .first()
            .await
    }

    pub fn open() -> Builder<Self> {
        Self::query().filter(Self::finished_at.is_null())
    }
}
