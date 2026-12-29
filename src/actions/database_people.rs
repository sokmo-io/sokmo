//! Logins for people and tools in the database of a site.
//!
//! The password is made here, goes to the server on standard input, and then to the person who asked:
//! once. It is in no table, job, log or line of the Diary.

use laravel::cache;
use laravel::db;
use laravel::model::{create, update};
use laravel::time::ToSpan;
use laravel::validation::invalid;
use serde_json::json;
use sokmo_engine::RemoteCommand;
use sokmo_engine::agent::{self, DatabaseLoginName, NewDatabaseLogin, RemoteDatabase};
use sokmo_engine::database::{MAX_LOGINS, is_login};

use super::database_logins::{AppLogin, TUNNEL_PORT};
use super::{databases, kept_databases};
use crate::models::{
    AuditLog, BackupRestore, LoginAccess, RestoreStatus, Server, ServerStatus, SetupStatus, Site, SiteDatabaseLogin,
    User,
};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::writes::boxed_transaction;

pub mod checks;

/// The longest name of its own, so that the role is easy to type.
const OWN_NAME: usize = 24;

/// Whether the site has a database of Sokmo that such a login can open.
pub fn possible(site: &Site) -> bool {
    !site.removing() && databases::not_yet(site, "logins").is_none() && databases::tunnel_address(site).is_some()
}

/// What a second request reads while the first one works on the server.
pub(super) const BUSY: &str = "Sokmo is working on the logins of this database. Try again in a moment.";

/// Runs `work` while no other change of this site's logins runs, or returns `None`. The server knows a
/// login only by its name. An update of the agent comes first and can take 10 minutes. After a stop of
/// the panel the lock ends by itself, and so it does when it cannot be given back: what was done counts.
pub(super) async fn alone<T>(
    site_id: u64,
    work: impl AsyncFnOnce(&cache::Lock) -> laravel::Result<T>,
) -> laravel::Result<Option<T>> {
    let turn = &cache::lock(&format!("site:logins:{site_id}"), 15.minutes())?;
    let mut done = None;
    let result = &mut done;
    let ran = turn.get(|| async move {
        *result = Some(Box::pin(work(turn)).await);
        Ok(())
    });
    let ran = Box::pin(ran).await;
    let Some(result) = done else {
        return ran.map(|_| None);
    };
    if let Err(error) = ran {
        tracing::warn!(site_id, %error, "could not give back the lock on the logins of a site");
    }
    result.map(Some)
}

/// Makes the login and returns it with its password, for the only time.
pub async fn add(
    user: &User,
    remote: &dyn Remote,
    site: &Site,
    label: &str,
    access: LoginAccess,
) -> laravel::Result<AppLogin> {
    let work = async |turn: &cache::Lock| Box::pin(make(turn, user, remote, site, label, access)).await;
    let Some(login) = Box::pin(alone(site.id, work)).await? else {
        invalid!(login => BUSY);
    };
    Ok(login)
}

async fn make(
    turn: &cache::Lock,
    user: &User,
    remote: &dyn Remote,
    site: &Site,
    label: &str,
    access: LoginAccess,
) -> laravel::Result<AppLogin> {
    let (site, mut login) = Box::pin(reserve(site, label, access)).await?;
    let password = laravel::str::random(32);
    let new = NewDatabaseLogin {
        name: login.username.clone(),
        access: access.engine(),
        password: password.clone(),
    };
    let made = Box::pin(async {
        let connection = connect(turn, remote, &site).await?;
        run(&connection, &add_command(&site, new)?).await
    })
    .await;
    if let Err(error) = made {
        // An answer that got lost may hide a login that is there. Without its password it is of no use.
        let gone = match error {
            Failure::Before(_) => true,
            Failure::Server => Box::pin(take_away(turn, remote, &site, &login.username)).await.is_ok(),
        };
        diary(user, &site, &login, "site.database_login.add", "failed").await?;
        if gone {
            login.delete().await?;
        }
        invalid!(login => match error {
            Failure::Before(reason) => reason,
            Failure::Server if gone => format!("{SERVER_FAILED} Nothing was added. Try again."),
            Failure::Server => format!("{SERVER_FAILED} Remove this login and add it again."),
        });
    }
    let kept = db::transaction(async |_| {
        let known = SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::id.eq(login.id))
            .lock_for_update()
            .first()
            .await?;
        if known.is_some() {
            update!(login {
                ready_at: laravel::now()
            })
            .await?;
        }
        Ok(known.is_some())
    })
    .await?;
    if !kept {
        // The site, or its place on the database server, went away in the meantime.
        let _ = Box::pin(take_away(turn, remote, &site, &login.username)).await;
        invalid!(login => "The database of this site changed in the meantime. Look at the page again.");
    }
    diary(user, &site, &login, "site.database_login.add", "succeeded").await?;

    let (database, name) = (site.database_name(), login.username);
    // The certificate is on the server, not on this person's computer.
    let query = if site.database_network.as_deref() == Some("public") {
        "?sslmode=require"
    } else {
        ""
    };
    Ok(AppLogin {
        host: "127.0.0.1".into(),
        port: TUNNEL_PORT,
        url: format!("postgres://{name}:{password}@127.0.0.1:{TUNNEL_PORT}/{database}{query}"),
        database,
        user: name,
        password,
        tunnel: true,
    })
}

async fn reserve(site: &Site, label: &str, access: LoginAccess) -> laravel::Result<(Site, SiteDatabaseLogin)> {
    boxed_transaction(async || {
        // A new site there takes its names under the same lock.
        kept_databases::lock_server(site).await?;
        let (site, switch) = locked(site).await?;
        if let Some(switch) = switch {
            invalid!(login => if switch.unseen_switch() {
                "Sokmo does not know which database this site uses now. The Backups tab says why."
            } else {
                SWITCHING
            });
        }
        if site.setup_status != SetupStatus::Ok || site.login_missing() {
            invalid!(login => "Finish the site setup first.");
        }
        let known = SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::site_id.eq(site.id))
            .get()
            .await?;
        if known.len() >= MAX_LOGINS {
            invalid!(label => format!("A site can have {MAX_LOGINS} logins. Remove one first."));
        }
        if known.iter().any(|login| login.label.eq_ignore_ascii_case(label)) {
            invalid!(label => "There is a login with this name already.");
        }
        let taken = taken(&site).await?;
        let login = create!(SiteDatabaseLogin {
            site_id: site.id,
            label,
            username: username(&site.database_name(), label, &taken),
            access,
        })
        .await?;
        Ok((site, login))
    })
    .await
}

/// Closes the login on the server first. The row stays until the server has answered.
pub async fn remove(user: &User, remote: &dyn Remote, site: &Site, login: SiteDatabaseLogin) -> laravel::Result<()> {
    let work = async |turn: &cache::Lock| Box::pin(close(turn, user, remote, site, login.id)).await;
    if Box::pin(alone(site.id, work)).await?.is_none() {
        invalid!(login => BUSY);
    }
    Ok(())
}

async fn close(turn: &cache::Lock, user: &User, remote: &dyn Remote, site: &Site, id: u64) -> laravel::Result<()> {
    // Somebody else removed it a moment ago. By now, its name can belong to a new one.
    let Some(login) = SiteDatabaseLogin::query().find(id).await? else {
        return Ok(());
    };
    let site = db::transaction(async |_| {
        let (site, switch) = locked(site).await?;
        // Somebody must lose their access now, also when nobody knows how a switch ended. The server looks for
        // the login in every database of the site.
        if switch.is_some_and(|switch| !switch.unseen_switch()) {
            invalid!(login => SWITCHING);
        }
        Ok(site)
    })
    .await?;
    let done = Box::pin(take_away(turn, remote, &site, &login.username)).await;
    let result = if done.is_ok() { "succeeded" } else { "failed" };
    diary(user, &site, &login, "site.database_login.remove", result).await?;
    match done {
        Ok(()) => login.delete().await,
        Err(Failure::Before(reason)) => invalid!(login => reason),
        Err(Failure::Server) => invalid!(login => format!("{SERVER_FAILED} The login is still there. Try again.")),
    }
}

const SERVER_FAILED: &str = "The server did not finish this.";
const SWITCHING: &str = "The site changes to another database now. Try again in a minute.";

/// Why nothing came of it. What the server printed is not part of it.
enum Failure {
    /// It never got as far as the login.
    Before(String),
    Server,
}

impl From<laravel::Error> for Failure {
    fn from(_: laravel::Error) -> Self {
        Self::Server
    }
}

/// The site as it is now, when a login can be changed, and the switch to another database that is not over.
async fn locked(site: &Site) -> laravel::Result<(Site, Option<BackupRestore>)> {
    let site = databases::lock_placement(site).await?;
    if let Some(reason) = site.finish_removal() {
        invalid!(login => reason);
    }
    if let Some(reason) = databases::not_yet(&site, "logins for people") {
        invalid!(login => reason);
    }
    if !possible(&site) {
        invalid!(login => "This site has no database that Sokmo looks after.");
    }
    let switch = BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id) & BackupRestore::status.is_in(RestoreStatus::SWITCHES))
        .first()
        .await?;
    Ok((site, switch))
}

/// The names that a role on the same PostgreSQL cannot have, and those of Unix users there: PostgreSQL
/// lets a Unix user in as the role of the same name.
async fn taken(site: &Site) -> laravel::Result<Vec<String>> {
    let sites = if let Some(host) = site.database_server_id {
        Site::query().filter(Site::database_server_id.eq(host)).get().await?
    } else {
        Site::query().filter(Site::server_id.eq(site.server_id)).get().await?
    };
    let mut names = super::sites::reserved_on_server(&sites);
    names.extend(names_of(&sites).await?);
    names.extend(super::kept_databases::names_on(site.database_server_id.unwrap_or(site.server_id)).await?);
    Ok(names)
}

/// The logins for people of these sites.
pub(super) async fn names_of(sites: &[Site]) -> laravel::Result<Vec<String>> {
    let ids: Vec<_> = sites.iter().map(|site| site.id).collect();
    SiteDatabaseLogin::query()
        .filter(SiteDatabaseLogin::site_id.is_in(ids))
        .pluck(SiteDatabaseLogin::username)
        .await
}

/// `shop_monthly_report` for "Monthly report".
fn username(database: &str, label: &str, taken: &[String]) -> String {
    let mut own = String::new();
    for c in label.to_lowercase().chars() {
        if c.is_ascii_lowercase() || (c.is_ascii_digit() && !own.is_empty()) {
            own.push(c);
        } else if !own.is_empty() && !own.ends_with('_') {
            own.push('_');
        }
    }
    let own = match own.trim_end_matches('_') {
        "" => "login",
        own => own[..own.len().min(OWN_NAME)].trim_end_matches('_'),
    };
    let mut name = format!("{database}_{own}");
    for i in 2.. {
        if !taken.contains(&name) {
            break;
        }
        name = format!("{database}_{own}_{i}");
    }
    debug_assert!(is_login(database, &name), "{name}");
    name
}

/// The server with the database, ready for this work.
async fn connect(turn: &cache::Lock, remote: &dyn Remote, site: &Site) -> Result<Connection, Failure> {
    let mut server = if site.database_server_id.is_some() {
        Box::pin(databases::host(site)).await?
    } else {
        Box::pin(Server::find_or_fail(site.server_id)).await?
    };
    let name = server.name.clone();
    if server.status != ServerStatus::Ready || server.switching_agent {
        return Err(Failure::Before(format!(
            "{name} is not ready. Check its page and try again."
        )));
    }
    let Ok(connection) = remote.connect(&server).await else {
        return Err(Failure::Before(format!(
            "Sokmo cannot reach {name} now. Check its page and try again."
        )));
    };
    let needs = agent::DATABASE_LOGINS_AGENT;
    let version = Box::pin(super::agent_updates::keep_current_now(&connection, &mut server, needs)).await;
    let version = version.ok().flatten().filter(|version| *version >= needs);
    if version.is_none() {
        return Err(Failure::Before(server.newer_agent().unwrap_or_else(|| {
            format!(
                "{name} needs sokmo-agent {}.{}.{} or later for this. Check its page and try again.",
                needs.0, needs.1, needs.2
            )
        })));
    }
    // Without its turn, the name can be that of a new login by now.
    if !matches!(turn.refresh().await, Ok(true)) {
        return Err(Failure::Before(
            "This took too long, so nothing was changed. Look at the page again.".into(),
        ));
    }
    Ok(connection.of_site(version, site))
}

async fn run(connection: &Connection, command: &RemoteCommand) -> Result<(), Failure> {
    commands::require(connection, command).await?;
    Ok(())
}

async fn take_away(turn: &cache::Lock, remote: &dyn Remote, site: &Site, username: &str) -> Result<(), Failure> {
    let connection = connect(turn, remote, site).await?;
    let login = DatabaseLoginName { name: username.into() };
    let command = if site.database_server_id.is_some() {
        let site = site.database_identity();
        RemoteDatabase::RemoveLogin { site, login }.command()
    } else {
        agent::remove_database_login(site.id, &login)
    };
    run(&connection, &command.map_err(|_| Failure::Server)?).await
}

fn add_command(site: &Site, login: NewDatabaseLogin) -> Result<RemoteCommand, Failure> {
    if site.database_server_id.is_some() {
        let site = site.database_identity();
        RemoteDatabase::AddLogin { site, login }.command()
    } else {
        agent::add_database_login(site.id, &login)
    }
    .map_err(|_| Failure::Server)
}

async fn diary(user: &User, site: &Site, login: &SiteDatabaseLogin, action: &str, result: &str) -> laravel::Result<()> {
    let meta = json!({"login": login.label, "username": login.username, "access": login.access});
    AuditLog::for_team(user, site.team_id, action, &site.domain, result, Some(meta)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_named_after_its_site_and_its_person() {
        for (label, name) in [
            ("Monthly report", "shop_monthly_report"),
            ("Alex, laptop", "shop_alex_laptop"),
            ("  --Jo!! ", "shop_jo"),
            ("2 Fast 2", "shop_fast_2"),
            ("2", "shop_login"),
            ("数据", "shop_login"),
            ("José", "shop_jos"),
            ("a\"; DROP ROLE x", "shop_a_drop_role_x"),
            (
                "Quarterly report for the finance people",
                "shop_quarterly_report_for_the",
            ),
        ] {
            let made = username("shop", label, &[]);
            assert_eq!(made, name, "{label}");
            assert!(is_login("shop", &made));
        }
        let taken = ["shop_jo".to_owned(), "shop_jo_2".to_owned()];
        assert_eq!(username("shop", "Jo", &taken), "shop_jo_3");
        // The longest name of a site leaves room.
        let site = "s".repeat(32);
        assert!(is_login(&site, &username(&site, &"w".repeat(60), &taken)));
    }
}
