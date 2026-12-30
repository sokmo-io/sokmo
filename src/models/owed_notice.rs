use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::notifications::SavedNotice;

/// A message whose deliveries could not be saved yet.
#[model]
pub struct OwedNotice {
    pub id: u64,
    pub team_id: u64,
    pub notice: Json<SavedNotice>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
