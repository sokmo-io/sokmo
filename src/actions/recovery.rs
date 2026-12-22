//! Work the panel started and then lost track of, because a queue worker died or the panel
//! restarted mid-job. A deploy, site setup, removal or provisioning run that is still marked as running
//! long after its job's own time limit can no longer finish, but it blocks every later run of
//! the same kind. Every minute, such runs are marked failed with a reason, so the site or server
//! can be deployed, set up or provisioned again.

use std::collections::HashSet;

use laravel::config::queue::ConnectionConfig;
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::queue::Job;
use laravel::stream::TryStreamExt;
use laravel::time::ToSpan;
use serde_json::json;

use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, ProvisionStep, Server, ServerStatus, SetupStatus, Site,
    SiteStatus, StepStatus,
};

/// A deploy job stops after 40 minutes (`RunDeployment`); a run still marked running 5 minutes
/// after that is lost.
pub const DEPLOY_LOST_AFTER_MINUTES: i64 = crate::jobs::RunDeployment::TIMEOUT_MINUTES + 5;

/// A site setup job stops after 20 minutes (`SetUpSite`).
pub const SETUP_LOST_AFTER_MINUTES: i64 = 25;

pub const ENVIRONMENT_LOST_AFTER_MINUTES: i64 = crate::jobs::PushEnvironment::TIMEOUT_MINUTES + 5;

pub const REMOVAL_LOST_AFTER_MINUTES: i64 = crate::jobs::RemoveSite::TIMEOUT_MINUTES + 5;

/// A provisioning job stops after 3 hours (`ProvisionServer`).
pub const PROVISION_LOST_AFTER_MINUTES: i64 = 185;

const LOST: &str = "The panel stopped while this was running (a queue worker or the panel restarted), so it never finished. Nothing more will happen to it; start it again.";

/// What one pass recovered.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovered {
    pub deployments: usize,
    pub setups: usize,
    pub environments: usize,
    pub removals: usize,
    pub provisions: usize,
}

pub async fn recover_lost_runs() -> laravel::Result<Recovered> {
    // Each pass builds a large future (transactions and notifications). Box them so debug
    // builds of the scheduler do not overflow the worker thread's stack.
    Box::pin(interrupted_revocations()).await?;
    Ok(Recovered {
        deployments: Box::pin(lost_deployments()).await?,
        setups: Box::pin(lost_setups()).await?,
        environments: Box::pin(lost_environments()).await?,
        removals: Box::pin(lost_removals()).await?,
        provisions: Box::pin(lost_provisions()).await?,
    })
}

async fn missing_deploy_messages(deployments: &[Deployment]) -> laravel::Result<HashSet<u64>> {
    let mut missing: HashSet<_> = deployments
        .iter()
        .filter(|run| run.status == DeploymentStatus::Queued)
        .map(|run| run.id)
        .collect();
    if missing.is_empty() {
        return Ok(missing);
    }

    let queue = &laravel::config().queue;
    let database = match queue.connections.get(&queue.default) {
        Some(ConnectionConfig::Database(database)) => database,
        Some(ConnectionConfig::Sync | ConnectionConfig::Discard) => return Ok(missing),
        // An empty local jobs table says nothing about a remote queue.
        _ => return Ok(HashSet::new()),
    };
    let jobs = match &database.connection {
        Some(name) => db::connection(name)?.table(database.table.as_str()),
        None => db::table(database.table.as_str()),
    };
    // Laravel 0.4 keeps delayed and reserved jobs here too. Model fields hold their primary key.
    let mut messages = jobs.use_write_connection().select(["payload"]).cursor::<(String,)>();
    while let Some((payload,)) = messages.try_next().await? {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&payload) else {
            continue;
        };
        if message["job"] != crate::jobs::RunDeployment::NAME {
            continue;
        }
        let deployment = &message["data"]["deployment"];
        if let Some(id) = deployment.as_u64().or_else(|| deployment["key"].as_u64()) {
            missing.remove(&id);
        }
        if missing.is_empty() {
            break;
        }
    }
    Ok(missing)
}

async fn lost_deployments() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(DEPLOY_LOST_AFTER_MINUTES.minutes());
    let lost = Deployment::query()
        .filter(
            (Deployment::status.eq(DeploymentStatus::Running) & Deployment::started_at.lt(&cutoff))
                | (Deployment::status.eq(DeploymentStatus::Queued) & Deployment::created_at.lt(&cutoff)),
        )
        .with(Deployment::release)
        .get()
        .await?;

    let missing = missing_deploy_messages(&lost).await?;
    let mut recovered = 0;
    for mut deployment in lost {
        if deployment.status == DeploymentStatus::Queued && !missing.contains(&deployment.id) {
            continue;
        }
        let ended = db::transaction(async |_| {
            let mut site = Site::query().lock_for_update().find_or_fail(deployment.site_id).await?;
            // A worker may have claimed a queued deploy or finished a running one since the scan.
            let changed = update!(Deployment::query()
                .filter(Deployment::id.eq(deployment.id) & Deployment::status.eq(deployment.status)) {
                status: DeploymentStatus::Failed,
                finished_at: laravel::now(),
            })
            .await?;
            if changed == 0 {
                return Ok(None);
            }
            let steps = deployment.steps().get().await?;
            let is_rollback = !steps
                .iter()
                .any(|step| step.key == super::deployments::DEPLOY_STEPS[0].0);
            let switched = steps
                .iter()
                .any(|step| step.key == "switch" && step.status == StepStatus::Ok);
            let restoring = steps.iter().any(|step| {
                step.key == super::deployments::ROLLBACK_IF_FAILED
                    && !matches!(step.status, StepStatus::Pending | StepStatus::Skipped)
            });
            let mut failed_step = None;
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
                        failed_step = Some(step.key);
                    }
                    StepStatus::Pending => {
                        update!(step {
                            status: StepStatus::Skipped
                        })
                        .await?;
                    }
                    _ => {}
                }
            }
            if site.status == SiteStatus::Deploying {
                // A completed switch changes current before the job records the health result.
                let resting = if switched {
                    SiteStatus::Down
                } else if site.current_release_id.is_some() {
                    SiteStatus::Up
                } else {
                    SiteStatus::Waiting
                };
                let current = if switched && !restoring {
                    Some(deployment.release_id)
                } else {
                    site.current_release_id
                };
                update!(site {
                    status: resting,
                    current_release_id: current
                })
                .await?;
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
            Ok(Some((site, is_rollback, failed_step)))
        })
        .await?;
        if let Some((site, is_rollback, failed_step)) = ended {
            recovered += 1;
            deployment.status = DeploymentStatus::Failed;
            crate::notifications::deploy_finished(
                &deployment,
                &site,
                &deployment.release,
                is_rollback,
                failed_step.as_deref(),
                Some(LOST),
            )
            .await;
        }
    }
    Ok(recovered)
}

async fn lost_setups() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(SETUP_LOST_AFTER_MINUTES.minutes());
    db::transaction(async |_| {
        let lost = Site::query()
            .filter(Site::setup_status.eq(SetupStatus::Running))
            .filter(
                Site::setup_started_at.lt(&cutoff) | (Site::setup_started_at.is_null() & Site::updated_at.lt(&cutoff)),
            )
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        let count = lost.len();
        for mut site in lost {
            update!(site {
                setup_status: SetupStatus::Failed,
                setup_started_at: None::<laravel::time::Timestamp>,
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
        Ok(count)
    })
    .await
}

async fn lost_environments() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(ENVIRONMENT_LOST_AFTER_MINUTES.minutes());
    let lost = db::transaction(async |_| {
        let mut lost = Site::query()
            .filter(Site::environment_pending_at.lt(cutoff))
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        for site in &mut lost {
            crate::jobs::PushEnvironment::record_failure(site, LOST).await?;
        }
        Ok(lost)
    })
    .await?;
    for site in &lost {
        crate::notifications::environment_failed(site, LOST).await;
    }
    Ok(lost.len())
}

async fn lost_removals() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(REMOVAL_LOST_AFTER_MINUTES.minutes());
    let lost = db::transaction(async |_| {
        let mut lost = Site::query()
            .filter(Site::removing_at.lt(cutoff))
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        for site in &mut lost {
            crate::jobs::RemoveSite::record_failure(site, LOST).await?;
        }
        Ok(lost)
    })
    .await?;
    for site in &lost {
        crate::notifications::site_removal_failed(site, LOST).await;
    }
    Ok(lost.len())
}

async fn interrupted_revocations() -> laravel::Result<()> {
    let cutoff = laravel::now().minus(Site::REVOKE_TIMEOUT_MINUTES.minutes());
    db::transaction(async |_| {
        let interrupted = Site::query()
            .filter(Site::database_revoking_at.lt(cutoff))
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        for mut site in interrupted {
            super::databases::cancel_revoke(&mut site).await?;
        }
        Ok(())
    })
    .await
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
