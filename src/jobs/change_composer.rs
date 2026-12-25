use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{server_builds, server_composers};
use crate::services::{jobs, remote::Remote};

/// Gives a server another Composer for its builds. Every minute it gets another chance.
#[derive(Queueable)]
pub struct ChangeComposer {
    pub server_id: u64,
}

impl ChangeComposer {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

#[job(
    name = "servers.composer",
    queue = "high",
    tries = 1,
    timeout = ChangeComposer::TIMEOUT_MINUTES.minutes(),
    unique_for = (ChangeComposer::TIMEOUT_MINUTES + 1).minutes()
)]
impl ChangeComposer {
    fn unique_id(&self) -> u64 {
        self.server_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        jobs::watch(|| Box::pin(server_composers::advance(&*remote, self.server_id))).await?;
        server_builds::next_on(self.server_id).await;
        Ok(())
    }
}
