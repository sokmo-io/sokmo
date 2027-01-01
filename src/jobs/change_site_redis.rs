use laravel::config::Section;
use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::{claims, server_builds, site_redis};
use crate::config::sokmo::Sokmo;
use crate::models::{Site, SiteRedisChange};
use crate::services::{jobs, remote::Remote};

/// Goes on with one change of the Redis of a site, until it is over or has to wait. Every minute it gets another
/// chance.
#[derive(Queueable)]
pub struct ChangeSiteRedis {
    pub change_id: u64,
}

impl ChangeSiteRedis {
    /// Updating an old agent and a restart that waits for long jobs take most of it.
    pub const TIMEOUT_MINUTES: i64 = 40;
}

#[job(
    name = "sites.change_redis",
    queue = "high",
    tries = 1,
    timeout = ChangeSiteRedis::TIMEOUT_MINUTES.minutes(),
    unique_for = 2.minutes()
)]
impl ChangeSiteRedis {
    fn unique_id(&self) -> u64 {
        self.change_id
    }

    async fn handle(self, remote: Inject<dyn Remote>, config: Section<Sokmo>) -> laravel::Result<()> {
        let id = self.change_id;
        let options = config.deploy_options();
        // Two workers would write the environment at the same time. One that died gives way after 90 seconds.
        let work = jobs::watch(|| Box::pin(site_redis::advance(&*remote, &options, id)));
        claims::alone(&format!("redis-change:{id}"), work).await?;
        // A build can wait for it.
        if let Some(change) = SiteRedisChange::known().find(id).await?
            && let Some(site) = Site::for_job(change.site_id).await?
        {
            server_builds::next_on(site.server_id).await;
        }
        Ok(())
    }
}
