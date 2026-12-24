use laravel::model::model;
use laravel::time::Timestamp;

/// A database without a site: its site was removed, or uses another one now.
#[model]
pub struct KeptDatabase {
    pub id: u64,
    pub server_id: u64,
    pub name: String,
    /// The key of a `DatabaseKind`.
    pub kind: String,
    /// The domain that its site had.
    pub domain: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
