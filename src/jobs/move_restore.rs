use std::time::Duration;

use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{restore_tests, restores};
use crate::services::{public_http::Resolver, remote::Remote};

/// Sends the next job of a restore to its server, and asks how it is going. Every minute it gets
/// another chance.
#[derive(Queueable)]
pub struct MoveRestore {
    pub restore_id: u64,
}

impl MoveRestore {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

/// Someone watches a restore, so it looks often, up to the next minute.
const LOOKS: usize = 19;
const PAUSE: Duration = Duration::from_secs(3);

#[job(
    name = "restores.move",
    queue = "background",
    tries = 1,
    timeout = MoveRestore::TIMEOUT_MINUTES.minutes(),
    unique_for = (MoveRestore::TIMEOUT_MINUTES + 1).minutes()
)]
impl MoveRestore {
    fn unique_id(&self) -> u64 {
        self.restore_id
    }

    async fn handle(self, remote: Inject<dyn Remote>, resolver: Inject<Resolver>) -> laravel::Result<()> {
        for look in 0..LOOKS {
            if look > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            if !Box::pin(restores::advance(&*remote, &resolver, self.restore_id)).await? {
                break;
            }
        }
        restore_tests::after_job(self.restore_id).await
    }
}
