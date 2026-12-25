use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::server_builds;
use crate::services::{github::GitHub, jobs, remote::Remote};

/// Builds a site on its own server: sends the job when it is its turn, and asks how it is going. Every minute
/// it gets another chance.
#[derive(Queueable)]
pub struct BuildSite {
    pub build_id: u64,
}

impl BuildSite {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

#[job(
    name = "sites.build",
    queue = "high",
    tries = 1,
    timeout = BuildSite::TIMEOUT_MINUTES.minutes(),
    unique_for = (BuildSite::TIMEOUT_MINUTES + 1).minutes()
)]
impl BuildSite {
    fn unique_id(&self) -> u64 {
        self.build_id
    }

    async fn handle(self, remote: Inject<dyn Remote>, github: Inject<GitHub>) -> laravel::Result<()> {
        jobs::watch(|| Box::pin(server_builds::advance(&*remote, &github, self.build_id))).await
    }
}
