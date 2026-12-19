use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Site;

#[model]
pub struct SiteDatabase {
    pub id: u64,
    pub site_id: u64,
    pub name: String,
    pub username: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}
