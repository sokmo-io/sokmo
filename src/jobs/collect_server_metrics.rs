use laravel::config::Section;
use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::metrics;
use crate::config::sokmo::Sokmo;
use crate::models::{CHECK_LOCK_MINUTES, Server, ServerStatus};
use crate::services::remote::Remote;

/// Runs the health scripts on one server and stores the snapshot. Only one poll per server at a time.
#[derive(Queueable)]
pub struct CollectServerMetrics {
    pub server: Server,
}

#[job(name = "servers.metrics", queue = "background", tries = 1, timeout = 4.minutes(), unique_for = CHECK_LOCK_MINUTES.minutes())]
impl CollectServerMetrics {
    fn unique_id(&self) -> u64 {
        self.server.id
    }

    async fn handle(self, remote: Inject<dyn Remote>, config: Section<Sokmo>) -> laravel::Result<()> {
        // The server may have been removed or reset since the job was queued.
        let Some(server) = Server::find(self.server.id).await? else {
            return Ok(());
        };
        if server.known_status() != ServerStatus::Ready
            || server.next_metrics_at.is_some_and(|at| at > laravel::now().timestamp())
        {
            return Ok(());
        }

        Box::pin(metrics::collect(&server, &*remote, &config)).await?;

        Ok(())
    }
}
