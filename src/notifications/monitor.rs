//! Turning the minute-by-minute `/up` checks into incidents: one alert when a site has failed
//! enough checks in a row, and one message when it answers again.

use laravel::db;
use laravel::model::{BelongsTo, create, model, update};
use laravel::time::Timestamp;

use crate::actions::incidents::silent_since;
use crate::actions::server_changes::{self, Near};
use crate::actions::what_changed::WhatChanged;
use crate::actions::{database_answers, server_alerts};
use crate::models::Site;
use crate::notifications::{
    NotificationSettings, SeenOutage, Subject, notify, notify_with, outage_ended, outage_failed, site_down,
    site_recovered,
};
use crate::support::writes::once;

/// A site's run of failed checks, and whether the team has been told it is down.
#[model(table = "site_monitors")]
pub struct SiteMonitor {
    pub id: u64,
    pub site_id: u64,
    #[default]
    pub consecutive_failures: i32,
    /// When the current run of failed checks began.
    pub failing_since: Option<Timestamp>,
    /// Set when the team was told the site is down; cleared when it recovers.
    pub down_since: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

/// Records one check of `site` (`status_code` 0 means no answer) and sends the down or recovered
/// message when the check starts or ends an incident. A site that fails because its server is down
/// stays quiet: the server's own alert covers it. So does one whose database program stopped. Each write is conditional, so a second
/// check of the same answer never sends the same message twice. The state is saved with its message
/// or not at all, so the next check tries both again. Errors are logged, not returned: the
/// remaining sites still get checked.
pub async fn observe(site: &Site, status_code: i32) {
    if let Err(error) = record(site, status_code).await {
        tracing::error!(%error, site.id = site.id, "could not record the site's incident state");
    }
}

async fn record(site: &Site, status_code: i32) -> laravel::Result<()> {
    let monitor = match SiteMonitor::first_where(SiteMonitor::site_id.eq(site.id)).await? {
        Some(monitor) => monitor,
        None => once(create!(SiteMonitor { site_id: site.id })).await?,
    };
    let this_site = SiteMonitor::query().filter(SiteMonitor::site_id.eq(site.id));
    let now = laravel::now().timestamp();
    // Each failed check updates the row. Nobody knows how the site was in a longer time without one.
    let unseen = monitor.consecutive_failures > 0 && monitor.updated_at < silent_since(now);

    if status_code == 200 {
        if monitor.down_since.is_none() {
            if monitor.consecutive_failures > 0 {
                update!(this_site {
                    consecutive_failures: 0,
                    failing_since: None::<Timestamp>,
                })
                .await?;
            }
            return Ok(());
        }

        return db::transaction(async |_| {
            keep(site).await?;
            let recovered = update!(this_site.filter(SiteMonitor::down_since.is_not_null()) {
                consecutive_failures: 0,
                failing_since: None::<Timestamp>,
                down_since: None::<Timestamp>,
            })
            .await?;
            if recovered == 1 {
                let since = monitor.failing_since.or(monitor.down_since);
                let outage = SeenOutage {
                    lasted: since.map(|since| now.duration_since(since).unsigned_abs()),
                    seen_until: unseen.then_some(monitor.updated_at),
                    // A new run of failures began after the alert, so there was a time without checks.
                    before: monitor.down_since < monitor.failing_since,
                };
                let told = outage_ended(Subject::Site(site)).await?;
                Box::pin(notify_with(site_recovered(site, &outage), &told)).await?;
            }
            Ok(())
        })
        .await;
    }

    let failing_since = match monitor.failing_since {
        Some(since) if monitor.consecutive_failures > 0 && !unseen => {
            once(update!(this_site.clone() { consecutive_failures += 1 })).await?;
            since
        }
        _ => {
            once(update!(this_site.clone() {
                consecutive_failures: 1,
                failing_since: now,
            }))
            .await?;
            server_alerts::check_soon(site).await?;
            now
        }
    };

    if monitor.down_since.is_some() {
        return outage_failed(Subject::Site(site), failing_since).await;
    }
    let threshold = NotificationSettings::current().down_after_checks.max(1);
    let threshold = i32::try_from(threshold).unwrap_or(i32::MAX);
    let failures = if unseen {
        1
    } else {
        monitor.consecutive_failures.saturating_add(1)
    };
    if failures < threshold || server_alerts::explains(site, failing_since).await? {
        return Ok(());
    }
    if database_answers::explained(std::slice::from_ref(site))
        .await?
        .contains(&site.id)
    {
        return Ok(());
    }
    // An error here must not cost the alert.
    let near = server_changes::near(site, failing_since)
        .await
        .inspect_err(|error| tracing::warn!(%error, site.id = site.id, "could not read what changed on the server"))
        .unwrap_or(Near::Nothing);
    match near {
        Near::Wait => return Ok(()),
        Near::Change(change) => match Box::pin(server_changes::tell_sites(&change, site)).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => {
                tracing::error!(%error, site.id = site.id, "could not send one message for the server's sites")
            }
        },
        Near::Nothing => {}
    }
    // The alert goes out without it when it cannot be read.
    let changed = WhatChanged::before(site, failing_since)
        .await
        .inspect_err(|error| tracing::warn!(%error, site.id = site.id, "could not read what changed on the site"))
        .ok();
    db::transaction(async |_| {
        keep(site).await?;
        let opened = update!(this_site
            .filter(SiteMonitor::down_since.is_null())
            .filter(SiteMonitor::consecutive_failures.ge(threshold)) {
            down_since: laravel::now(),
        })
        .await?;
        if opened == 1 {
            outage_failed(Subject::Site(site), failing_since).await?;
            let failures = u32::try_from(failures).unwrap_or(u32::MAX);
            Box::pin(notify(site_down(site, failures, status_code, changed.as_ref()))).await?;
        }
        Ok(())
    })
    .await
}

/// Takes the site before its monitor, as a removal does, so the two cannot wait for each other.
async fn keep(site: &Site) -> laravel::Result<()> {
    let id = i64::try_from(site.id)?;
    db::query!("SELECT id FROM sites WHERE id = {id} FOR KEY SHARE")
        .statement()
        .await?;
    Ok(())
}
