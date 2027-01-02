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
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::time::ToSpan;
use serde_json::json;

use crate::jobs::{
    ChangeMainDomain, ProvisionServer, PushEnvironment, RemoveSite, RunDeployment, SetUpSite, SwitchServerAgent,
};
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, ProvisionStep, Server, ServerStatus, SetupStatus, Site,
    SiteStatus, StepStatus,
};
use crate::models::{
    BuildState, DomainChangeState, RedisStep, ServerTuningSite, SiteBuild, SiteDomainChange, SitePasswordChange,
    SiteRedisChange,
};

/// Give the worker five minutes after its deadline before treating a deploy as lost.
pub const DEPLOY_LOST_AFTER_MINUTES: i64 = crate::jobs::RunDeployment::TIMEOUT_MINUTES + 5;

/// Longer than a site setup job may run.
pub const SETUP_LOST_AFTER_MINUTES: i64 = crate::jobs::SetUpSite::TIMEOUT_MINUTES + 5;

/// Longer than a setup tries to get its turn. After that its message is gone.
const SETUP_WAIT_LOST_AFTER_MINUTES: i64 = 180;

pub const ENVIRONMENT_LOST_AFTER_MINUTES: i64 = crate::jobs::PushEnvironment::TIMEOUT_MINUTES + 5;

pub const REMOVAL_LOST_AFTER_MINUTES: i64 = crate::jobs::RemoveSite::TIMEOUT_MINUTES + 5;

/// Both provisioning and agent switches stop after three hours.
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
    pub agent_switches: usize,
}

pub async fn recover_lost_runs() -> laravel::Result<Recovered> {
    // Each pass builds a large future (transactions and notifications). Box them so debug
    // builds of the scheduler do not overflow the worker thread's stack.
    Box::pin(super::open_logins::close_due()).await;
    Box::pin(crate::notifications::retry_unqueued()).await?;
    Box::pin(interrupted_revocations()).await?;
    Box::pin(super::database_passwords::move_along()).await?;
    Box::pin(super::tuning::move_along()).await?;
    Box::pin(crate::jobs::CheckLiveRelease::retry_unknown()).await?;
    Box::pin(super::deploy_news::tell_late()).await?;
    Box::pin(send_waiting_changes()).await?;
    Box::pin(late_domain_changes()).await?;
    let (provisions, agent_switches) = Box::pin(lost_server_operations()).await?;
    Box::pin(send_ready()).await?;
    let recovered = Recovered {
        deployments: Box::pin(lost_deployments()).await?,
        setups: Box::pin(lost_setups()).await?,
        environments: Box::pin(lost_environments()).await?,
        removals: Box::pin(lost_removals()).await?,
        provisions,
        agent_switches,
    };
    Box::pin(super::site_alerts::tell()).await;
    Ok(recovered)
}

pub(super) type Message = (&'static str, u64, Option<Uuid>);

pub(super) async fn missing_messages(mut missing: HashSet<Message>) -> laravel::Result<HashSet<Message>> {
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
    // Laravel keeps delayed and reserved jobs here too. Model fields hold their primary key.
    let mut messages = jobs.use_write_connection().select(["payload"]).cursor::<(String,)>();
    while let Some((payload,)) = messages.try_next().await? {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&payload) else {
            continue;
        };
        let data = &message["data"];
        let (job, model, operation) = match message["job"].as_str() {
            Some(RunDeployment::NAME) => (RunDeployment::NAME, "deployment", None),
            Some(ProvisionServer::NAME) => (ProvisionServer::NAME, "server", Some("maintenance_id")),
            Some(SwitchServerAgent::NAME) => (SwitchServerAgent::NAME, "server", Some("maintenance_id")),
            Some(PushEnvironment::NAME) => (PushEnvironment::NAME, "site_id", Some("environment_id")),
            Some(RemoveSite::NAME) => (RemoveSite::NAME, "site_id", Some("removal_id")),
            Some(SetUpSite::NAME) => (SetUpSite::NAME, "site", None),
            _ => continue,
        };
        let key = &data[model];
        if let Some(id) = key.as_u64().or_else(|| key["key"].as_u64()) {
            let operation_id = operation.and_then(|field| data[field].as_str()?.parse().ok());
            missing.remove(&(job, id, operation_id));
        }
        if missing.is_empty() {
            break;
        }
    }
    Ok(missing)
}

/// The page calls these failed already, so they may not happen later.
async fn late_domain_changes() -> laravel::Result<()> {
    let late = SiteDomainChange::query()
        .filter(SiteDomainChange::site_id.is_not_in(crate::models::SiteMove::sites()))
        .filter(SiteDomainChange::known_names())
        .filter(SiteDomainChange::site_id.is_in(Server::site_ids()))
        .filter(SiteDomainChange::state.eq(DomainChangeState::Queued))
        .filter(SiteDomainChange::updated_at.le(SiteDomainChange::lost_before()))
        .pluck(SiteDomainChange::id)
        .await?;
    for change_id in late {
        if let Err(error) = (ChangeMainDomain { change_id })
            .give_up(SiteDomainChange::TOO_LATE)
            .await
        {
            tracing::error!(change_id, %error, "could not end a change of a main domain that came too late");
        }
    }
    Ok(())
}

/// A build saves its end, and then the queue gets its deploy. A worker that dies between the two leaves a release
/// that nobody puts live.
async fn send_ready() -> laravel::Result<()> {
    let built = SiteBuild::query()
        .filter(SiteBuild::state.eq(BuildState::Built))
        .filter(SiteBuild::finished_at.lt(laravel::now().minus(1.minutes())))
        .select_column(SiteBuild::deployment_id);
    let ready = Deployment::query()
        .filter(Deployment::site_id.is_in(Server::deploy_site_ids()))
        .filter(Deployment::status.eq(DeploymentStatus::Queued) & Deployment::id.is_in(built))
        .filter(Deployment::site_id.is_not_in(Site::unfamiliar_setup().select_column(Site::id)))
        .get()
        .await?;
    let messages = ready.iter().map(|run| (RunDeployment::NAME, run.id, None)).collect();
    let missing = missing_messages(messages).await?;
    for deployment in ready {
        if missing.contains(&(RunDeployment::NAME, deployment.id, None)) {
            RunDeployment { deployment }.dispatch().await?;
        }
    }
    Ok(())
}

async fn lost_deployments() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(DEPLOY_LOST_AFTER_MINUTES.minutes());
    let building = SiteBuild::query()
        .filter(SiteBuild::deployment_id.eq(Deployment::id))
        .filter(SiteBuild::active() | SiteBuild::finished_at.ge(cutoff.timestamp()));
    let lost = Deployment::query()
        .filter(Deployment::site_id.is_in(Server::deploy_site_ids()))
        .filter(
            (Deployment::status.eq(DeploymentStatus::Running)
                & (Deployment::claimed_at.lt(&cutoff)
                    | (Deployment::claimed_at.is_null() & Deployment::started_at.lt(&cutoff))))
                | (Deployment::status.eq(DeploymentStatus::Queued)
                    & Deployment::created_at.lt(&cutoff)
                    & Deployment::site_id.is_not_in(Site::unfamiliar_setup().select_column(Site::id))),
        )
        // A build on the server has its own clock, and the deploy after it begins with a new one.
        .filter(!db::exists(building))
        .with(Deployment::release)
        .get()
        .await?;

    let queued = lost
        .iter()
        .filter(|run| run.status == DeploymentStatus::Queued)
        .map(|run| (RunDeployment::NAME, run.id, None))
        .collect();
    let missing = missing_messages(queued).await?;
    let mut recovered = 0;
    for deployment in lost {
        if deployment.status == DeploymentStatus::Queued
            && !missing.contains(&(RunDeployment::NAME, deployment.id, None))
        {
            continue;
        }
        // One team's trouble must not keep the others waiting.
        let ended = Box::pin(end_lost(&deployment)).await.unwrap_or_else(|error| {
            tracing::error!(deployment_id = deployment.id, %error, "could not end a lost deploy");
            false
        });
        if ended {
            recovered += 1;
            if deployment.status == DeploymentStatus::Running {
                crate::jobs::CheckLiveRelease::queue_for(deployment.id).await;
            }
        }
    }
    Ok(recovered)
}

/// The end of a lost deploy, its line in the Diary and its message are saved together.
async fn end_lost(deployment: &Deployment) -> laravel::Result<bool> {
    let check_release = deployment.status == DeploymentStatus::Running;
    db::transaction(async |_| {
        let Some(mut site) = Site::for_work().lock_for_update().find(deployment.site_id).await? else {
            return Ok(false);
        };
        // A worker may have claimed a queued deploy or finished a running one since the scan.
        let changed = update!(Deployment::query()
            .filter(Deployment::id.eq(deployment.id) & Deployment::status.eq(deployment.status)) {
            status: DeploymentStatus::Failed,
            finished_at: laravel::now(),
            told_at: laravel::now(),
        })
        .await?;
        if changed == 0 {
            return Ok(false);
        }
        let steps = deployment.steps().get().await?;
        let is_rollback = super::deployments::is_rollback(&steps);
        let mut failed_step = None;
        for mut step in steps {
            match step.status {
                StepStatus::Running => {
                    let output = format!("{}{}\n", step.output, crate::services::step_log::failure_message(LOST));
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
        // Step events are buffered. Even a pending switch may have changed current.
        if check_release {
            update!(site {
                status: site.status.replaced_by(SiteStatus::Down),
                current_release_id: None::<u64>,
            })
            .await?;
        }
        create!(AuditLog {
            team_id: deployment.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: if is_rollback { "rollback" } else { "deploy" },
            target: &site.domain,
            result: "failed",
            meta: Some(json!({ "deployment_id": deployment.id, "reason": "lost" })),
        })
        .await?;
        let mut ended = deployment.clone();
        ended.status = DeploymentStatus::Failed;
        Box::pin(crate::notifications::deploy_finished(
            &ended,
            &site,
            &deployment.release,
            is_rollback,
            failed_step.as_deref(),
            Some(LOST),
            None,
        ))
        .await?;
        Ok(true)
    })
    .await
}

/// A change that was saved while the setup before it still held its lock has no setup of its own.
async fn send_waiting_changes() -> laravel::Result<()> {
    let sites = Server::setup_sites()
        .filter(Site::known_runtime())
        .filter(Site::id.is_not_in(crate::models::SiteMove::sites()))
        .filter(Site::setup_waiting_at.lt(laravel::now().minus(1.minutes())))
        .filter(Site::setup_status.is_in(SetupStatus::RESTING))
        .get()
        .await?;
    let missing = missing_messages(sites.iter().map(|site| (SetUpSite::NAME, site.id, None)).collect()).await?;
    for site in sites {
        if missing.contains(&(SetUpSite::NAME, site.id, None)) {
            SetUpSite { site_id: site.id }.dispatch().await?;
        }
    }
    Ok(())
}

async fn lost_setups() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(SETUP_LOST_AFTER_MINUTES.minutes());
    let waiting_cutoff = laravel::now().minus(SETUP_WAIT_LOST_AFTER_MINUTES.minutes());
    db::transaction(async |_| {
        let gone = Server::setup_sites()
            .filter(Site::known_runtime())
            .filter(Site::id.is_not_in(crate::models::SiteMove::sites()))
            .filter(Site::setup_waiting_at.lt(waiting_cutoff) & Site::setup_status.is_in(SetupStatus::KNOWN))
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        let waited = gone.len();
        for mut site in gone {
            crate::jobs::set_up_site::give_up_waiting(&mut site, LOST).await?;
        }
        let lost = Server::setup_sites()
            .filter(Site::known_runtime())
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
                setup_waiting_at: None::<laravel::time::Timestamp>,
                setup_error: Some(LOST),
                setup_error_code: None::<String>,
            })
            .await?;
            update!(SiteDomainChange::query()
                .filter(SiteDomainChange::known_names())
                .filter(SiteDomainChange::site_id.eq(site.id))
                .filter(SiteDomainChange::state.eq(DomainChangeState::Running)) {
                state: DomainChangeState::Failed,
                error: Some(LOST),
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
        Ok(waited + count)
    })
    .await
}

async fn lost_environments() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(ENVIRONMENT_LOST_AFTER_MINUTES.minutes());
    db::transaction(async |_| {
        // A new database password, a tuning and a change of a Redis hold the same lock, and end by themselves.
        let mut held = SitePasswordChange::open()
            .filter(SitePasswordChange::holds_site.eq(true))
            .pluck(SitePasswordChange::site_id)
            .await?;
        let tuned = super::tuning::held().pluck(ServerTuningSite::site_id).await?;
        held.extend(tuned.into_iter().flatten());
        let redis = SiteRedisChange::open().filter(SiteRedisChange::step.ne(RedisStep::Setup));
        held.extend(redis.pluck(SiteRedisChange::site_id).await?);
        let mut lost = Server::work_sites()
            .filter(Site::id.is_not_in(crate::models::SiteMove::sites()))
            .filter(Site::known_runtime())
            .filter(Site::environment_pending_at.lt(cutoff) & Site::id.is_not_in(held))
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        let message = |site: &Site| (PushEnvironment::NAME, site.id, site.environment_id);
        let missing = missing_messages(
            lost.iter()
                .filter(|site| !site.environment_claimed)
                .map(message)
                .collect(),
        )
        .await?;
        lost.retain(|site| site.environment_claimed || missing.contains(&message(site)));
        for site in &mut lost {
            Box::pin(crate::jobs::PushEnvironment::record_failure(site, LOST)).await?;
        }
        Ok(lost.len())
    })
    .await
}

async fn lost_removals() -> laravel::Result<usize> {
    let cutoff = laravel::now().minus(REMOVAL_LOST_AFTER_MINUTES.minutes());
    db::transaction(async |_| {
        let mut lost = Server::setup_sites()
            .filter(Site::known_runtime())
            .filter(Site::removing_at.lt(cutoff))
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        let message = |site: &Site| (RemoveSite::NAME, site.id, site.removal_id);
        let missing = missing_messages(lost.iter().filter(|site| !site.removal_claimed).map(message).collect()).await?;
        lost.retain(|site| site.removal_claimed || missing.contains(&message(site)));
        for site in &mut lost {
            Box::pin(crate::jobs::RemoveSite::record_failure(site, LOST, None)).await?;
        }
        Ok(lost.len())
    })
    .await
}

async fn interrupted_revocations() -> laravel::Result<()> {
    let cutoff = laravel::now().minus(Site::REVOKE_TIMEOUT_MINUTES.minutes());
    db::transaction(async |_| {
        let interrupted = Server::work_sites()
            .filter(Site::known_runtime())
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

async fn lost_server_operations() -> laravel::Result<(usize, usize)> {
    const SWITCH: &str = "The agent switch stopped. Check SSH access and retry the switch.";
    const PROVISION: &str = "Server setup stopped. Check SSH access and click Retry to resume setup.";
    let cutoff = laravel::now().minus(PROVISION_LOST_AFTER_MINUTES.minutes());
    db::transaction(async |_| {
        let mut expired = Server::query()
            .filter(Server::known_names())
            .filter(
                (Server::switching_agent.eq(true) & Server::agent_switch_started_at.lt(&cutoff))
                    | (Server::status.eq(ServerStatus::Provisioning) & Server::provision_started_at.lt(&cutoff)),
            )
            .lock_for_update()
            .skip_locked()
            .get()
            .await?;
        expired.retain(|server| !server.switching_agent || server.knows_agent_phase());
        let message = |server: &Server| {
            let job = if server.switching_agent {
                SwitchServerAgent::NAME
            } else {
                ProvisionServer::NAME
            };
            (job, server.id, server.maintenance_id)
        };
        let missing =
            missing_messages(expired.iter().filter(|s| !s.maintenance_claimed).map(message).collect()).await?;
        let mut provisions = 0;
        let mut switches = 0;
        for mut server in expired {
            if !server.maintenance_claimed && !missing.contains(&message(&server)) {
                continue;
            }
            let action = if server.switching_agent {
                update!(server {
                    switching_agent: false,
                    agent_switch_started_at: None::<laravel::time::Timestamp>,
                    maintenance_id: None::<Uuid>,
                    maintenance_claimed: false,
                    agent_error: Some(SWITCH),
                })
                .await?;
                switches += 1;
                "server.agent"
            } else {
                let reason = if server.runs_panel {
                    "Setup on this server stopped. Press Retry to continue with the saved agent key."
                } else {
                    PROVISION
                };
                for mut step in server
                    .provision_steps()
                    .filter(ProvisionStep::status.eq(StepStatus::Running))
                    .get()
                    .await?
                {
                    let output = format!("{}{reason}\n", step.output);
                    update!(step {
                        status: StepStatus::Failed,
                        output,
                    })
                    .await?;
                }
                server.setup_stopped(reason).await?;
                provisions += 1;
                "server.provision"
            };
            create!(AuditLog {
                team_id: server.team_id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action,
                target: &server.name,
                result: "failed",
                meta: Some(json!({ "server_id": server.id, "reason": "lost" })),
            })
            .await?;
        }
        Ok((provisions, switches))
    })
    .await
}
