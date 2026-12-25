use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::backups;
use crate::services::{public_http::Resolver, remote::Remote};

/// Asks about a running backup, or removes what an ended one left in storage.
#[derive(Queueable)]
pub struct FollowBackup {
    pub backup_id: u64,
}

impl FollowBackup {
    const TIMEOUT_MINUTES: i64 = 12;
}

/// Small databases are done in seconds, so nobody should wait for the next minute to see it.
const LOOKS: usize = 9;
const PAUSE: std::time::Duration = std::time::Duration::from_secs(5);

#[job(
    name = "backups.follow",
    queue = "background",
    tries = 1,
    timeout = FollowBackup::TIMEOUT_MINUTES.minutes(),
    unique_for = (FollowBackup::TIMEOUT_MINUTES + 1).minutes()
)]
impl FollowBackup {
    fn unique_id(&self) -> u64 {
        self.backup_id
    }

    async fn handle(self, remote: Inject<dyn Remote>, resolver: Inject<Resolver>) -> laravel::Result<()> {
        for look in 0..backups::looks(self.backup_id, LOOKS).await? {
            if look > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            if !Box::pin(backups::follow(&*remote, &resolver, self.backup_id)).await? {
                backups::after_job(self.backup_id).await?;
                break;
            }
            // The worker is free for others until the next minute.
            if backups::only_waits_for_storage(self.backup_id).await? {
                break;
            }
        }
        backups::clean_up(&resolver, self.backup_id).await
    }
}
