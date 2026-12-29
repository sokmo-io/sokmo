mod after_restore;
mod install;
mod rescue;

use laravel::config::Config;
use laravel::container::Inject;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::actions::{
    backup_plans, backup_retention, backup_seals, backups, builds, claims, cloudflare, connect, database_programs,
    droplets, favicons, health, metrics, missed_builds, panel_copies, panel_updates, php_versions, recovery,
    restore_leftovers, restore_tests, restores, retention, server_builds, server_changes, server_composers,
    server_pairs, site_redis, status_domains,
};
use crate::jobs::{AskDatabases, CheckSites, TidyPanelCopies};
use crate::notifications;
use crate::services::panel_updater::PanelUpdater;
use crate::services::public_http::Resolver;
use crate::services::remote::Remote;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule, config: &Config) {
    schedule.call(crate::actions::oauth::prune).name("oauth.prune").daily();

    schedule
        .call(favicons::refresh_due)
        .name("sites.refresh-favicons")
        .every_five_minutes()
        .without_overlapping_for(5.minutes());

    schedule
        .call(keep_cloudflare_current)
        .name("servers.cloudflare-networks")
        .hourly()
        .without_overlapping_for(30.minutes());

    schedule
        .call(health::prune_uptime_days)
        .name("sites.prune-uptime-days")
        .daily()
        .without_overlapping_for(5.minutes());

    schedule
        .call(health::prune_answer_hours)
        .name("sites.prune-answer-hours")
        .daily()
        .without_overlapping_for(5.minutes());

    schedule
        .call(retention::delete_old_history)
        .name("panel.delete-old-history")
        .daily()
        .without_overlapping_for(1.hour());

    schedule.command("queue:flush --hours=720").daily();

    schedule
        .call(panel_updates::check_daily)
        .name("panel.look-for-release")
        .cron(panel_updates::looks_at(&config.app.url))
        .without_overlapping_for(5.minutes());

    schedule
        .call(follow_panel_update)
        .name("panel.follow-update")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(check_sites)
        .name("sites.health-checks")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(ask_databases)
        .name("servers.ask-databases")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(status_domains::check_due)
        .name("status-pages.check-domains")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(recover_lost_runs)
        .name("panel.recover-lost-runs")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(builds::finish_pending)
        .name("github.finish-pending-builds")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule.call(move_backups_along).name(BACKUPS).every_minute();

    schedule
        .call(panel_copies::move_along)
        .name("panel.move-copies-along")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(panel_copies::tell)
        .name("panel.tell-copies")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(tidy_panel_copies)
        .name("panel.tidy-copies")
        .hourly()
        .without_overlapping_for(5.minutes());

    schedule.call(move_restores_along).name(RESTORES).every_minute();

    changes_of_sites(schedule);

    schedule
        .call(move_builds_along)
        .name("sites.move-builds-along")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(move_installations_along)
        .name("servers.move-installations-along")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(backup_plans::tell)
        .name("backups.tell")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(restore_tests::tell)
        .name("restores.tell")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(server_changes::tell)
        .name("servers.tell-changes")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(backup_retention::delete_old)
        .name("backups.delete-old")
        .hourly()
        .without_overlapping_for(5.minutes());

    schedule
        .call(backup_seals::seal_old)
        .name("backups.seal-old")
        .hourly()
        .without_overlapping_for(5.minutes());

    schedule
        .call(notifications::release_held)
        .name("notifications.release-held")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(notifications::send_digests)
        .name("notifications.daily-summaries")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(notifications::escalate_outages)
        .name("notifications.escalate")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(notifications::prune_outages)
        .name("notifications.prune-outages")
        .daily()
        .without_overlapping_for(5.minutes());

    // A lock left by a crash must not silence it for long.
    schedule
        .call(notifications::send_heartbeat)
        .name("panel.sign-of-life")
        .every_minute()
        .without_overlapping_for(1.minute());

    schedule
        .call(missed_builds::look_everywhere)
        .name("github.look-for-builds")
        .every_ten_minutes()
        .without_overlapping_for(10.minutes());

    schedule
        .call(connect::expire_drafts)
        .name("servers.expire-drafts")
        .every_five_minutes()
        .without_overlapping_for(10.minutes());

    schedule
        .call(droplets::follow_up)
        .name("servers.follow-droplets")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(server_pairs::follow_up)
        .name("servers.follow-pairs")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(collect_server_metrics)
        .name("servers.metrics")
        .every_minute()
        .without_overlapping_for(5.minutes());
}

/// `GET /up` on every live site, every minute.
pub async fn check_sites() -> laravel::Result<()> {
    CheckSites.dispatch().await?;
    Ok(())
}

/// Cloudflare's networks, read once a day and given to the servers with sites behind it.
pub async fn keep_cloudflare_current(remote: Inject<dyn Remote>) -> laravel::Result<()> {
    Box::pin(cloudflare::keep_current(&*remote)).await
}

/// Whether the databases of the sites take connections, every minute.
pub async fn ask_databases() -> laravel::Result<()> {
    AskDatabases.dispatch().await?;
    Ok(())
}

/// Healthy servers report every five minutes. Check for due retries every minute.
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

const BACKUPS: &str = "backups.move-along";
const RESTORES: &str = "restores.move-along";

/// Starts waiting backups and asks about running ones. See [`backups`].
pub async fn move_backups_along(resolver: Inject<Resolver>) -> laravel::Result<()> {
    claims::alone(BACKUPS, Box::pin(backups::move_along(&resolver))).await
}

/// Old copies of the panel itself, every hour. See [`panel_copies`].
pub async fn tidy_panel_copies() -> laravel::Result<()> {
    TidyPanelCopies.dispatch().await?;
    Ok(())
}

/// Puts the weekly tests that are due in line, sends the waiting steps of restores and asks about
/// running ones. See [`restores`] and [`restore_tests`].
pub async fn move_restores_along() -> laravel::Result<()> {
    claims::alone(RESTORES, check_restores()).await
}

async fn check_restores() -> laravel::Result<()> {
    if let Err(error) = Box::pin(restore_tests::start_due()).await {
        tracing::error!(%error, "could not start the weekly restore tests");
    }
    if let Err(error) = Box::pin(restore_leftovers::move_along()).await {
        tracing::error!(%error, "could not go on with what restores left");
    }
    Box::pin(restores::move_along()).await
}

fn changes_of_sites(schedule: &mut Schedule) {
    schedule
        .call(move_php_changes_along)
        .name("sites.move-php-changes-along")
        .every_minute()
        .without_overlapping_for(5.minutes());

    schedule
        .call(move_redis_changes_along)
        .name("sites.move-redis-changes-along")
        .every_minute()
        .without_overlapping_for(5.minutes());
}

/// Goes on with changes of a site's PHP version. See [`php_versions`].
pub async fn move_php_changes_along() -> laravel::Result<()> {
    Box::pin(php_versions::move_along()).await
}

/// Goes on with changes of the Redis of a site. See [`site_redis`].
pub async fn move_redis_changes_along() -> laravel::Result<()> {
    Box::pin(site_redis::move_along()).await
}

/// Goes on with builds on the servers of the sites, and with changes of their Composer. See [`server_builds`].
pub async fn move_builds_along() -> laravel::Result<()> {
    Box::pin(server_builds::move_along()).await?;
    Box::pin(server_composers::move_along()).await
}

/// Goes on with database programs that a server is getting. See [`database_programs`].
pub async fn move_installations_along() -> laravel::Result<()> {
    Box::pin(database_programs::move_along()).await
}

/// Starts a panel update that waits, and records one that ended.
pub async fn follow_panel_update(updater: Inject<PanelUpdater>) -> laravel::Result<()> {
    Box::pin(panel_updates::follow_up(&updater)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::Application;
    use std::time::Duration;

    #[laravel::test(app = crate::testing::in_memory)]
    async fn a_cut_off_check_gives_way_within_two_minutes(app: Application) -> laravel::Result<()> {
        tokio::time::pause();
        app.freeze_time();
        for name in [BACKUPS, RESTORES] {
            let mut check = Box::pin(claims::alone(name, std::future::pending()));
            // A slow check lives past its first 90 seconds.
            for _ in 0..6 {
                tokio::select! {
                    biased;
                    _ = &mut check => panic!("the check ended early"),
                    () = tokio::time::sleep(Duration::from_secs(21)) => {}
                }
                app.travel(21.seconds());
            }

            // The panel stops here without releasing the lock.
            let mut runs = 0;
            claims::alone(name, async {
                runs += 1;
                Ok(())
            })
            .await?;
            assert_eq!(runs, 0, "{name} ran twice");
            app.travel(2.minutes());
            claims::alone(name, async {
                runs += 1;
                Ok(())
            })
            .await?;
            assert_eq!(runs, 1, "{name} is still waiting");
        }
        Ok(())
    }
}
