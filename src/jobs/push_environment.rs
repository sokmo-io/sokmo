use laravel::container::Inject;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;
use serde_json::json;
use sokmo_engine::agent;

use crate::actions::{agent_updates, environments, health, sites};
use crate::models::{ActorType, AuditLog, Server, Site};
use crate::notifications;
use crate::services::{commands, remote::Remote};

#[derive(Queueable)]
pub struct PushEnvironment {
    #[serde(alias = "site")]
    pub site_id: u64,
    #[serde(default)]
    pub environment_id: Uuid,
}

#[derive(Default)]
struct Outcome {
    restart_attempted: bool,
    restarted: bool,
    health: Option<i32>,
    error: Option<String>,
}

impl PushEnvironment {
    pub const TIMEOUT_MINUTES: i64 = 20;
}

#[job(name = "sites.push_environment", queue = "high", tries = 1, timeout = PushEnvironment::TIMEOUT_MINUTES.minutes())]
impl PushEnvironment {
    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        let Some(mut site) = Box::pin(self.claim()).await? else {
            return Ok(());
        };
        let mut outcome = Outcome::default();
        outcome.error = Box::pin(apply(&*remote, &mut site, &mut outcome)).await.err();
        Box::pin(self.finish(outcome, true)).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        Box::pin(self.finish(
            Outcome::failed("The environment job stopped. Check the site and retry."),
            true,
        ))
        .await
    }
}

impl PushEnvironment {
    async fn claim(&self) -> laravel::Result<Option<Site>> {
        db::transaction(async |_| {
            let Some(mut site) = Site::query().lock_for_update().find(self.site_id).await? else {
                return Ok(None);
            };
            // Jobs queued before the migration carried only the site's id. A newer save wins.
            if self.environment_id.is_nil() {
                if site.environment_id.is_some()
                    || site.setup_status != crate::models::SetupStatus::Ok
                    || environments::busy(&site).await?
                {
                    return Ok(None);
                }
            } else if site.environment_id != Some(self.environment_id)
                || site.environment_pending_at.is_none()
                || site.environment_claimed
            {
                return Ok(None);
            }
            update!(site {
                environment_id: self.environment_id,
                environment_claimed: true,
                environment_pending_at: laravel::now(),
            })
            .await?;
            Ok(Some(site))
        })
        .await
    }

    pub(crate) async fn dispatch_failed(&self) -> laravel::Result<()> {
        self.finish(
            Outcome::failed("Could not queue the environment update. Check the queue and retry."),
            false,
        )
        .await
    }

    async fn finish(&self, outcome: Outcome, claimed: bool) -> laravel::Result<()> {
        let site = db::transaction(async |_| {
            let Some(mut site) = Site::query()
                .filter(Site::id.eq(self.site_id) & Site::environment_id.eq(self.environment_id))
                .filter(Site::environment_pending_at.is_not_null() & Site::environment_claimed.eq(claimed))
                .lock_for_update()
                .first()
                .await?
            else {
                return Ok(None);
            };
            outcome.record(&mut site).await?;
            Ok(Some(site))
        })
        .await?;
        if let (Some(site), Some(error)) = (site, outcome.error) {
            notifications::environment_failed(&site, &error).await;
        }
        Ok(())
    }

    pub(crate) async fn record_failure(site: &mut Site, reason: &str) -> laravel::Result<()> {
        Outcome::failed(reason).record(site).await
    }
}

impl Outcome {
    fn failed(reason: &str) -> Self {
        Self {
            error: Some(reason.to_owned()),
            ..Self::default()
        }
    }

    async fn record(&self, site: &mut Site) -> laravel::Result<()> {
        if self.error.is_some() {
            environments::cancel_revoke(site).await?;
        }
        let keys = &site.environment_changes.0;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "env.update",
            target: &site.domain,
            result: if self.error.is_some() { "failed" } else { "succeeded" },
            meta: json!({
                "keys": keys, "key": environments::diary_keys(keys), "restart": site.environment_restart,
                "restart_attempted": self.restart_attempted, "restarted": self.restarted,
                "health": self.health, "reason": self.error,
            }),
        })
        .await?;
        let changes = if self.restarted && self.error.is_none() {
            Vec::new()
        } else {
            keys.clone()
        };
        update!(site {
            environment_pending_at: None::<laravel::time::Timestamp>,
            environment_claimed: false,
            environment_error: self.error.clone(),
            environment_changes: changes,
        })
        .await?;
        Ok(())
    }
}

// Never copy SSH output into the Diary or notifications. Even a failed write can echo .env.
async fn apply(remote: &dyn Remote, site: &mut Site, outcome: &mut Outcome) -> Result<(), String> {
    let mut server = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await
        .map_err(|_| "Could not load the site's server.")?;
    if server.switching_agent {
        return Err("Wait for the agent switch to finish and retry.".into());
    }
    let connection = remote
        .connect(&server)
        .await
        .map_err(|_| "Could not connect to the server. Check SSH and retry.")?;
    Box::pin(agent_updates::ready_for(&connection, &mut server, site)).await?;
    if site.environment_restart && connection.agent() {
        let version = agent_updates::keep_current_now(&connection, &mut server, agent::ENVIRONMENT_AGENT).await;
        if !matches!(version, Ok(Some(v)) if v >= agent::ENVIRONMENT_AGENT) || server.agent_update_error.is_some() {
            return Err(
                "Restart requires a configured sokmo-agent 0.10.0 or later. Check the server page and retry.".into(),
            );
        }
    }
    if site.pending_database_url.is_some() {
        environments::replace_database_url(remote, site).await.map_err(
            |_| "Could not revoke managed database access. Check the SSH tunnel and database server, then retry.",
        )?;
    }
    environments::push(&connection, site).await.map_err(|error| {
        if error.is::<environments::EnvCutOff>() {
            error.to_string()
        } else {
            "Could not write shared/.env. Check APP_KEY and file permissions, then retry.".to_owned()
        }
    })?;
    if !site.environment_restart {
        return Ok(());
    }
    let target = site
        .target()
        .map_err(|_| "Check the site settings before restarting.")?;
    let command = commands::restart_environment(&target, connection.agent());
    outcome.restart_attempted = true;
    let restarted = commands::require(&connection, &command).await;
    outcome.restarted = restarted.is_ok();
    if sites::refresh_units(&connection, site).await.is_err() {
        tracing::warn!(
            site_id = site.id,
            "Could not refresh unit states after the environment update"
        );
    }
    restarted.map_err(|_| "Saved .env but the unit restart failed. Check the site logs and retry.")?;
    let status = health::check_once(site, &*remote.health())
        .await
        .map_err(|_| "Restarted but could not record the health check.")?;
    outcome.health = Some(status);
    match status {
        200 => Ok(()),
        0 => Err(format!("Restarted but {} did not respond.", site.health_path)),
        code => Err(format!("Restarted but {} returned HTTP {code}.", site.health_path)),
    }
}
