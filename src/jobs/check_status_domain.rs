use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::status_domains;
use crate::services::{dns, public_http};

/// Looks up where the domain of a status page points, and whether the page answers there.
#[derive(Queueable)]
pub struct CheckStatusDomain {
    pub page_id: u64,
}

#[job(
    name = "status-pages.check-domain",
    queue = "background",
    tries = 1,
    timeout = 90.seconds(),
    unique_for = 5.minutes()
)]
impl CheckStatusDomain {
    fn unique_id(&self) -> u64 {
        self.page_id
    }

    async fn handle(self, dns: Inject<dyn dns::Resolver>, http: Inject<public_http::Resolver>) -> laravel::Result<()> {
        Box::pin(status_domains::inspect(self.page_id, &*dns, &http)).await
    }
}
