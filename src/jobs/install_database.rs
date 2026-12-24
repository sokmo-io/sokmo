use std::time::Duration;

use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::database_programs;
use crate::services::remote::Remote;

/// Installs a database program on a server: sends the job, and asks how it is going. Every minute it gets
/// another chance.
#[derive(Queueable)]
pub struct InstallDatabase {
    pub server_database_id: u64,
}

impl InstallDatabase {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

/// Someone watches, so it looks often, up to the next minute.
const LOOKS: usize = 28;
const PAUSE: Duration = Duration::from_secs(2);

#[job(
    name = "servers.install_database",
    queue = "high",
    tries = 1,
    timeout = InstallDatabase::TIMEOUT_MINUTES.minutes(),
    unique_for = (InstallDatabase::TIMEOUT_MINUTES + 1).minutes()
)]
impl InstallDatabase {
    fn unique_id(&self) -> u64 {
        self.server_database_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        for look in 0..LOOKS {
            if look > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            if !Box::pin(database_programs::advance(&*remote, self.server_database_id)).await? {
                break;
            }
        }
        Ok(())
    }
}
