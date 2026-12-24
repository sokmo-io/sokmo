use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use super::FollowBackup;
use crate::actions::backups;
use crate::services::{public_http::Resolver, remote::Remote};

/// Starts one waiting backup, unless a deploy or another backup is in its way. Every minute it
/// gets another chance.
#[derive(Queueable)]
pub struct StartBackup {
    pub backup_id: u64,
}

impl StartBackup {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

#[job(
    name = "backups.start",
    queue = "background",
    tries = 1,
    timeout = StartBackup::TIMEOUT_MINUTES.minutes(),
    unique_for = (StartBackup::TIMEOUT_MINUTES + 1).minutes()
)]
impl StartBackup {
    fn unique_id(&self) -> u64 {
        self.backup_id
    }

    async fn handle(self, remote: Inject<dyn Remote>, resolver: Inject<Resolver>) -> laravel::Result<()> {
        let backup_id = self.backup_id;
        if Box::pin(backups::start(&*remote, &resolver, backup_id)).await? {
            FollowBackup { backup_id }.dispatch().await?;
        } else {
            backups::after_job(backup_id).await?;
        }
        Ok(())
    }
}
