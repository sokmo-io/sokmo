//! The line in the Diary and the messages about a deploy that ended.
//!
//! What the server did is saved first and by itself (docs/decisions/0030). This is the second step:
//! the line, the messages and `told_at` are saved together, once. The job takes it right after the
//! deploy. When it could not, the minute's check does it.

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::json;

use super::deployments;
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, DeploymentStep, Release, Site, SiteStatus, StepStatus,
};
use crate::notifications;
use crate::services::step_log;

/// The job says it itself within seconds.
const LATE_AFTER_MINUTES: i64 = 2;
/// An older message helps nobody. The Diary gets its line all the same.
const LATE_UNTIL_HOURS: i64 = 24;

/// Only a release that went live can have this warning.
pub(crate) fn failed_after_live_step(deployment: &Deployment, steps: &[DeploymentStep]) -> Option<i16> {
    if !deployment.has_worked() {
        return None;
    }
    steps
        .iter()
        .find(|step| step.key == deployments::AFTER_LIVE.0 && step.status == StepStatus::Failed)
        .map(|step| step.position)
}

/// Where a deploy stopped, and why.
#[derive(Default)]
pub struct Stopped {
    pub step: Option<String>,
    pub reason: Option<String>,
}

impl Stopped {
    /// What the saved steps say about it.
    fn read(deployment: &Deployment, steps: &[DeploymentStep]) -> Self {
        let Some(step) = steps.iter().find(|step| step.status == StepStatus::Failed) else {
            return Self::default();
        };
        let reason = step_log::last_line(&step.output).map(|line| step_log::explanation(line).unwrap_or(line));
        // The way back failed too, and this step is not the one.
        let earlier = deployment.restored_healthy == Some(false);
        Self {
            step: Some(step.key.clone()),
            reason: reason.map(|reason| match earlier {
                true => format!("Original failure: {reason}"),
                false => reason.to_owned(),
            }),
        }
    }
}

/// Tells about a deploy that ended, unless that is done. `stopped` is what the run knows; without it
/// the saved steps say it.
pub async fn tell(id: u64, stopped: Option<Stopped>) -> laravel::Result<()> {
    db::transaction(async |_| {
        let deployment = Deployment::query()
            .filter(Deployment::site_id.is_in(Site::work_ids()))
            .filter(Deployment::id.eq(id))
            .lock_for_update()
            .first()
            .await?;
        // Only a newer panel knows how one with an unknown status ended.
        let known = |run: &Deployment| run.status != DeploymentStatus::Unknown;
        let untold = |run: &Deployment| run.finished_at.is_some() && run.told_at.is_none() && known(run);
        let Some(mut deployment) = deployment.filter(untold) else {
            return Ok(());
        };
        if stopped.is_none() && in_the_diary(&deployment).await? {
            update!(deployment {
                told_at: laravel::now()
            })
            .await?;
            return Ok(());
        }
        let site = Site::find_or_fail(deployment.site_id).await?;
        let release = Release::find_or_fail(deployment.release_id).await?;
        let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
        let is_rollback = deployments::is_rollback(&steps);
        let Stopped { step, reason } = stopped.unwrap_or_else(|| Stopped::read(&deployment, &steps));
        create!(AuditLog {
            team_id: deployment.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: if is_rollback { "rollback" } else { "deploy" },
            target: &site.domain,
            result: match deployment.status {
                DeploymentStatus::Succeeded => "succeeded",
                DeploymentStatus::RolledBack => "rolled_back",
                _ => "failed",
            },
            meta: json!({
                "sha": release.sha,
                "deployment_id": deployment.id,
                "step": step,
                "reason": reason,
                "cause": deployment.cause,
                "findings": deployment.findings,
                "restored_healthy": deployment.restored_healthy,
            }),
        })
        .await?;
        let oldest = laravel::now().minus(LATE_UNTIL_HOURS.hours()).timestamp();
        if deployment.finished_at.is_some_and(|at| at > oldest) {
            Box::pin(notifications::deploy_finished(
                &deployment,
                &site,
                &release,
                is_rollback,
                step.as_deref(),
                reason.as_deref(),
                failed_after_live_step(&deployment, &steps),
            ))
            .await?;
        }
        update!(deployment {
            told_at: laravel::now()
        })
        .await?;
        Ok(())
    })
    .await
}

/// A worker from before `told_at` can end a deploy while the panel is updated. It told about it itself.
async fn in_the_diary(deployment: &Deployment) -> laravel::Result<bool> {
    let Some(ended) = deployment.finished_at else {
        return Ok(false);
    };
    let said = AuditLog::query()
        .filter(AuditLog::team_id.eq(deployment.team_id) & AuditLog::action.is_in(["deploy", "rollback"]))
        .filter(AuditLog::result.is_in(["succeeded", "rolled_back", "failed"]))
        .filter(AuditLog::created_at.ge(ended.minus(1.minute())) & AuditLog::created_at.le(ended.plus(10.minutes())))
        .get()
        .await?;
    Ok(said
        .iter()
        .filter_map(|line| line.meta.as_ref())
        .any(|meta| meta["deployment_id"] == json!(deployment.id)))
}

/// Every minute: tells about deploys whose job ended before it could.
pub(super) async fn tell_late() -> laravel::Result<()> {
    let now = laravel::now();
    // During a new deploy, nobody can say how the site stands.
    let resting = Site::for_work()
        .filter(Site::status.ne(SiteStatus::Deploying))
        .select_column(Site::id);
    let untold = Deployment::query()
        .filter(Deployment::told_at.is_null() & Deployment::site_id.is_in(resting))
        // Not one with an unknown status: see `tell`.
        .filter(db::raw!(
            "deployments.status IN ('queued', 'running', 'succeeded', 'failed', 'rolled_back')"
        ))
        .filter(Deployment::finished_at.lt(now.minus(LATE_AFTER_MINUTES.minutes()).timestamp()))
        .order_by(Deployment::id)
        .pluck(Deployment::id)
        .await?;
    for id in untold {
        if let Err(error) = Box::pin(tell(id, None)).await {
            tracing::error!(deployment_id = id, %error, "could not tell how a deploy ended");
        }
    }
    Ok(())
}
