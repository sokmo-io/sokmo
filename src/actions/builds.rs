//! Schedules the deploys of a GitHub build. The build is stored with its webhook delivery until the
//! jobs of all its sites are queued, because GitHub does not repeat a failed delivery by itself.

use laravel::db;
use laravel::model::update;
use laravel::time::{Dates, ToSpan};

use crate::jobs::DeployWorkflowRun;
use crate::models::{BuildsOn, GitHubDelivery, PendingBuild, Site, SiteMove};

/// The webhook request schedules its own delivery first; only one it left behind is finished here.
const LEFT_BEHIND_AFTER_MINUTES: i64 = 1;

/// Queues a deploy job for each site of the delivery's build and returns how many. Repeating it is
/// safe: however many jobs a build gets, each site deploys it once.
pub async fn schedule(delivery: &mut GitHubDelivery) -> laravel::Result<usize> {
    let Some(build) = delivery.pending_build.clone() else {
        return Ok(0);
    };
    let id = i64::try_from(delivery.id)?;
    let repository = &build.repository;
    let matching = Site::query()
        .filter(Site::team_id.eq(build.team_id) & Site::branch.eq(&build.branch))
        .filter(db::raw!("lower(repository COLLATE \"C\") = {repository}"))
        .filter(db::raw!(
            "EXISTS (SELECT FROM github_deliveries WHERE id = {id} AND pending_build IS NOT NULL
                AND (pending_build->'waiting_sites' IS NULL OR pending_build->'waiting_sites' @> jsonb_build_array(sites.id)))"
        ));
    let waiting = matching
        .clone()
        .filter(!Site::known_build() | (Site::builds_on.eq(BuildsOn::Github) & Site::id.is_in(SiteMove::sites())))
        .pluck(Site::id)
        .await?;
    let sites = matching
        .filter(Site::known_build() & Site::id.is_not_in(&waiting))
        .get()
        .await?;

    let mut queued = 0;
    for site in sites {
        // The server of this site builds the same push itself.
        if super::server_builds::builds_here(&site) {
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

    if waiting.is_empty() {
        update!(delivery {
            pending_build: None::<PendingBuild>
        })
        .await?;
    } else {
        // Only these may still take it: another site can start to use GitHub later, and this build is not for that.
        // Fields of a newer panel stay.
        let ids = super::status_report::array(waiting);
        db::query!(
            "UPDATE github_deliveries SET pending_build = jsonb_set(pending_build, ARRAY['waiting_sites'], to_jsonb({ids}::bigint[]))
             WHERE id = {id} AND pending_build IS NOT NULL"
        )
        .update()
        .await?;
    }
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
