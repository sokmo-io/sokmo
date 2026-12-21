//! The minute-by-minute `/up` check of every live site: the pulse on the site page.

use laravel::model::{create, update};
use laravel::task;
use sokmo_engine::HealthChecker;

use crate::models::{HealthCheck, PULSE_LENGTH, Site, SiteStatus};
use crate::notifications;

/// How many sites are checked at once.
const CONCURRENCY: usize = 16;

/// Checks each deployed site that is up or down (not one that is deploying or waiting for its
/// first deploy), stores the result, keeps only the last [`PULSE_LENGTH`] checks per site, and
/// marks the site up on a `200` and down otherwise. A run of failed checks long enough to count
/// as an incident alerts the team once, and the first `200` after it says the site is back.
pub async fn check_all(health: &dyn HealthChecker) -> laravel::Result<()> {
    let sites = Site::query()
        .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
        .filter(Site::current_release_id.is_not_null())
        .get()
        .await?;

    let answers = task::map(sites, CONCURRENCY, async |site| {
        let url = format!("https://{}{}", site.domain, site.health_path);
        let answer = health.check(&url).await;
        Ok::<_, laravel::Error>((site, answer))
    })
    .await?;

    for (site, answer) in answers {
        let (status_code, response_ms) = match &answer {
            Ok(response) => (
                i32::from(response.status),
                Some(i32::try_from(response.elapsed.as_millis()).unwrap_or(i32::MAX)),
            ),
            // No answer at all is stored as status 0.
            Err(_) => (0, None),
        };

        create!(HealthCheck {
            site_id: site.id,
            status_code,
            response_ms,
            checked_at: laravel::now(),
        })
        .await?;

        let status = if status_code == 200 {
            SiteStatus::Up
        } else {
            SiteStatus::Down
        };
        // A deploy may have started since the list was read; its status wins.
        let changed = update!(Site::query()
            .filter(Site::id.eq(site.id))
            .filter(Site::status.is_in([SiteStatus::Up, SiteStatus::Down]))
            .filter(Site::status.ne(status)) {
            status,
        })
        .await?;
        // Repeated failures still count towards an incident.
        if changed > 0
            || Site::query()
                .filter(Site::id.eq(site.id) & Site::status.eq(status))
                .exists()
                .await?
        {
            notifications::observe(&site, status_code).await;
        }

        prune(site.id).await?;
    }

    Ok(())
}

async fn prune(site_id: u64) -> laravel::Result<()> {
    let oldest_kept: Option<u64> = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site_id))
        .order_by(HealthCheck::id.desc())
        .offset(PULSE_LENGTH - 1)
        .value(HealthCheck::id)
        .await?;

    if let Some(oldest_kept) = oldest_kept {
        HealthCheck::query()
            .filter(HealthCheck::site_id.eq(site_id) & HealthCheck::id.lt(oldest_kept))
            .delete()
            .await?;
    }

    Ok(())
}
