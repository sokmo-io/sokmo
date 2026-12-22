use laravel::model::model;
use laravel::time::Timestamp;

/// The agent's last answer about updates. See [`crate::actions::updates`].
#[model]
pub struct ServerUpdate {
    pub id: u64,
    pub server_id: u64,
    pub report: laravel::db::Json<serde_json::Value>,
    pub answered_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
