use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A browser that stays signed in. Deleting the row is what revokes it...
#[model(route_key = "public_id")]
pub struct RememberedDevice {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub user_id: u64,
    pub name: String,
    pub ip_address: Option<String>,
    /// SHA-256 of the secret in the device's cookie...
    #[serde(skip)]
    pub token_hash: String,
    /// The secret before the last rotation, to tell a slow second tab from a stolen copy...
    #[serde(skip)]
    pub previous_token_hash: Option<String>,
    /// Whether the browser has sent the current secret back, so it surely received it...
    #[default]
    #[serde(skip)]
    pub token_confirmed: bool,
    /// Counts rotations. A session belongs to one of them, so a later one ends it...
    #[default]
    #[serde(skip)]
    pub generation: i32,
    /// Ties the device to the password it was remembered with...
    #[serde(skip)]
    pub credentials_hash: String,
    #[serde(skip)]
    pub rotated_at: Timestamp,
    pub last_used_at: Timestamp,
    pub expires_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl RememberedDevice {
    pub async fn for_user(user_id: u64) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::user_id.eq(user_id) & Self::expires_at.gt(laravel::now()))
            .order_by(Self::last_used_at.desc())
            .order_by(Self::id.desc())
            .get()
            .await
    }
}
