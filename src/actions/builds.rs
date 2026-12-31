//! Schedules the deploys of a GitHub build. The build is stored with its webhook delivery until the
//! jobs of all its sites are queued, because GitHub does not repeat a failed delivery by itself.

use laravel::model::update;
use laravel::time::{Dates, ToSpan};

use crate::jobs::DeployWorkflowRun;
use crate::models::{GitHubDelivery, PendingBuild, Site};

/// The webhook request schedules its own delivery first; only one it left behind is finished here.
const LEFT_BEHIND_AFTER_MINUTES: i64 = 1;

/// Queues a deploy job for each site of the delivery's build and returns how many. Repeating it is
/// safe: however many jobs a build gets, each site deploys it once.
pub async fn schedule(delivery: &mut GitHubDelivery) -> laravel::Result<usize> {
    let Some(build) = delivery.pending_build.clone() else {
        return Ok(0);
    };
    let sites = Site::for_work().filter(Site::team_id.eq(build.team_id)).get().await?;

    let mut queued = 0;
    for site in sites {
        let elsewhere = site.repository.to_lowercase() != build.repository || site.branch != build.branch;
        // The server of this site builds the same push itself.
        if elsewhere || super::server_builds::builds_here(&site) {
            continue;
        }
        DeployWorkflowRun {
            site_id: site.id,
            sha: build.sha.clone(),
            run_id: build.run_id,
            run_attempt: Some(build.run_attempt),
            started_at: build.started_at,
            received_at: Some(delivery.created_at),
            installation_id: build.installation_id,
            message: build.message.clone(),
            branch: Some(build.branch.clone()),
            found: None,
        }
        .dispatch()
        .await?;
        queued += 1;
    }

    update!(delivery {
        pending_build: None::<PendingBuild>
    })
    .await?;
    Ok(queued)
}

/// Schedules the builds whose webhook request failed or stopped halfway, every minute.
pub async fn finish_pending() -> laravel::Result<()> {
    let left_behind = laravel::now().minus(LEFT_BEHIND_AFTER_MINUTES.minutes());
    let deliveries = GitHubDelivery::query()
        .filter(GitHubDelivery::pending_build.is_not_null() & GitHubDelivery::created_at.lt(left_behind))
        .order_by(GitHubDelivery::id)
        .get()
        .await?;
    for mut delivery in deliveries {
        if let Err(error) = schedule(&mut delivery).await {
            tracing::error!(delivery_id = delivery.id, %error, "could not schedule a GitHub build");
        }
    }
    Ok(())
}
