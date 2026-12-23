use std::time::Duration;

use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::php_versions;
use crate::services::remote::Remote;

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

/// Someone watches, so it looks often, up to the next minute.
const LOOKS: usize = 28;
const PAUSE: Duration = Duration::from_secs(2);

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
        for look in 0..LOOKS {
            if look > 0 {
                tokio::time::sleep(PAUSE).await;
            }
            if !Box::pin(php_versions::advance(&*remote, self.change_id)).await? {
                break;
            }
        }
        Ok(())
    }
}
