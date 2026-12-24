use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;
use sokmo_engine::agent::DatabaseIdentity;

/// The login of a removed site that its database server has not closed yet.
#[model]
pub struct OpenDatabaseLogin {
    pub id: u64,
    pub team_id: u64,
    pub server_id: u64,
    /// The domain that the site had.
    pub domain: String,
    /// It holds the ID of the site, so a new site with the same name keeps its own login.
    pub database: Json<DatabaseIdentity>,
    #[default]
    pub tries: i32,
    pub next_try_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
