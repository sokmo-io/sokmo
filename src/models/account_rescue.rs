use laravel::model::model;
use laravel::time::Timestamp;

use crate::models::User;
use crate::services::trusted_devices;

/// An open link that gives an account a new password. Root on the panel's server made it.
#[model]
pub struct AccountRescue {
    pub id: u64,
    pub user_id: u64,
    /// SHA-256 of the secret in the link...
    #[serde(skip)]
    pub token_hash: String,
    /// Whether the second factors go with the old password.
    pub second_factor: bool,
    /// The password and the sessions it was made for. Any change of them ends the link...
    #[serde(skip)]
    pub credentials_hash: String,
    pub expires_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl AccountRescue {
    pub fn is_open_for(&self, user: &User) -> bool {
        self.user_id == user.id
            && self.expires_at > laravel::now().timestamp()
            && self.credentials_hash == trusted_devices::credentials_hash(user)
    }
}
