use laravel::model::model;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
pub struct Passkey {
    pub id: u64,
    #[serde(skip)]
    pub user_id: u64,
    pub name: String,
    #[serde(skip)]
    pub credential_id: String,
    #[serde(skip)]
    pub credential: Value,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    #[serde(skip)]
    pub updated_at: Timestamp,
}

impl Passkey {
    pub async fn for_user(user_id: u64) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::user_id.eq(user_id))
            .order_by(Self::id)
            .get()
            .await
    }
}
