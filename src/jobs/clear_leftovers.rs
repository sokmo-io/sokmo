use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{claims, restore_leftovers};
use crate::services::remote::Remote;

/// Asks one server to remove what its lost restores may have left. The next minute tries again.
#[derive(Queueable)]
pub struct ClearLeftovers {
    pub server_id: u64,
}

impl ClearLeftovers {
    const TIMEOUT_MINUTES: i64 = 10;
}

#[job(
    name = "restores.clear_leftovers",
    queue = "background",
    tries = 1,
    timeout = ClearLeftovers::TIMEOUT_MINUTES.minutes(),
    unique_for = super::BACKUP_UNIQUE_MINUTES.minutes()
)]
impl ClearLeftovers {
    fn unique_id(&self) -> u64 {
        self.server_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let name = format!("restores:{}:clear-leftovers", self.server_id);
        let work = Box::pin(restore_leftovers::clear(&*remote, self.server_id));
        claims::alone(&name, work).await
    }
}
