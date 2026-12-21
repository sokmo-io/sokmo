use laravel::container::Inject;
use laravel::queue::{Queueable, job};

use crate::actions::health;
use crate::services::remote::Remote;

#[derive(Queueable)]
pub struct CheckSites;

#[job(name = "sites.health-checks", queue = "background", tries = 1, timeout = 4.minutes(), unique_for = 5.minutes())]
impl CheckSites {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        Box::pin(health::check_all(&*remote.polling_health())).await
    }
}
