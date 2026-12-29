use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{backup_retention, claims};
use crate::services::public_http::Resolver;

/// Deletes the backups of one bucket that are past their time. Each bucket has its own job, so one
/// that does not answer holds up only itself.
#[derive(Queueable)]
pub struct DeleteOldBackups {
    pub storage_connection_id: u64,
}

impl DeleteOldBackups {
    const TIMEOUT_MINUTES: i64 = 30;
}

#[job(
    name = "backups.delete-old",
    queue = "background",
    tries = 1,
    timeout = DeleteOldBackups::TIMEOUT_MINUTES.minutes(),
    unique_for = super::BACKUP_UNIQUE_MINUTES.minutes()
)]
impl DeleteOldBackups {
    fn unique_id(&self) -> u64 {
        self.storage_connection_id
    }

    async fn handle(self, resolver: Inject<Resolver>) -> laravel::Result<()> {
        let name = format!("backups:{}:delete-old", self.storage_connection_id);
        let work = Box::pin(backup_retention::delete_from(&resolver, self.storage_connection_id));
        claims::alone(&name, work).await
    }
}
