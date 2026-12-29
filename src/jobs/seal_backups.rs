use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{backup_seals, claims};
use crate::services::public_http::Resolver;

/// Reads the start of the backups of one bucket whose key the panel does not know yet.
#[derive(Queueable)]
pub struct SealBackups {
    pub storage_connection_id: u64,
}

impl SealBackups {
    const TIMEOUT_MINUTES: i64 = 30;
}

#[job(
    name = "backups.seal",
    queue = "background",
    tries = 1,
    timeout = SealBackups::TIMEOUT_MINUTES.minutes(),
    unique_for = super::BACKUP_UNIQUE_MINUTES.minutes()
)]
impl SealBackups {
    fn unique_id(&self) -> u64 {
        self.storage_connection_id
    }

    async fn handle(self, resolver: Inject<Resolver>) -> laravel::Result<()> {
        let name = format!("backups:{}:seal", self.storage_connection_id);
        let work = Box::pin(backup_seals::seal_in(&resolver, self.storage_connection_id));
        claims::alone(&name, work).await
    }
}
