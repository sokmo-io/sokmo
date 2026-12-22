//! Schedules the deploys of a GitHub build. The build is stored with its webhook delivery until the
//! jobs of all its sites are queued, because GitHub does not repeat a failed delivery by itself.

use laravel::model::update;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::jobs::DeployWorkflowRun;
use crate::models::{Deployment, GitHubDelivery, PendingBuild, Release, Site};

/// The webhook request schedules its own delivery first; only one it left behind is finished here.
const LEFT_BEHIND_AFTER_MINUTES: i64 = 1;

/// Queues a deploy job for each site of the delivery's build and returns how many. Repeating it is
/// safe: however many jobs a build gets, each site deploys it once.
pub async fn schedule(delivery: &mut GitHubDelivery) -> laravel::Result<usize> {
    let Some(build) = delivery.pending_build.clone() else {
        return Ok(0);
    };
    let sites = Site::query().filter(Site::team_id.eq(build.team_id)).get().await?;

    let mut queued = 0;
    for site in sites {
        if site.repository.to_lowercase() != build.repository
            || site.branch != build.branch
            || newer_build_deployed(&site, &build, delivery.created_at).await?
        {
            continue;
        }
        DeployWorkflowRun {
            site,
            sha: build.sha.clone(),
            run_id: build.run_id,
            run_attempt: Some(build.run_attempt),
            installation_id: build.installation_id,
            message: build.message.clone(),
            branch: Some(build.branch.clone()),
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

/// A build scheduled late must not replace a newer one the site got in the meantime.
async fn newer_build_deployed(site: &Site, build: &PendingBuild, received_at: Timestamp) -> laravel::Result<bool> {
    let newer = site
        .releases()
        .filter(Release::github_run_id.gt(build.run_id))
        .select_column(Release::id);
    site.deployments()
        .filter(Deployment::created_at.ge(received_at) & Deployment::release_id.is_in(newer))
        .exists()
        .await
}
