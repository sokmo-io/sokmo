use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{php_versions, server_builds};
use crate::models::{Site, SitePhpChange};
use crate::services::{jobs, remote::Remote};

/// Moves a site to another PHP version, or removes the version that a failed try left: sends the job to
/// the server, and asks how it is going. Every minute it gets another chance.
#[derive(Queueable)]
pub struct ChangeSitePhp {
    pub change_id: u64,
}

impl ChangeSitePhp {
    /// Updating an old agent takes most of it.
    pub const TIMEOUT_MINUTES: i64 = 30;
}

#[job(
    name = "sites.change_php",
    queue = "high",
    tries = 1,
    timeout = ChangeSitePhp::TIMEOUT_MINUTES.minutes(),
    unique_for = (ChangeSitePhp::TIMEOUT_MINUTES + 1).minutes()
)]
impl ChangeSitePhp {
    fn unique_id(&self) -> u64 {
        self.change_id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        jobs::watch(|| Box::pin(php_versions::advance(&*remote, self.change_id))).await?;
        // A build can wait for it, such as one that asked for the extension.
        if let Some(change) = SitePhpChange::known().find(self.change_id).await?
            && let Some(site) = Site::for_job(change.site_id).await?
        {
            server_builds::next_on(change.changed_on(site.server_id)).await;
        }
        Ok(())
    }
}
