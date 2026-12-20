use laravel::model::model;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
pub struct ConnectToken {
    pub id: u64,
    pub team_id: u64,
    pub user_id: u64,
    pub server_id: u64,
    #[serde(skip)]
    pub token_hash: String,
    pub use_hostname: bool,
    #[default]
    pub detect_provider: bool,
    pub expires_at: Timestamp,
    pub used_at: Option<Timestamp>,
    #[serde(skip)]
    pub report: Option<Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ConnectToken {
    pub async fn for_server(id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::server_id.eq(id)).await
    }
}
