use laravel::config::Section;
use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::metrics;
use crate::config::sokmo::Sokmo;
use crate::models::{Server, ServerStatus};
use crate::services::remote::Remote;

/// Runs the health scripts on one server and stores the snapshot. One per server at a time; a
/// slow or unreachable server never holds up the others.
#[derive(Queueable)]
pub struct CollectServerMetrics {
    pub server: Server,
}

#[job(name = "servers.metrics", tries = 1, timeout = 4.minutes(), unique_for = 5.minutes())]
impl CollectServerMetrics {
    fn unique_id(&self) -> u64 {
        self.server.id
    }

    async fn handle(self, remote: Inject<dyn Remote>, config: Section<Sokmo>) -> laravel::Result<()> {
        // The server may have been removed or reset since the job was queued.
        let Some(server) = Server::find(self.server.id).await? else {
            return Ok(());
        };
        if server.status != ServerStatus::Ready {
            return Ok(());
        }

        metrics::collect(&server, &*remote, &config).await?;

        Ok(())
    }
}
