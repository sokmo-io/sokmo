use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;
use sokmo_engine::database::DatabaseKind;

use crate::models::Server;

/// A database program that does not take connections. One that does has no row. See
/// [`crate::actions::database_answers`].
#[model]
pub struct DatabaseMonitor {
    pub id: u64,
    pub server_id: u64,
    /// The key of a [`DatabaseKind`]. Read it with [`DatabaseMonitor::program`].
    pub kind: String,
    #[default]
    pub consecutive_failures: i32,
    /// When the current run of failed checks began. The outage has the start of all of it.
    pub failing_since: Timestamp,
    pub checked_at: Timestamp,
    /// Set after as many checks as for a site. Only from then on a page or a message says it. It stays while the
    /// program answers again and has not stayed well yet; `consecutive_failures` is 0 then.
    pub down_since: Option<Timestamp>,
    /// What systemd says about it: `running`, `restarting`, `failed` or `stopped`.
    pub unit_state: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

impl DatabaseMonitor {
    pub fn program(&self) -> DatabaseKind {
        DatabaseKind::from_key(&self.kind).unwrap_or_default()
    }

    /// systemd says that it runs, so a start would do nothing.
    pub fn runs(&self) -> bool {
        self.unit_state.as_deref() == Some("running")
    }
}
