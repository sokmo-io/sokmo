use laravel::container::Inject;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;
use serde_json::json;
use sokmo_engine::{RemoteCommand, agent};

use crate::actions::{
    agent_updates, backups, databases, kept_databases, open_logins, restores, server_builds, server_visitors,
    site_alerts,
};
use crate::models::{ActorType, AuditLog, Server, Site};
use crate::notifications;
use crate::services::{commands, public_http::Resolver, remote::Remote};
use crate::support::writes::won;

#[derive(Queueable)]
pub struct RemoveSite {
    pub site_id: u64,
    pub removal_id: Uuid,
}

impl RemoveSite {
    pub const TIMEOUT_MINUTES: i64 = 20;
}

#[job(name = "sites.remove", queue = "high", tries = 1, timeout = RemoveSite::TIMEOUT_MINUTES.minutes())]
impl RemoveSite {
    async fn handle(self, remote: Inject<dyn Remote>, resolver: Inject<Resolver>) -> laravel::Result<()> {
        // Start the timeout clock again on claim. A delayed delivery cannot claim a retry.
        let claim = laravel::str::uuid7();
        let claimed = update!(Site::query()
            .filter(Site::id.eq(self.site_id) & Site::removal_id.eq(self.removal_id))
            .filter(Site::removal_claimed.eq(false) & Site::removing_at.is_not_null()) {
            removal_claimed: true,
            removal_claim_id: Some(claim),
            removing_at: laravel::now(),
        })
        .await?;
        if !won(
            claimed,
            Site::query().filter(Site::id.eq(self.site_id) & Site::removal_claim_id.eq(claim)),
        )
        .await?
        {
            return Ok(());
        }
        let site = Site::find_or_fail(self.site_id).await?;
        if let Err(error) = Box::pin(backups::stop_for_removal(&*remote, &resolver, &site)).await {
            tracing::warn!(site_id = site.id, %error, "could not stop the backup before the removal");
        }
        let result = match Box::pin(end_restores(&*remote, &site)).await {
            Ok(()) => Box::pin(remove(&*remote, &site)).await,
            Err(reason) => Err(reason),
        };
        Box::pin(self.finish(result, true)).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let reason = "The removal job stopped before it finished. Check the site and retry.";
        Box::pin(self.finish(Err(reason), true)).await
    }
}

impl RemoveSite {
    pub(crate) fn command(site_id: u64, drop_database: bool) -> RemoteCommand {
        let flag = if drop_database { " --drop-database" } else { "" };
        RemoteCommand {
            key: "site.remove".into(),
            display: "Remove site".into(),
            script: format!("{} site remove {site_id}{flag}", agent::HELPER),
            stdin: None,
            timeout: std::time::Duration::from_secs(180),
        }
    }

    pub(crate) async fn dispatch_failed(&self, reason: &'static str) -> laravel::Result<()> {
        // The queue may have accepted the job even if the acknowledgement was lost.
        self.finish(Err(reason), false).await
    }

    async fn finish(&self, result: Result<bool, &'static str>, claimed: bool) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(site) = Site::find(self.site_id).await? else {
                return Ok(());
            };
            let keeper = kept_databases::lock_server(&site).await?;
            let Some(mut site) = Site::query()
                .filter(Site::id.eq(self.site_id) & Site::removal_id.eq(self.removal_id))
                .filter(Site::removal_claimed.eq(claimed))
                .lock_for_update()
                .first()
                .await?
            else {
                return Ok(());
            };
            let left = match result {
                Ok(left) => left,
                Err(reason) => return Self::record_failure(&mut site, reason).await,
            };

            let database = match site.database.as_str() {
                "none" => "none",
                // It stood in the folder of the site.
                "file" => "dropped",
                _ if left => "left",
                _ if site.drop_database => "dropped",
                _ => "kept",
            };
            let mut meta = json!({"database":database, "drop_database":site.drop_database});
            if database == "dropped"
                && let Some(restore) = restores::with_copy(&site).await?
            {
                meta["names"] = json!([restore.database_name, restore.copies_named()]);
            }
            if left {
                open_logins::remember(keeper, &site).await?;
            }
            if site.uses_program() {
                if database == "dropped" {
                    kept_databases::forget(keeper, &site).await?;
                } else if site.databases().exists().await? {
                    kept_databases::remember(keeper, &site).await?;
                }
            }
            create!(AuditLog {
                team_id: site.team_id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action: "site.delete",
                target: &site.domain,
                result: "succeeded",
                meta,
            })
            .await?;
            site.delete().await
        })
        .await?;
        Box::pin(site_alerts::tell()).await;
        Ok(())
    }

    /// The state and its line in the Diary, for a transaction. `site_alerts::tell` comes after it.
    pub(crate) async fn record_failure(site: &mut Site, reason: &str) -> laravel::Result<()> {
        update!(site {
            removing_at: None::<laravel::time::Timestamp>,
            removal_id: None::<Uuid>,
            removal_claimed: false,
            removal_error: Some(reason),
        })
        .await?;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "site.delete",
            target: &site.domain,
            result: "failed",
            meta: json!({"reason":reason, "drop_database":site.drop_database}),
        })
        .await?;
        site_alerts::owe(notifications::site_removal_failure(site, reason)).await
    }
}

/// Then it is known which databases the site has. One that is deleted takes only the copy along that a person
/// saw, so a restore that runs now has to end first, and a person has to look again.
async fn end_restores(remote: &dyn Remote, site: &Site) -> Result<(), &'static str> {
    let waits_for = async || {
        restores::before_removal(site, site.drop_database)
            .await
            .map_err(|_| "Could not check the restores of this site. Retry.")
    };
    if site.drop_database
        && let Some(restore) = waits_for().await?
    {
        return Err(restores::removal_waits(&restore));
    }
    restores::stop_for_removal(remote, site)
        .await
        .map_err(|_| "Could not stop the restores of this site. Retry.")?;
    match waits_for().await? {
        None => Ok(()),
        Some(restore) if restores::can_stop(&restore) => Err(
            "The database server did not say how the restore of a backup ended. The site stays until that is known. Retry in a few minutes.",
        ),
        Some(restore) => Err(restores::removal_waits(&restore)),
    }
}

/// Returns whether the database and its access were left on a server that does not answer.
async fn remove(remote: &dyn Remote, site: &Site) -> Result<bool, &'static str> {
    let mut app = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await
        .map_err(|_| "Could not load the app server. Check the server and retry.")?;
    if app.switching_agent || app.ssh_user != agent::USER {
        return Err("Switch the server to the Sokmo agent before removing this site.");
    }
    let connection = remote
        .connect(&app)
        .await
        .map_err(|_| "Could not connect to the app server. Check SSH and retry.")?;
    let version = Box::pin(agent_updates::keep_current_now(
        &connection,
        &mut app,
        agent::REMOVE_SITE_AGENT,
    ))
    .await;
    if !matches!(version, Ok(Some(v)) if v >= agent::REMOVE_SITE_AGENT) || app.agent_update_error.is_some() {
        return Err("Removal requires a configured sokmo-agent 0.9.0 or later. Check the server page and retry.");
    }
    Box::pin(server_builds::clear_for_removal(&connection, site))
        .await
        .map_err(|_| "Could not stop the build of this site. Check the server and retry.")?;
    // What took its place has to be there before it goes.
    Box::pin(server_visitors::apply_waiting(&connection, &app))
        .await
        .map_err(|_| "Could not change what visitors without a site see. Check the server and retry.")?;
    let mut left = false;
    if site.database_server_id.is_some() {
        let host = databases::host(site)
            .await
            .map_err(|_| "Could not load the database server. Check the server and retry.")?;
        left = host.unreachable_since().is_some() && !site.drop_database;
        if !left {
            let db = remote
                .connect(&host)
                .await
                .map_err(|_| "Could not connect to the database server. Check SSH and retry.")?;
            databases::revoke(&db, site.database_identity(), site.drop_database)
                .await
                .map_err(|_| "Could not revoke database access. Check the database server and retry.")?;
            if site.drop_database {
                kept_databases::dropped(site)
                    .await
                    .map_err(|_| "The database is deleted, but Sokmo could not save that. Retry.")?;
            }
        }
    }
    let command = RemoveSite::command(site.id, site.drop_database && site.database == "local");
    commands::require(&connection, &command)
        .await
        .map_err(|_| "Could not remove the site on its server. Check the agent and retry.")?;
    Ok(left)
}
