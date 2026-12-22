use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Site;

/// Days in the site's uptime calendar, including today.
pub const UPTIME_DAYS: i64 = 90;
/// Days of hourly answer times.
pub const ANSWER_DAYS: i64 = 30;
/// How many checks the site page's pulse shows...
pub const PULSE_LENGTH: u64 = 60;
/// How many checks the strip on site rows (the sites list, the overview) shows.
pub const PULSE_STRIP_LENGTH: u64 = 24;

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
