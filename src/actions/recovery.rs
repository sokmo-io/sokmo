//! Work the panel started and then lost track of, because a queue worker died or the panel
//! restarted mid-job. A deploy, site setup or provisioning run that is still marked as running
//! long after its job's own time limit can no longer finish, but it blocks every later run of
//! the same kind. Every minute, such runs are marked failed with a reason, so the site or server
//! can be deployed, set up or provisioned again.

use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, ProvisionStep, Server, ServerStatus, SetupStatus, Site,
    SiteStatus, StepStatus,
};

/// A deploy job stops after 40 minutes (`RunDeployment`); a run still marked running 5 minutes
/// after that is lost.
pub const DEPLOY_LOST_AFTER_MINUTES: i64 = 45;

/// A site setup job stops after 20 minutes (`SetUpSite`).
pub const SETUP_LOST_AFTER_MINUTES: i64 = 25;

/// A provisioning job stops after 3 hours (`ProvisionServer`).
pub const PROVISION_LOST_AFTER_MINUTES: i64 = 185;

const LOST: &str = "The panel stopped while this was running (a queue worker or the panel restarted), so it never finished. Nothing more will happen to it; start it again.";

/// What one pass recovered.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovered {
    pub deployments: usize,
    pub setups: usize,
    pub provisions: usize,
}

pub async fn recover_lost_runs() -> laravel::Result<Recovered> {
    Ok(Recovered {
        deployments: lost_deployments().await?,
        setups: lost_setups().await?,
        provisions: lost_provisions().await?,
    })
}

async fn lost_deployments() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(DEPLOY_LOST_AFTER_MINUTES.minutes());
    let lost = Deployment::query()
        .filter(Deployment::status.eq(DeploymentStatus::Running) & Deployment::started_at.lt(cutoff))
        .get()
        .await?;

    for deployment in &lost {
        let steps = deployment.steps().get().await?;
        for mut step in steps {
            match step.status {
                StepStatus::Running => {
                    let output = format!("{}{LOST}\n", step.output);
                    update!(step {
                        status: StepStatus::Failed,
                        output: output.as_str(),
                        finished_at: laravel::now(),
                    })
                    .await?;
                }
                StepStatus::Pending => {
                    update!(step {
                        status: StepStatus::Skipped
                    })
                    .await?
                }
                _ => {}
            }
        }

        // Only a deployment still marked running is ended, in case its job finished meanwhile.
        let ended = update!(Deployment::query()
            .filter(Deployment::id.eq(deployment.id) & Deployment::status.eq(DeploymentStatus::Running)) {
            status: DeploymentStatus::Failed,
            finished_at: laravel::now(),
        })
        .await?;
        if ended == 0 {
            continue;
        }

        let mut site = Site::find_or_fail(deployment.site_id).await?;
        if site.status == SiteStatus::Deploying {
            let resting = if site.current_release_id.is_some() {
                SiteStatus::Up
            } else {
                SiteStatus::Waiting
            };
            update!(site { status: resting }).await?;
        }

        create!(AuditLog {
            team_id: deployment.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "deploy",
            target: &site.domain,
            result: "failed",
            meta: Some(json!({ "deployment_id": deployment.id, "reason": "lost" })),
        })
        .await?;
    }

    Ok(lost.len())
}

async fn lost_setups() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(SETUP_LOST_AFTER_MINUTES.minutes());
    let lost = Site::query()
        .filter(Site::setup_status.eq(SetupStatus::Running) & Site::updated_at.lt(cutoff))
        .get()
        .await?;

    for site in &lost {
        let mut site = Site::clone(site);
        update!(site {
            setup_status: SetupStatus::Failed,
            setup_error: Some(LOST),
        })
        .await?;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "site.setup",
            target: &site.domain,
            result: "failed",
            meta: Some(json!({ "reason": "lost" })),
        })
        .await?;
    }

    Ok(lost.len())
}

async fn lost_provisions() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(PROVISION_LOST_AFTER_MINUTES.minutes());
    let interrupted = Server::query()
        .filter(Server::switching_agent.eq(true) & Server::updated_at.lt(&cutoff))
        .get()
        .await?;
    for mut server in interrupted {
        update!(server {
            switching_agent: false,
            agent_error: Some(LOST)
        })
        .await?;
        create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "server.agent",
            target: &server.name,
            result: "failed",
            meta: Some(json!({"reason":"lost"})),
        })
        .await?;
    }
    let stuck_steps = ProvisionStep::query()
        .filter(ProvisionStep::status.eq(StepStatus::Running) & ProvisionStep::updated_at.lt(cutoff))
        .get()
        .await?;

    let mut servers = 0;
    for mut step in stuck_steps {
        let output = format!("{}{LOST}\n", step.output);
        update!(step {
            status: StepStatus::Failed,
            output: output.as_str(),
        })
        .await?;

        let mut server = Server::find_or_fail(step.server_id).await?;
        if server.status != ServerStatus::Provisioning {
            continue;
        }
        update!(server {
            status: ServerStatus::Failed,
            provision_error: Some(LOST),
        })
        .await?;
        create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "server.provision",
            target: &server.name,
            result: "failed",
            meta: Some(json!({ "reason": "lost" })),
        })
        .await?;
        servers += 1;
    }

    Ok(servers)
}
