mod install;

use laravel::container::Inject;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::actions::{connect, health, metrics, recovery};
use crate::services::remote::Remote;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.call(crate::actions::oauth::prune).name("oauth.prune").daily();

    schedule
        .call(health::prune_uptime_days)
        .name("sites.prune-uptime-days")
        .daily()
        .without_overlapping_for(5.minutes());

    schedule
        .call(check_sites)
        .name("sites.health-checks")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(recover_lost_runs)
        .name("panel.recover-lost-runs")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(connect::expire_drafts)
        .name("servers.expire-drafts")
        .every_five_minutes()
        .without_overlapping_for(10.minutes());

    schedule
        .call(collect_server_metrics)
        .name("servers.metrics")
        .every_five_minutes()
        .without_overlapping_for(5.minutes());
}

/// `GET /up` on every live site, every minute.
pub async fn check_sites(remote: Inject<dyn Remote>) -> laravel::Result<()> {
    // Boxed: these futures are large enough to overflow a runtime thread's stack in debug builds.
    Box::pin(health::check_all(&*remote.health())).await
}

/// Disk, memory, load and pending updates of every ready server, every 5 minutes. Each server
/// gets its own queued job.
pub async fn collect_server_metrics() -> laravel::Result<()> {
    Box::pin(metrics::collect_all()).await
}

/// Deploys, site setups and provisioning runs that a dead queue worker left marked as running, every
/// minute. See [`recovery`].
pub async fn recover_lost_runs() -> laravel::Result<()> {
    let recovered = Box::pin(recovery::recover_lost_runs()).await?;
    if recovered != recovery::Recovered::default() {
        tracing::warn!(?recovered, "marked runs the panel lost track of as failed");
    }
    Ok(())
}
