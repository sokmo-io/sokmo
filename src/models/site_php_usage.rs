use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;
use sokmo_engine::php::usage::SiteUsage;

use crate::models::Site;

/// What the PHP of a site used in the last days. The server counts, and each answer replaces the last one.
#[model]
pub struct SitePhpUsage {
    pub id: u64,
    pub site_id: u64,
    pub report: Json<SiteUsage>,
    /// By the panel's clock.
    pub answered_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}
