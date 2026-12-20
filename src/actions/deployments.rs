use laravel::db;
use laravel::model::create;
use serde_json::json;

use crate::jobs::RunDeployment;
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, Release, Server, SetupStatus, Site, Trigger, User,
};

/// The 8 steps of a deploy as `(key, label)`, in the engine's order (`sokmo_engine::DeployPlan`)...
pub const DEPLOY_STEPS: [(&str, &str); 8] = [
    ("download", "Download the release"),
    ("link_shared", "Link .env and storage"),
    ("migrate", "Run migrations"),
    ("switch", "Switch to the new release"),
    ("restart", "Restart the app and workers"),
    ("schedule_interrupt", "Interrupt the scheduler"),
    ("health_check", "Check the site is up"),
    (ROLLBACK_IF_FAILED, "Roll back if anything failed"),
];

/// The 4 steps of a rollback to a kept release (`sokmo_engine::RollbackPlan`)...
pub const ROLLBACK_STEPS: [(&str, &str); 4] = [
    ("switch", "Switch to the chosen release"),
    ("restart", "Restart the app and workers"),
    ("schedule_interrupt", "Interrupt the scheduler"),
    ("health_check", "Check the site is up"),
];

/// The key of the deploy step that only runs when a step after the switch failed...
pub const ROLLBACK_IF_FAILED: &str = "rollback";

/// Who asked for a deploy or rollback. It names the deployment's actor...
#[derive(Clone, Copy)]
pub enum Actor<'a> {
    /// A person in the panel. Their request is written to the audit log here.
    User(&'a User),
    /// An agent's access token, by name. The MCP server writes its own audit entry for the call.
    Agent(&'a str),
    /// A GitHub webhook delivery.
    GitHub,
}

impl Actor<'_> {
    pub fn name(&self) -> &str {
        match self {
            Actor::User(user) => &user.name,
            Actor::Agent(name) => name,
            Actor::GitHub => "GitHub",
        }
    }
}

/// The site already has a deploy queued or running; only one runs at a time...
#[derive(Debug, thiserror::Error)]
#[error("A deploy or the site setup is already running for this site. Wait for it to finish.")]
pub struct SiteBusy;

/// Queues a deploy of the release. Fails with [`SiteBusy`] while another deploy of the site is queued or running...
pub async fn deploy(site: &Site, release: &Release, trigger: Trigger, actor: Actor<'_>) -> laravel::Result<Deployment> {
    let previous = match site.current_release_id {
        Some(id) if id != release.id => Release::find(id).await?,
        _ => None,
    };

    let deployment = start(site, release, previous.as_ref(), trigger, actor, &DEPLOY_STEPS).await?;
    record_queued(site, release, &deployment, actor, "deploy").await?;

    Ok(deployment)
}

/// Queues a switch back to a kept release. Migrations are not reversed...
pub async fn rollback(site: &Site, release: &Release, actor: Actor<'_>) -> laravel::Result<Deployment> {
    let previous = match site.current_release_id {
        Some(id) => Release::find(id).await?,
        None => None,
    };
    let trigger = match actor {
        Actor::Agent(_) => Trigger::Mcp,
        Actor::User(_) | Actor::GitHub => Trigger::Manual,
    };

    let deployment = start(site, release, previous.as_ref(), trigger, actor, &ROLLBACK_STEPS).await?;
    record_queued(site, release, &deployment, actor, "rollback").await?;

    Ok(deployment)
}

async fn record_queued(
    site: &Site,
    release: &Release,
    deployment: &Deployment,
    actor: Actor<'_>,
    action: &str,
) -> laravel::Result<()> {
    let meta = json!({ "sha": release.short_sha(), "deployment_id": deployment.id });

    match actor {
        Actor::User(user) => {
            AuditLog::user(user, action, &site.domain, "queued", Some(meta)).await?;
        }
        Actor::GitHub => {
            create!(AuditLog {
                team_id: site.team_id,
                actor_type: ActorType::Github,
                actor_name: "GitHub",
                action,
                target: &site.domain,
                result: "queued",
                meta,
            })
            .await?;
        }
        Actor::Agent(_) => {}
    }

    Ok(())
}

async fn start(
    site: &Site,
    release: &Release,
    previous: Option<&Release>,
    trigger: Trigger,
    actor: Actor<'_>,
    steps: &[(&'static str, &'static str)],
) -> laravel::Result<Deployment> {
    db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Lock the site so two clicks cannot queue two deploys at once...
        let locked = Site::query()
            .filter(Site::id.eq(site.id))
            .lock_for_update()
            .first_or_fail()
            .await?;

        // Site setup shares the lock: it writes the units and `.env` a deploy relies on.
        let busy = server.switching_agent
            || locked.setup_status == SetupStatus::Running
            || Deployment::query()
                .filter(Deployment::site_id.eq(site.id))
                .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
                .exists()
                .await?;

        if busy {
            return Err(SiteBusy.into());
        }

        let deployment = create!(Deployment {
            team_id: site.team_id,
            site,
            release,
            previous_release_id: previous.map(|previous| previous.id),
            trigger,
            actor: actor.name(),
        })
        .await?;

        // The commands are filled in when the job builds the engine's plan...
        for (position, (key, label)) in (1..).zip(steps) {
            create!(deployment.steps() {
                position,
                key: *key,
                label: *label,
                command: "",
            })
            .await?;
        }

        RunDeployment {
            deployment: deployment.clone(),
        }
        .dispatch()
        .await?;

        Ok(deployment)
    })
    .await
}
