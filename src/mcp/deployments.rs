//! The deployment shown in the deploy log and the site's status.

use super::{signed, status, time};
use crate::models::{Deployment, Site, Trigger};
use crate::support::outside::one_line;
use crate::support::redact::Redactor;

pub(super) async fn latest(site: &Site) -> laravel::Result<Option<sokmo_mcp::Deployment>> {
    let last = site
        .deployments()
        .with(Deployment::release)
        .order_by(Deployment::created_at.desc())
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    Ok(last.map(|last| deployment(&last, &Redactor::for_deploy(site, &last))))
}

pub(super) fn deployment(deployment: &Deployment, redactor: &Redactor) -> sokmo_mcp::Deployment {
    let release = &deployment.release;
    let finding_details: Vec<_> = deployment
        .findings
        .iter()
        .flat_map(|items| items.iter())
        .map(|item| sokmo_mcp::Finding {
            message: redactor.redact(&item.message),
            action: redactor.redact(&item.action),
        })
        .collect();
    sokmo_mcp::Deployment {
        id: signed(deployment.id),
        sha: Some(release.sha.clone()),
        message: Some(one_line(&redactor.redact(&release.message), 200)),
        built_with: release.built_with.clone(),
        trigger: match deployment.trigger {
            Trigger::Push => sokmo_mcp::Trigger::Push,
            Trigger::Manual => sokmo_mcp::Trigger::Manual,
            Trigger::Mcp => sokmo_mcp::Trigger::Mcp,
            Trigger::Unknown => sokmo_mcp::Trigger::Unknown,
        },
        actor: deployment.actor.clone(),
        status: status(deployment.status),
        cause: deployment.cause.clone(),
        build_stopped: deployment.build_stopped,
        findings: finding_details.iter().map(|item| item.message.clone()).collect(),
        finding_details,
        restored_healthy: deployment.restored_healthy,
        started_at: deployment.started_at.map(time),
        finished_at: deployment.finished_at.map(time),
    }
}
