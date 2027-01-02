use std::pin::Pin;

use laravel::container::Inject;
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;
use serde_json::json;
use sokmo_engine::copies::{
    AgreedCopy, ClearJob, Cleared, DatabaseCopies, DropDatabase, MOST_COPIES, NO_SUCH_DATABASE, RECORD_GONE,
    RemovedDatabases, refused_names,
};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::{RemoteCommand, Runner, agent};

use crate::actions::server_visitors::Checked;
use crate::actions::{
    agent_updates, backups, database_copies, databases, kept_databases, open_logins, restore_leftovers, restores,
    server_builds, server_visitors, site_alerts,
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
    pub const TIMEOUT_MINUTES: i64 = 23;
}

#[job(name = "sites.remove", queue = "high", tries = 1, timeout = RemoveSite::TIMEOUT_MINUTES.minutes())]
impl RemoveSite {
    async fn handle(self, remote: Inject<dyn Remote>, resolver: Inject<Resolver>) -> laravel::Result<()> {
        // Start the timeout clock again on claim. A delayed delivery cannot claim a retry.
        let claim = laravel::str::uuid7();
        let claimed = update!(Server::setup_sites().filter(Site::known_runtime())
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
        let Some(site) = Site::for_job(self.site_id).await? else {
            return Ok(());
        };
        let result = Box::pin(self.carry_out(&*remote, &resolver, &site)).await;
        Box::pin(self.finish(result, true)).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let reason = "The removal job stopped before it finished. Check the site and retry.";
        Box::pin(self.finish(Err(reason.into()), true)).await
    }
}

/// Why the removal stopped, in words that a person reads.
struct Stopped {
    reason: String,
    begun: Option<bool>,
}

impl From<String> for Stopped {
    fn from(reason: String) -> Self {
        Self { reason, begun: None }
    }
}

impl From<&str> for Stopped {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

impl RemoveSite {
    async fn carry_out(&self, remote: &dyn Remote, resolver: &Resolver, site: &Site) -> Result<Removed, Stopped> {
        if self.instead.as_ref().is_some_and(Checked::unknown)
            || VisitorAnswer::blocks_removal(site)
                .await
                .map_err(|_| "Could not check visitor answers. Try again.")?
        {
            return Err(VisitorAnswer::UPDATE.into());
        }
        // Before anything else: the number can belong to another site, and each server has to compare the copies.
        let Some((app, connection, version)) = Box::pin(reach(remote, site)).await? else {
            return Ok(Removed {
                number_taken: true,
                ..Removed::default()
            });
        };
        let mut result = Box::pin(self.remove_from(remote, resolver, site, &app, &connection)).await;
        if let Err(stopped) = &mut result {
            stopped.begun = Self::removal_begun(&*connection.runner, version, site).await;
        }
        result
    }

    async fn remove_from(
        &self,
        remote: &dyn Remote,
        resolver: &Resolver,
        site: &Site,
        app: &Server,
        connection: &Connection,
    ) -> Result<Removed, Stopped> {
        let database = Box::pin(reach_database(remote, site)).await?;
        let (host, ssh) = database.as_ref().map_or((app, connection), |(host, ssh)| (host, ssh));
        let drops = site.drop_database && site.uses_program();
        if drops {
            let found = Box::pin(look(ssh, host, site)).await?;
            agreed(host, site, &found, "Nothing of the site was changed")?;
        }
        // The futures below this one reach down to the storage client. Without a place where the type ends, the
        // compiler can give up on their depth (E0275).
        let stop: Pin<Box<dyn Future<Output = laravel::Result<()>> + Send + '_>> =
            Box::pin(backups::stop_for_removal(remote, resolver, site));
        if let Err(error) = stop.await {
            tracing::warn!(site_id = site.id, %error, "could not stop the backup before the removal");
        }
        Box::pin(end_restores(remote, site)).await?;
        let copies = if drops {
            // What a restore did meanwhile counts too.
            let found = Box::pin(look(ssh, host, site)).await?;
            let copies = agreed(host, site, &found, NOTHING_DELETED)?;
            Box::pin(clear_unfinished(ssh, site, found.unfinished)).await?;
            Some(copies)
        } else {
            None
        };
        Box::pin(server_builds::clear_for_removal(remote, connection, site))
            .await
            .map_err(|_| "Could not stop the build of this site. Check the server and retry.")?;
        Box::pin(remove(
            app,
            connection,
            database.as_ref(),
            site,
            copies,
            self.instead.as_ref(),
        ))
        .await
    }

    /// Ask on the same connection that checked the owner and reported the version.
    pub async fn removal_begun(runner: &dyn Runner, version: (u64, u64, u64), site: &Site) -> Option<bool> {
        if version < agent::SITE_REMOVAL_AGENT {
            return None;
        }
        let command = RemoteCommand {
            key: "site.removal".into(),
            display: "Check whether site removal began".into(),
            script: format!("{} site removal {}", agent::HELPER, site.id),
            stdin: None,
            timeout: std::time::Duration::from_secs(30),
        };
        let answer = commands::capture_data(runner, &command).await.ok()?;
        if !answer.succeeded {
            return None;
        }
        let text = answer.lines.join("\n");
        // A sequence such as [true] also decodes as a struct, without naming what is true.
        if !text.trim_start().starts_with('{') {
            return None;
        }
        let report: agent::SiteRemoval = sokmo_engine::known::read(&text).ok()?;
        // The answer of a removal can be lost although it reached its end, and then nothing of the site is there.
        let was_there = site.setup_status == crate::models::SetupStatus::Ok
            || site.may_be_running()
            || site.removal_begun == Some(true);
        Some(report.begun || (was_there && !report.registered))
    }

    /// `copies`: the database on this server goes too, with these. `None` keeps it.
    pub(crate) fn command(site_id: u64, copies: Option<Vec<AgreedCopy>>) -> RemoteCommand {
        let flag = if copies.is_some() { " --drop-database" } else { "" };
        RemoteCommand {
            key: "site.remove".into(),
            display: "Remove site".into(),
            script: format!("{} site remove {site_id}{flag}", agent::HELPER),
            stdin: copies.and_then(|copies| serde_json::to_vec(&DropDatabase { copies }).ok()),
            // The workers stop, and after that the agent can wait for the workers of another site.
            timeout: sokmo_engine::UNIT_RESTART_TIMEOUT * 2,
        }
    }

    pub(crate) async fn dispatch_failed(&self, reason: &'static str) -> laravel::Result<()> {
        // The queue may have accepted the job even if the acknowledgement was lost.
        self.finish(Err(reason.into()), false).await
    }

    async fn finish(&self, result: Result<Removed, Stopped>, claimed: bool) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(site) = Site::for_job(self.site_id).await? else {
                return Ok(());
            };
            let keeper = kept_databases::lock_server(&site).await?;
            let Some(mut site) = Site::for_work()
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
                Err(stopped) => return Self::record_failure(&mut site, &stopped.reason, stopped.begun).await,
            };
            let number_taken = removed.number_taken;
            // One on a server of its own has the mark of its site, not the number. Nobody touched it.
            let known = site.databases().exists().await? || site.database_login_unsure;
            let elsewhere = site.database_server_id.is_some() && known;
            let left = removed.database_left || (number_taken && elsewhere);

            let main = site.database_name();
            // A previous try closed the login and heard that the database is gone. Silence now says nothing about it.
            let closed = site.database == "server" && !known && site.database_network.is_none();
            let unlisted = closed && !kept_databases::listed(keeper, &site).await?.contains(&main);
            let database = match site.database.as_str() {
                "none" => "none",
                _ if number_taken && !elsewhere => "none",
                // It stood in the folder of the site.
                "file" => "dropped",
                _ if left && unlisted => "none",
                _ if left => "left",
                _ if site.drop_database => "dropped",
                _ if removed.missing.names.contains(&main) => "gone",
                _ if unlisted => "none",
                _ => "kept",
            };
            let mut meta = json!({"database":database, "drop_database":site.drop_database});
            if database == "dropped" {
                // Only what a server said: a person can have moved a copy out of the way.
                let names = gone(&site, removed.databases);
                if names.iter().any(|name| *name != main) {
                    meta["names"] = json!(names);
                }
            }
            if number_taken {
                meta["number_taken"] = true.into();
                // The server shows the site that has the number now. A question without a row keeps its answer.
                VisitorAnswer::query()
                    .filter(VisitorAnswer::site_id.eq(site.id) & VisitorAnswer::known_names())
                    .delete()
                    .await?;
            }
            if removed.database_left {
                open_logins::remember(keeper, &site).await?;
            }
            if site.uses_program() && (!number_taken || elsewhere) {
                if database == "dropped" {
                    kept_databases::forget(keeper, &site).await?;
                } else if known {
                    kept_databases::remember_except(keeper, &site, &removed.missing).await?;
                }
            }
            if database == "gone" {
                let copies = kept_databases::listed(keeper, &site).await?;
                if !copies.is_empty() {
                    meta["names"] = json!(copies);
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
            restores::note_open(&site).await?;
            site.delete().await
        })
        .await?;
        Box::pin(site_alerts::tell()).await;
        Ok(())
    }

    /// The state and its line in the Diary, for a transaction. `site_alerts::tell` comes after it.
    pub(crate) async fn record_failure(site: &mut Site, reason: &str, begun: Option<bool>) -> laravel::Result<()> {
        update!(site {
            removing_at: None::<laravel::time::Timestamp>,
            removal_id: None::<Uuid>,
            removal_claimed: false,
            removal_error: Some(reason),
            // A removal that began stays so. That an earlier attempt did not begin says nothing about this one.
            removal_begun: begun.or(site.removal_begun.filter(|begun| *begun)),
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
async fn end_restores(remote: &dyn Remote, site: &Site) -> Result<(), Stopped> {
    let waits_for = async || {
        restores::before_removal(site, site.drop_database)
            .await
            .map_err(|_| "Could not check the restores of this site. Retry.")
    };
    if site.drop_database
        && let Some(restore) = waits_for().await?
    {
        return Err(restores::removal_waits(&restore).into());
    }
    restores::stop_for_removal(remote, site)
        .await
        .map_err(|_| "Could not stop the restores of this site. Retry.")?;
    match waits_for().await? {
        None => Ok(()),
        Some(restore) if restores::can_stop(&restore) => Err(
            "The database server did not say how the restore of a backup ended. The site stays until that is known. Retry in a few minutes."
                .into(),
        ),
        Some(restore) => Err(restores::removal_waits(&restore).into()),
    }
}

/// How a removal ended.
#[derive(Default)]
struct Removed {
    /// What the database host confirmed about each name.
    missing: kept_databases::Missing,
    /// The database and its access were left on a server that does not answer.
    database_left: bool,
    /// What the server of the site deleted. A database server says it earlier: [`Site::dropped_databases`].
    databases: Vec<String>,
    /// The number of the site belongs to another one on its server, so nothing was there to remove.
    number_taken: bool,
}

/// The databases that are gone with this site, after `more` went too.
fn gone(site: &Site, more: Vec<String>) -> Vec<String> {
    let mut names = site
        .dropped_databases
        .as_ref()
        .map_or_else(Vec::new, |names| names.0.clone());
    for name in more {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The server and a connection for this site only, or `None` when its number belongs to another site there.
async fn reach(remote: &dyn Remote, site: &Site) -> Result<Option<(Server, Connection, (u64, u64, u64))>, Stopped> {
    let mut app = Server::query()
        .filter(Server::id.eq(site.server_id) & Server::team_id.eq(site.team_id))
        .first_or_fail()
        .await
        .map_err(|_| "Could not load the app server. Check the server and retry.")?;
    if app.switch_holds_work() || app.ssh_user != agent::USER {
        return Err("Switch the server to the Sokmo agent before removing this site.".into());
    }
    let connection = remote
        .connect(&app)
        .await
        .map_err(|_| "Could not connect to the app server. Check SSH and retry.")?;
    let version = can_remove(&connection, &mut app).await?;
    let connection = connection.of_site(Some(version), site);
    let failed = "Could not ask the server which site this is, so nothing was removed. Check the server and retry.";
    let said = commands::capture(&*connection.runner, &agent::owner(site.id))
        .await
        .map_err(|_| failed)?;
    if said.succeeded {
        Ok(Some((app, connection, version)))
    } else if said.lines.iter().any(|line| line.contains(agent::NUMBER_TAKEN)) {
        Ok(None)
    } else {
        Err(failed.into())
    }
}

/// The same for a database server of its own. `None`: there is none, or it does not answer and the database stays
/// there.
async fn reach_database(remote: &dyn Remote, site: &Site) -> Result<Option<(Server, Connection)>, Stopped> {
    if site.database_server_id.is_none() {
        return Ok(None);
    }
    let mut host = databases::host(site)
        .await
        .map_err(|_| "Could not load the database server. Check the server and retry.")?;
    if host.unreachable_since().is_some() && !site.drop_database {
        return Ok(None);
    }
    if host.switch_holds_work() || host.ssh_user != agent::USER {
        return Err(Stopped::from(format!(
            "Switch the database server {} to the Sokmo agent before removing this site.",
            host.name
        )));
    }
    let connection = remote
        .connect(&host)
        .await
        .map_err(|_| "Could not connect to the database server. Check SSH and retry.")?;
    can_remove(&connection, &mut host).await?;
    Ok(Some((host, connection)))
}

/// Goes by what the server says now, and never by what the panel remembers: an agent from before does not compare
/// the copies.
async fn can_remove(connection: &Connection, server: &mut Server) -> Result<(u64, u64, u64), Stopped> {
    let version = Box::pin(agent_updates::keep_current_now(
        connection,
        server,
        agent::REMOVE_SITE_AGENT,
    ))
    .await
    .inspect_err(|error| tracing::warn!(server_id = server.id, %error, "could not read the version of the agent"));
    if let Some(newer) = server.newer_agent() {
        return Err(Stopped::from(newer));
    }
    let words = match version {
        Ok(Some(version)) if version >= agent::REMOVE_SITE_AGENT && server.agent_update_error.is_none() => {
            return Ok(version);
        }
        Ok(Some(_)) => "Removal requires a configured sokmo-agent 0.17.0 or later",
        _ => "The server did not say which sokmo-agent it has, and removal requires 0.17.0 or later",
    };
    Err(Stopped::from(format!(
        "{words}. Nothing of the site was changed. Check the server page of {} and retry.",
        server.name
    )))
}

/// `database` is the server of its own that has the database. `copies`: the database goes too, with these.
async fn remove(
    app: &Server,
    connection: &Connection,
    database: Option<&(Server, Connection)>,
    site: &Site,
    copies: Option<Vec<AgreedCopy>>,
    instead: Option<&Checked>,
) -> Result<Removed, Stopped> {
    // What took its place has to be there before it goes.
    Box::pin(server_visitors::replace(connection, app, site, instead))
        .await
        .map_err(|_| "Could not change what visitors without a site see. Check the server and retry.")?;
    let mut here = copies;
    let mut missing = kept_databases::Missing::default();
    if let Some((host, db)) = database {
        let failed = "Could not revoke database access. Check the database server and retry.";
        // The site stays when a later step fails, and then its next setup makes the login again. Not when the app has
        // another database already.
        let could_not_save = "Could not save that the database access ends. Retry.";
        let made = site.databases().exists().await.map_err(|_| could_not_save)?;
        if made && site.uses_program() && !site.database_login_open {
            update!(Site::query().filter(Site::id.eq(site.id)) {
                database_login_unsure: true
            })
            .await
            .map_err(|_| could_not_save)?;
        }
        if let Some(copies) = here.take() {
            let names = databases::delete(db, site.database_identity(), copies)
                .await
                .map_err(|error| refusal(&error, host).unwrap_or_else(|| failed.into()))?;
            // A later try finds nothing there, and the Diary still names them.
            let saved = async {
                update!(Site::query().filter(Site::id.eq(site.id)) {
                    dropped_databases: Some(Json(gone(site, names)))
                })
                .await?;
                databases::closed_for_removal(site, true, &missing).await
            };
            Box::pin(saved)
                .await
                .map_err(|_| "The database is deleted, but Sokmo could not save that. Retry.")?;
        } else {
            databases::revoke(db, site.database_identity())
                .await
                .map_err(|_| failed)?;
            missing = Box::pin(kept_databases::missing(host, &*db.runner, site)).await;
            Box::pin(databases::closed_for_removal(site, false, &missing))
                .await
                .map_err(|_| "The database access ended, but Sokmo could not save that. Retry.")?;
        }
    }
    let command = RemoveSite::command(site.id, here.filter(|_| site.database == "local"));
    let answer = commands::require(connection, &command).await.map_err(|error| {
        refusal(&error, app)
            .unwrap_or_else(|| "Could not remove the site on its server. Check the agent and retry.".into())
    })?;
    if site.database == "local" && !site.drop_database {
        missing = Box::pin(kept_databases::missing(app, &*connection.runner, site)).await;
    }
    Ok(Removed {
        missing,
        database_left: site.database_server_id.is_some() && database.is_none(),
        databases: RemovedDatabases::parse(&answer.lines).unwrap_or_default().databases,
        number_taken: false,
    })
}

/// Asks which databases there are beside the one of the site. It changes nothing.
async fn look(ssh: &Connection, host: &Server, site: &Site) -> Result<DatabaseCopies, Stopped> {
    if site.database_program() != DatabaseKind::Postgresql {
        return Ok(DatabaseCopies::default());
    }
    match database_copies::ask(ssh, site, None).await {
        Ok(found) => Ok(found),
        // An earlier try deleted it already.
        Err(error) if error.to_string().contains(NO_SUCH_DATABASE) => Ok(DatabaseCopies::default()),
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not ask for copies before a removal");
            Err(Stopped::from(format!(
                "{} did not say which copies of the database it has, so nothing was deleted. Check it and retry.",
                host.name
            )))
        }
    }
}

/// What is true of a removal that has begun: visitors can see something else by then, and a backup has stopped.
const NOTHING_DELETED: &str = "No database was deleted";

/// The copies that a person agreed to delete with the database, once that is every one that the server found. Each
/// of them is a name and the job that made it: with another job it is a copy that nobody saw.
fn agreed(host: &Server, site: &Site, found: &DatabaseCopies, kept: &str) -> Result<Vec<AgreedCopy>, Stopped> {
    let there = || found.copies.iter().flatten();
    if there().count() > MOST_COPIES {
        return Err(database_copies::TOO_MANY.into());
    }
    let copies = site
        .drop_copies
        .as_ref()
        .map_or_else(Vec::new, |copies| copies.0.clone());
    let unseen: Vec<&str> = there()
        .filter(|copy| !copy.is_among(&copies))
        .map(|copy| copy.name.as_str())
        .collect();
    if !unseen.is_empty() {
        return Err(not_agreed(host, true, &unseen, kept));
    }
    if !found.others.is_empty() {
        let others: Vec<&str> = found.others.iter().map(String::as_str).collect();
        return Err(not_agreed(host, false, &others, kept));
    }
    Ok(copies)
}

/// What a restore left there without an end goes first: nobody can agree to that, and the login of the site owns it.
async fn clear_unfinished(ssh: &Connection, site: &Site, jobs: Vec<String>) -> Result<(), Stopped> {
    for id in jobs {
        let request = ClearJob {
            id,
            database: site.database_identity(),
        };
        match restore_leftovers::send(ssh, &request).await {
            Ok(Cleared::Gone) => {}
            Ok(Cleared::Working) => {
                return Err("PostgreSQL still works on a restore of this site. Retry in a few minutes.".into());
            }
            _ => {
                return Err("Could not remove what a restore of this site left. Check its server and retry.".into());
            }
        }
    }
    Ok(())
}

/// Why the agent refused to delete the database: nobody agreed to one that it found, or it lost the name.
fn refusal(error: &laravel::Error, server: &Server) -> Option<Stopped> {
    let error = error.to_string();
    if error.contains(RECORD_GONE) {
        return Some(Stopped::from(format!(
            "The site is gone from {}, but Sokmo cannot tell whether its database is still there. \
             Remove the site again and keep the database to finish.",
            server.name
        )));
    }
    let (copies, names) = refused_names(&error)?;
    let names: Vec<&str> = names.split(", ").collect();
    Some(not_agreed(server, copies, &names, NOTHING_DELETED))
}

/// `kept` says what is still as it was.
fn not_agreed(server: &Server, copies: bool, names: &[&str], kept: &str) -> Stopped {
    const NAMED: usize = 5;
    let on = &server.name;
    let mut list = names[..names.len().min(NAMED)].join(", ");
    if names.len() > NAMED {
        list = format!("{list} and {} more", names.len() - NAMED);
    }
    Stopped::from(if copies {
        format!("{on} has copies of the database that nobody agreed to delete: {list}. {kept}. Retry to look at them.")
    } else {
        format!(
            "The database user of this site also owns {list} on {on}, and nothing proves that Sokmo made that. \
             {kept}. Move it to another user, or keep the databases."
        )
    })
}
