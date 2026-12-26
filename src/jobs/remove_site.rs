use laravel::container::Inject;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;
use serde_json::json;
use sokmo_engine::RemoteCommand;
use sokmo_engine::agent;

use crate::actions::server_visitors::Checked;
use crate::actions::{
    agent_updates, backups, databases, kept_databases, open_logins, restores, server_builds, server_visitors,
    site_alerts,
};
use crate::models::{ActorType, AuditLog, Server, Site, VisitorAnswer};
use crate::notifications;
use crate::services::{
    commands,
    public_http::Resolver,
    remote::{Connection, Remote},
};
use crate::support::writes::won;

#[derive(Queueable)]
pub struct RemoveSite {
    pub site_id: u64,
    pub removal_id: Uuid,
    /// What visitors without a site get in the place of this one. Saved and sent only when the server
    /// confirmed that the number is of this site.
    #[serde(default)]
    pub instead: Option<Checked>,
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
        let result = Box::pin(self.carry_out(&*remote, &resolver, &site)).await;
        Box::pin(self.finish(result, true)).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let reason = "The removal job stopped before it finished. Check the site and retry.";
        Box::pin(self.finish(Err(reason.to_owned()), true)).await
    }
}

impl RemoveSite {
    async fn carry_out(&self, remote: &dyn Remote, resolver: &Resolver, site: &Site) -> Result<Removed, String> {
        // Before anything else: the number can belong to another site.
        let Some((app, connection)) = Box::pin(reach(remote, site)).await? else {
            return Ok(Removed::NumberTaken);
        };
        if let Err(error) = Box::pin(backups::stop_for_removal(remote, resolver, site)).await {
            tracing::warn!(site_id = site.id, %error, "could not stop the backup before the removal");
        }
        Box::pin(end_restores(remote, site)).await?;
        Box::pin(remove(remote, &app, &connection, site, self.instead.as_ref()))
            .await
            .map_err(str::to_owned)
    }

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
        self.finish(Err(reason.to_owned()), false).await
    }

    async fn finish(&self, result: Result<Removed, String>, claimed: bool) -> laravel::Result<()> {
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
            let removed = match result {
                Ok(removed) => removed,
                Err(reason) => return Self::record_failure(&mut site, &reason).await,
            };
            let number_taken = removed == Removed::NumberTaken;
            // One on a server of its own has the mark of its site, not the number. Nobody touched it.
            let elsewhere = site.database_server_id.is_some() && site.databases().exists().await?;
            let left = removed == Removed::DatabaseLeft || (number_taken && elsewhere);

            let database = match site.database.as_str() {
                "none" => "none",
                _ if number_taken && !elsewhere => "none",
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
            if number_taken {
                meta["number_taken"] = true.into();
                // The server shows the site that has the number now. A question without a row keeps its answer.
                VisitorAnswer::query()
                    .filter(VisitorAnswer::site_id.eq(site.id))
                    .delete()
                    .await?;
            }
            if removed == Removed::DatabaseLeft {
                open_logins::remember(keeper, &site).await?;
            }
            if site.uses_program() && database != "none" {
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

/// How a removal ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Removed {
    All,
    /// The database and its access were left on a server that does not answer.
    DatabaseLeft,
    /// The number of the site belongs to another one on its server, so nothing was there to remove.
    NumberTaken,
}

/// The server and a connection for this site only, or `None` when its number belongs to another site there.
async fn reach(remote: &dyn Remote, site: &Site) -> Result<Option<(Server, Connection)>, String> {
    let mut app = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await
        .map_err(|_| "Could not load the app server. Check the server and retry.")?;
    if app.switching_agent || app.ssh_user != agent::USER {
        return Err("Switch the server to the Sokmo agent before removing this site.".into());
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
    let version = match version {
        Ok(Some(version)) if version >= agent::REMOVE_SITE_AGENT && app.agent_update_error.is_none() => version,
        _ => {
            return Err(app.newer_agent().unwrap_or_else(|| {
                "Removal requires a configured sokmo-agent 0.17.0 or later. Check the server page and retry.".into()
            }));
        }
    };
    let connection = connection.of_site(Some(version), site);
    let failed = "Could not ask the server which site this is, so nothing was removed. Check the server and retry.";
    let said = commands::capture(&*connection.runner, &agent::owner(site.id))
        .await
        .map_err(|_| failed)?;
    if said.succeeded {
        Ok(Some((app, connection)))
    } else if said.lines.iter().any(|line| line.contains(agent::NUMBER_TAKEN)) {
        Ok(None)
    } else {
        Err(failed.into())
    }
}

async fn remove(
    remote: &dyn Remote,
    app: &Server,
    connection: &Connection,
    site: &Site,
    instead: Option<&Checked>,
) -> Result<Removed, &'static str> {
    Box::pin(server_builds::clear_for_removal(connection, site))
        .await
        .map_err(|_| "Could not stop the build of this site. Check the server and retry.")?;
    // What took its place has to be there before it goes.
    Box::pin(server_visitors::replace(connection, app, site, instead))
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
    let failed = "Could not remove the site on its server. Check the agent and retry.";
    let removed = commands::capture(&*connection.runner, &command)
        .await
        .map_err(|_| failed)?;
    match (removed.succeeded, left) {
        (false, _) => Err(failed),
        (true, true) => Ok(Removed::DatabaseLeft),
        (true, false) => Ok(Removed::All),
    }
}
