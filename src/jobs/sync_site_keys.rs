use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::site_keys;
use crate::models::Site;
use crate::services::remote::Remote;

/// Sends a site's SSH keys to its server after someone left the team or a key was taken off. When every
/// try fails, the upkeep of the server still brings it in step.
#[derive(Clone, Queueable)]
pub struct SyncSiteKeys {
    pub site_id: u64,
}

// Long enough to update an old agent first, which the sync does when it has to.
#[job(name = "sites.sync_keys", queue = "high", tries = 3, backoff = [30.seconds(), 2.minutes()], timeout = 15.minutes())]
impl SyncSiteKeys {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        // Also with a language that only a newer panel knows: taking a key off has to work there too.
        let Some(site) = Site::query().use_write_connection().find(self.site_id).await? else {
            return Ok(());
        };
        if site.ssh_keys_synced_version >= site.ssh_keys_version {
            return Ok(());
        }
        // One change can start this job for many sites of a server.
        Box::pin(site_keys::sync_again(&*remote, &site)).await?;
        Ok(())
    }
}
