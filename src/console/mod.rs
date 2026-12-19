mod install;

use laravel::container::Inject;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::actions::{health, metrics};
use crate::services::remote::Remote;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule
        .call(check_sites)
        .name("sites.health-checks")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(collect_server_metrics)
        .name("servers.metrics")
        .every_five_minutes()
        .without_overlapping_for(5.minutes());
}

/// `GET /up` on every live site, every minute.
pub async fn check_sites(remote: Inject<dyn Remote>) -> laravel::Result<()> {
    health::check_all(&*remote.health()).await
}

/// Disk, memory, load and pending updates of every ready server, every 5 minutes. Each server
/// gets its own queued job.
pub async fn collect_server_metrics() -> laravel::Result<()> {
    metrics::collect_all().await
}
