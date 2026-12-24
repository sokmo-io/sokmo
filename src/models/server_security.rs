use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::models::Server;

/// The agent's last answer about the security of a server, and what the rules made of it. See
/// [`crate::actions::security`].
#[model]
pub struct ServerSecurity {
    pub id: u64,
    pub server_id: u64,
    pub facts: Option<Json<Value>>,
    pub checks: Option<Json<Value>>,
    #[default]
    pub memory: Json<Value>,
    /// Somebody wants to know now.
    pub requested_at: Option<Timestamp>,
    /// The last time Sokmo asked, also when no answer came.
    pub asked_at: Option<Timestamp>,
    pub looked_at: Option<Timestamp>,
    pub certificates_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Something that stays as it is on purpose, for a while.
#[model(route_key = "public_id")]
pub struct SecurityAcceptance {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub server_id: u64,
    pub user_id: Option<u64>,
    pub user_name: String,
    /// See [`sokmo_engine::security::Kind`].
    pub kind: String,
    pub subjects: Json<Vec<String>>,
    /// What it was called when somebody accepted it.
    pub title: String,
    pub reason: String,
    pub until: Timestamp,
    /// Somebody took it back before that.
    pub ended_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}
