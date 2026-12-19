use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Site;

/// How many checks the site page's pulse shows...
pub const PULSE_LENGTH: u64 = 60;

#[model]
pub struct HealthCheck {
    pub id: u64,
    pub site_id: u64,
    pub status_code: i32,
    pub response_ms: Option<i32>,
    pub checked_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}
