use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;
use sokmo_engine::CloudflareNetworks;

/// The networks that Cloudflare visits servers from, as it published them last. The table has exactly one row.
#[model]
pub struct CloudflareList {
    pub id: u64,
    pub networks: Option<Json<CloudflareNetworks>>,
    /// When a good list was read last.
    pub checked_at: Option<Timestamp>,
    /// Why the newest one was not taken.
    pub problem: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl CloudflareList {
    pub async fn current() -> laravel::Result<Self> {
        Self::query().first_or_fail().await
    }

    /// Until a newer one came, the list that is in the panel itself.
    pub fn list(&self) -> CloudflareNetworks {
        self.networks.as_ref().map(|list| list.0.clone()).unwrap_or_default()
    }
}
