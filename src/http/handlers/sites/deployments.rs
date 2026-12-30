//! The deploys shown on a site.

use std::sync::Arc;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::failed_builds::{self, OpenFailure};
use crate::models::{BuildState, Deployment, DeploymentStatus, Site};

const DEPLOYMENTS_SHOWN: u64 = 20;

#[laravel::once]
pub(super) async fn recent_deployments(site_id: u64) -> laravel::Result<Arc<Vec<Deployment>>> {
    let recent = Deployment::query()
        .filter(Deployment::site_id.eq(site_id))
        .with(Deployment::release)
        .order_by(Deployment::created_at.desc())
        .order_by(Deployment::id.desc())
        .limit(DEPLOYMENTS_SHOWN)
        .get()
        .await?;
    Ok(Arc::new(recent))
}

pub(super) async fn failure(team: u64, site: u64) -> laravel::Result<Option<OpenFailure>> {
    Ok(failed_builds::open(team, None, Some(site)).await?.into_iter().next())
}

#[derive(Serialize)]
pub(super) struct DeployNews {
    id: Option<Uuid>,
    status: Option<DeploymentStatus>,
    release_id: Option<u64>,
    failure: Option<Timestamp>,
    build: Option<Uuid>,
    state: Option<BuildState>,
    push: Option<String>,
}

pub(super) async fn news(site: &Site, builds: bool) -> laravel::Result<DeployNews> {
    let site_id = i64::try_from(site.id)?;
    let latest = db::query!(
        "SELECT public_id, status FROM deployments
         WHERE site_id = {site_id} ORDER BY created_at DESC, id DESC LIMIT 1"
    )
    .select_one_as::<(Uuid, DeploymentStatus)>()
    .await?;
    let build = if builds {
        db::query!(
            "SELECT d.public_id, b.state
             -- See `newest_of`.
             FROM (SELECT deployment_id, state FROM site_builds WHERE site_id BETWEEN {site_id} AND {site_id}
                   ORDER BY site_id DESC, id DESC LIMIT 1) b
             JOIN deployments d ON d.id = b.deployment_id"
        )
        .select_one_as::<(Uuid, BuildState)>()
        .await?
    } else {
        None
    };
    let (id, status) = latest.unzip();
    let (build, state) = build.unzip();
    Ok(DeployNews {
        id,
        status,
        release_id: site.current_release_id,
        failure: failure(site.team_id, site.id).await?.map(|failed| failed.failed_at),
        build,
        state,
        push: site.next_push.as_ref().map(|push| push.sha.clone()),
    })
}
