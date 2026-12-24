use laravel::container::Inject;
use laravel::queue::{Attempt, Queueable, job};

use crate::actions::server_pairs;
use crate::services::remote::Remote;

/// Installs the database program of a new pair, and proves that its app server reaches it. While it waits
/// for a server, the end of that server's setup and the minute's check bring it back.
#[derive(Queueable)]
pub struct ConnectServerPair {
    pub pair_id: u64,
}

#[job(
    name = "servers.connect-pair",
    queue = "high",
    retry_for = 40.minutes(),
    max_errors = 3,
    timeout = server_pairs::CLAIM_MINUTES.minutes(),
    unique_for = 45.minutes()
)]
impl ConnectServerPair {
    fn unique_id(&self) -> u64 {
        self.pair_id
    }

    async fn handle(self, attempt: &Attempt, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        if let Some(delay) = Box::pin(server_pairs::advance(&*remote, self.pair_id)).await? {
            attempt.release(delay);
        }
        Ok(())
    }
}
