use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Site;

#[model]
pub struct SiteFavicon {
    pub id: u64,
    pub site_id: u64,
    #[serde(skip)]
    pub content_type: Option<String>,
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
    pub version: Option<String>,
    pub checked_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

// Eager loads select every field of the related model, so pages use this projection.
#[model(table = "site_favicons")]
pub struct FaviconVersion {
    #[key]
    pub site_id: u64,
    pub version: Option<String>,
}
