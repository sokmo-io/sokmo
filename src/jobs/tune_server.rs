use laravel::config::Section;
use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::tuning;
use crate::config::sokmo::Sokmo;
use crate::services::dns;
use crate::services::remote::Remote;

/// Takes the next site of a tuning, and sends itself again for the one after it. When it stops halfway, the
/// minute's check goes on.
#[derive(Queueable)]
pub struct TuneServer {
    pub tuning_id: u64,
}

#[job(name = "servers.tune", queue = "high", tries = 1, timeout = 30.minutes())]
impl TuneServer {
    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        dns: Inject<dyn dns::Resolver>,
        config: Section<Sokmo>,
    ) -> laravel::Result<()> {
        Box::pin(tuning::advance(
            &*remote,
            &*dns,
            &config.deploy_options(),
            self.tuning_id,
        ))
        .await
    }
}
