//! What a site serves, and how its last deploy went.

use std::collections::HashMap;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::deploy::RESTORED_FAILED;

use crate::actions::deployments::AFTER_LIVE;
use crate::models::{Deployment, DeploymentStatus, Release, Runtime, Site, Trigger};

pub fn release_sha(site: &Site) -> Option<String> {
    site.current_release.as_ref().map(|release| release.sha.clone())
}

/// One line about the site's last deploy...
pub(super) fn note(site: &Site) -> String {
    if site.release_unknown() {
        return "Live release unknown. Check current on the server.".into();
    }
    let current = site.current_release.as_ref().map(Release::short_sha);

    let Some(deployment) = site.latest_deployment.as_ref() else {
        return match current {
            Some(sha) => format!("Serving {sha}"),
            None => "Waiting for its first deploy".to_owned(),
        };
    };

    let sha = deployment.release.short_sha();

    match deployment.status {
        DeploymentStatus::Queued | DeploymentStatus::Running => format!("Deploying {sha}"),
        _ if deployment.build_stopped => format!("The build of {sha} was stopped"),
        _ if deployment.restored_healthy == Some(false) => RESTORED_FAILED.into(),
        DeploymentStatus::Failed
            if deployment.cause.as_deref() == Some("server")
                && site.current_release_id == Some(deployment.release_id) =>
        {
            "Not rolled back: the server has a problem".into()
        }
        DeploymentStatus::Failed if deployment.out_of_reach() => {
            format!("{sha} is live, but visitors did not reach it")
        }
        DeploymentStatus::RolledBack => match current {
            Some(current) => format!("{sha} failed its health check; rolled back to {current}"),
            None => format!("{sha} failed its health check and was rolled back"),
        },
        DeploymentStatus::Failed => format!("Deploy of {sha} failed"),
        DeploymentStatus::Succeeded => format!("Deployed {sha}"),
        DeploymentStatus::Unknown => format!("Deploy of {sha}: status unknown"),
    }
}

#[derive(Serialize)]
pub(crate) struct DeploymentRow {
    release_id: u64,
    id: Uuid,
    sha: String,
    message: String,
    trigger: Trigger,
    actor: String,
    status: DeploymentStatus,
    cause: Option<String>,
    findings: Option<laravel::db::Json<Vec<sokmo_engine::Finding>>>,
    restored_healthy: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reached: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    build_stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_after_live_step: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// When its release went live. Only on a deploy that worked.
    #[serde(skip_serializing_if = "Option::is_none")]
    live_at: Option<Timestamp>,
    /// When the release from before was back. Only on a deploy that was rolled back.
    #[serde(skip_serializing_if = "Option::is_none")]
    went_back_at: Option<Timestamp>,
    /// Only with an unknown status, which does not say whether the deploy is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<Timestamp>,
    created_at: Timestamp,
}

impl DeploymentRow {
    pub(crate) async fn list(recent: &[Deployment], runtime: Runtime) -> laravel::Result<Vec<Self>> {
        let ids = recent.iter().map(|deployment| deployment.id).collect();
        let steps = Deployment::live_steps(ids, runtime).await?;
        let warnings = failed_after_live_steps(recent).await?;
        Ok(recent
            .iter()
            .map(|deployment| {
                let live_at = deployment.live_at(runtime, &steps);
                Self::new(deployment, live_at, warnings.get(&deployment.id).copied())
            })
            .collect())
    }

    fn new(deployment: &Deployment, live_at: Option<Timestamp>, failed_after_live_step: Option<i16>) -> Self {
        Self {
            release_id: deployment.release_id,
            id: deployment.public_id,
            duration_ms: deployment.duration_ms(),
            sha: deployment.release.sha.clone(),
            message: deployment.release.message.clone(),
            trigger: deployment.trigger,
            actor: deployment.actor.clone(),
            status: deployment.status,
            cause: deployment.cause.clone(),
            findings: deployment.findings.clone(),
            restored_healthy: deployment.restored_healthy,
            reached: deployment.reached_at.is_some(),
            build_stopped: deployment.build_stopped,
            failed_after_live_step,
            live_at,
            went_back_at: deployment
                .finished_at
                .filter(|_| deployment.status == DeploymentStatus::RolledBack),
            finished_at: deployment
                .finished_at
                .filter(|_| deployment.status == DeploymentStatus::Unknown),
            created_at: deployment.created_at,
        }
    }
}

/// The step of the command that failed after the release went live, by deploy.
pub(crate) async fn failed_after_live_steps(deployments: &[Deployment]) -> laravel::Result<HashMap<u64, i16>> {
    let ids: Vec<_> = deployments
        .iter()
        .filter(|deploy| deploy.has_worked())
        .map(|deploy| deploy.id.cast_signed())
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let key = AFTER_LIVE.0;
    let failed: Vec<(i64, i16)> = db::query!(
        "SELECT deployment_id, position FROM deployment_steps
         WHERE deployment_id IN ({...ids}) AND key = {key} AND status = 'failed'"
    )
    .select_as()
    .await?;
    Ok(failed
        .into_iter()
        .map(|(id, step)| (id.cast_unsigned(), step))
        .collect())
}
