//! Databases that stayed on a server without their site. The server refuses their names to a new site,
//! and that is right, so the panel gives it another one.

use std::collections::HashMap;

use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use laravel::{cache, db};
use sokmo_engine::Runner;
use sokmo_engine::agent::DATABASE_NAME_AGENT;
use sokmo_engine::copies::{DATABASE_EXISTS_AGENT, DatabaseName};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::target::suggest_name;
use tokio::time::{Instant, timeout_at};

use super::agent_updates::keep_current_now;
use super::{claims, databases, restores, sites};
use crate::models::{Installation, KeptDatabase, Server, Site, SiteDatabaseLogin, SiteMove};
use crate::services::commands;
use crate::services::remote::Remote;

/// How many names a setup tries.
pub const TRIES: usize = 5;

/// What has no answer by then stays reserved.
pub(super) const QUESTIONS: std::time::Duration = std::time::Duration::from_secs(20);

/// A database server still has the grant of a site that is gone, or of this one with another address.
pub(super) const STILL_GRANTED: &str = "Revoke the previous database grant first";

/// What the server says about a name that is in use, in PostgreSQL and in MySQL.
const REFUSALS: [&str; 11] = [
    "Sokmo did not make it for this site",
    "already exists for another site",
    "The PostgreSQL database has another owner",
    "already has a database or a user",
    "already has a user",
    STILL_GRANTED,
    "matches another Unix account",
    "matches an existing Unix group",
    "Unix group ",
    "Unmanaged user ",
    "Unmanaged home ",
];

pub fn refused(reason: &str) -> bool {
    REFUSALS.iter().any(|words| reason.contains(words))
}

/// The name that the server means. An agent before 0.15.0 leaves it out for PostgreSQL.
fn refused_name(reason: &str) -> Option<&str> {
    let (_, rest) = [
        " named ",
        "Database role ",
        "Unix group ",
        "Unmanaged user ",
        "Unmanaged home /home/",
    ]
    .iter()
    .find_map(|words| reason.split_once(words))?;
    rest.split_whitespace().next().map(|name| name.trim_end_matches('.'))
}

/// The name after `name`: `shop2` and `shop_2` of the site `shop` are its second ones, and the third comes next,
/// also in a new setup that does not know what the one before it tried.
fn next_name(slug: &str, name: &str, taken: &[String], separator: &str) -> String {
    let number = name
        .strip_prefix(slug)
        .and_then(|rest| rest.trim_start_matches('_').parse::<u8>().ok())
        .filter(|number| (2..100).contains(number));
    let Some(number) = number else {
        return suggest_name(name, taken, separator);
    };
    let mut taken = taken.to_vec();
    taken.push(slug.to_owned());
    taken.extend((2..=number).flat_map(|n| [format!("{slug}{n}"), format!("{slug}_{n}")]));
    suggest_name(slug, &taken, separator)
}

/// The names that a setup had before.
#[derive(Default)]
pub struct Tried {
    databases: Vec<String>,
    users: Vec<String>,
}

/// Holds the server of the site's database until the transaction ends. Take it before the site.
pub async fn lock_server(site: &Site) -> laravel::Result<u64> {
    let id = site.database_server_id.unwrap_or(site.server_id);
    Server::query()
        .filter(Server::id.eq(id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    Ok(id)
}

/// A failed question leaves the name reserved.
pub async fn exists(runner: &dyn Runner, kind: DatabaseKind, name: &str) -> Option<bool> {
    let command = DatabaseName {
        kind,
        name: name.to_owned(),
    }
    .command()
    .ok()?;
    let answer = match commands::capture_data(runner, &command).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(name, %error, "could not ask whether a database exists");
            return None;
        }
    };
    let said = answer
        .succeeded
        .then(|| sokmo_engine::known::read(&answer.lines.join("\n")).ok())
        .flatten();
    if said.is_none() {
        tracing::warn!(name, exit = ?answer.exit, "no clear answer whether a database exists");
    }
    said
}

#[derive(Default)]
pub(crate) struct Missing {
    pub names: Vec<String>,
    pub present: Vec<String>,
    pub silent: bool,
}

pub(super) fn can_ask(server: &Server) -> bool {
    super::log_sources::has_agent(server, DATABASE_EXISTS_AGENT)
}

/// Upkeep runs with the metrics. Give each server one turn an hour.
pub async fn refresh(server: &Server, runner: &dyn Runner) -> laravel::Result<()> {
    if !can_ask(server) {
        return Ok(());
    }
    let key = format!("server:{}:kept-databases", server.id);
    if !cache::add(&key, true, 1.hour()).await? {
        return Ok(());
    }
    // Boxed: with the questions and the save in it, the future is too large for the stack.
    let check = Box::pin(async {
        let kept = KeptDatabase::query()
            .filter(KeptDatabase::server_id.eq(server.id))
            .order_by(KeptDatabase::updated_at)
            .order_by(KeptDatabase::id)
            .limit(20)
            .get()
            .await?;
        if kept.is_empty() {
            return Ok(());
        }
        let answers = ask_kept(runner, kept).await;
        db::transaction(async |_| save_answers(server, answers).await).await
    });
    claims::alone(&format!("{key}:checking"), check).await
}

async fn ask_kept(runner: &dyn Runner, kept: Vec<KeptDatabase>) -> Vec<(KeptDatabase, Option<bool>)> {
    let deadline = Instant::now() + QUESTIONS;
    let mut answers = Vec::new();
    let mut silent = Vec::new();
    for row in kept {
        if Instant::now() >= deadline {
            break;
        }
        // The other database program of this server can still answer.
        if silent.contains(&row.kind) {
            continue;
        }
        let answer = match DatabaseKind::from_key(&row.kind) {
            Some(kind) => timeout_at(deadline, exists(runner, kind, &row.name))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        if answer.is_none() {
            silent.push(row.kind.clone());
        }
        answers.push((row, answer));
    }
    answers
}

/// A setup can use a name again without changing its reservation until the setup ends.
async fn save_answers(server: &Server, answers: Vec<(KeptDatabase, Option<bool>)>) -> laravel::Result<()> {
    let Some(host) = Server::query()
        .filter(Server::id.eq(server.id) & Server::team_id.eq(server.team_id))
        .lock_for_update()
        .first()
        .await?
    else {
        return Ok(());
    };
    let local = Site::server_id.eq(host.id) & Site::database_server_id.is_null() & Site::database.eq("local");
    let names = answers.iter().map(|(kept, _)| kept.name.as_str());
    // A name is reserved even when a newer panel is needed to read the site.
    let sites: Vec<(i64, Option<String>)> = Site::query()
        .filter(local | Site::database_server_id.eq(host.id))
        .filter(Site::database_role.is_in(names) | Site::database_role.is_null())
        .order_by(Site::id)
        .lock_for_update()
        .select_column(Site::id)
        .add_select(["database_role"])
        .get()
        .await?;
    let reserved = sites
        .into_iter()
        .map(|(id, role)| role.unwrap_or_else(|| sokmo_engine::database::database_name(id.cast_unsigned())))
        .collect::<Vec<_>>();
    let rows = KeptDatabase::query()
        .filter(KeptDatabase::server_id.eq(host.id))
        .filter(KeptDatabase::id.is_in(answers.iter().map(|(kept, _)| kept.id)))
        .order_by(KeptDatabase::id)
        .lock_for_update()
        .get()
        .await?;
    for mut row in rows {
        let Some((_, answer)) = answers.iter().find(|(asked, _)| {
            asked.id == row.id && asked.updated_at == row.updated_at && asked.kind == row.kind && asked.name == row.name
        }) else {
            continue;
        };
        if *answer == Some(false) && !reserved.contains(&row.name) {
            row.delete().await?;
        } else {
            record(&mut row, *answer == Some(true)).await?;
        }
    }
    Ok(())
}

/// Ask the database host before locking it. A restore copy can outlive the main database. The first question without an
/// answer is the last one: a silent server would hold up the removal once for each name.
pub(crate) async fn missing(server: &Server, runner: &dyn Runner, site: &Site) -> Missing {
    let mut missing = Missing::default();
    if server.id != site.database_server_id.unwrap_or(site.server_id) || !can_ask(server) {
        return missing;
    }
    let Some(kind) = DatabaseKind::from_key(&site.database_kind) else {
        return missing;
    };
    for name in names_of(site).await.unwrap_or_default() {
        match exists(runner, kind, &name).await {
            Some(false) => missing.names.push(name),
            Some(true) => missing.present.push(name),
            None => {
                missing.silent = true;
                break;
            }
        }
    }
    missing
}

/// Its site is leaving. Call it in the transaction that says so, with the server locked.
pub async fn remember(server_id: u64, site: &Site) -> laravel::Result<()> {
    remember_except(server_id, site, &Missing::default()).await
}

/// A previous attempt can already have recorded a name the server now says is free.
pub(crate) async fn remember_except(server_id: u64, site: &Site, missing: &Missing) -> laravel::Result<()> {
    for name in names_of(site).await? {
        if missing.names.contains(&name) {
            forget_names(server_id, site, &[name]).await?;
        } else {
            let confirmed = missing.present.contains(&name);
            remember_name(server_id, site, name, confirmed).await?;
        }
    }
    Ok(())
}

/// A setup can make only the main database, never a missing restore copy.
pub(super) async fn remember_name(server_id: u64, site: &Site, name: String, confirmed: bool) -> laravel::Result<()> {
    if let Some(mut kept) = named(server_id, site, std::slice::from_ref(&name)).first().await? {
        record(&mut kept, confirmed).await?;
    } else {
        create!(KeptDatabase {
            server_id,
            name,
            kind: site.database_program().key(),
            domain: &site.domain,
            confirmed,
        })
        .await?;
    }
    Ok(())
}

/// A previous attempt already closed the login. Only update names it actually reserved.
pub(super) async fn revisit(server_id: u64, site: &Site, missing: &Missing) -> laravel::Result<()> {
    forget_names(server_id, site, &missing.names).await?;
    for mut kept in named(server_id, site, &names_of(site).await?).get().await? {
        let confirmed = missing.present.contains(&kept.name);
        record(&mut kept, confirmed).await?;
    }
    Ok(())
}

/// A second reservation invalidates any question already out, even in the same microsecond.
async fn record(kept: &mut KeptDatabase, confirmed: bool) -> laravel::Result<()> {
    let updated_at = claims::time().max(Timestamp::from_microsecond(kept.updated_at.as_microsecond() + 1)?);
    update!(kept { confirmed, updated_at }).await?;
    Ok(())
}

/// It is gone, or its site uses it again.
pub async fn forget(server_id: u64, site: &Site) -> laravel::Result<()> {
    forget_names(server_id, site, &names_of(site).await?).await
}

pub(super) async fn forget_names(server_id: u64, site: &Site, names: &[String]) -> laravel::Result<()> {
    named(server_id, site, names).delete().await?;
    Ok(())
}

/// Its own database, and the second one that a restore keeps beside it.
async fn names_of(site: &Site) -> laravel::Result<Vec<String>> {
    let mut names = vec![site.database_name()];
    if let Some(restore) = restores::with_copy(site).await? {
        names.extend(restore.copies().into_iter().map(str::to_owned));
    }
    Ok(names)
}

fn named(server_id: u64, site: &Site, names: &[String]) -> laravel::db::Builder<KeptDatabase> {
    KeptDatabase::query().filter(
        KeptDatabase::server_id.eq(server_id)
            & KeptDatabase::name.is_in(names)
            & KeptDatabase::kind.eq(site.database_program().key()),
    )
}

/// Whether this server can have a database of the site. Once its login is closed, only a reserved name says so.
pub(super) async fn can_have(server_id: u64, site: &Site) -> laravel::Result<bool> {
    Ok(site.uses_program()
        && (site.database_login_unsure
            || site.databases().exists().await?
            || !listed(server_id, site).await?.is_empty()))
}

pub(crate) async fn listed(server_id: u64, site: &Site) -> laravel::Result<Vec<String>> {
    named(server_id, site, &names_of(site).await?)
        .pluck(KeptDatabase::name)
        .await
}

/// The names that a new site or login on this server cannot have, whichever program they are in.
pub async fn names_on(server_id: u64) -> laravel::Result<Vec<String>> {
    let mut names = KeptDatabase::query()
        .filter(KeptDatabase::server_id.eq(server_id))
        .pluck(KeptDatabase::name)
        .await?;
    for copy in SiteMove::left_on(server_id).await? {
        names.extend(copy.names());
    }
    Ok(names)
}

#[derive(Default)]
pub(super) struct Reservations {
    pub names: Vec<String>,
    pub folders: Vec<String>,
    pub ports: Vec<i32>,
    pub php: Vec<String>,
    pub has_installation: bool,
}

impl Reservations {
    fn reserve(&mut self, copy: Installation, returning: Option<Uuid>) {
        if Some(copy.owner) == returning {
            self.has_installation = true;
        } else {
            self.names.extend(copy.names());
            self.folders.push(copy.slug.clone());
            self.ports.push(copy.port);
        }
        self.php.extend(copy.installed_php());
    }
}

pub(super) async fn for_site(server_id: u64, sites: &[Site]) -> laravel::Result<Reservations> {
    let mut taken = taken_on_all([(server_id, sites)], None).await?;
    Ok(taken.remove(&server_id).unwrap_or_default())
}

/// The names in use on the app server, for databases and Linux users.
pub async fn taken_on(server_id: u64, sites: &[Site]) -> laravel::Result<Vec<String>> {
    Ok(for_site(server_id, sites).await?.names)
}

pub(super) async fn taken_on_all<'a>(
    servers: impl IntoIterator<Item = (u64, &'a [Site])>,
    returning: Option<Uuid>,
) -> laravel::Result<HashMap<u64, Reservations>> {
    let mut names = HashMap::new();
    let mut hosts = HashMap::new();
    for (id, sites) in servers {
        names.insert(
            id,
            Reservations {
                names: sites::reserved_on_server(sites),
                folders: sites.iter().map(|site| site.slug.clone()).collect(),
                ..Default::default()
            },
        );
        hosts.extend(sites.iter().map(|site| (site.id, id)));
    }
    let logins: Vec<(i64, String)> = SiteDatabaseLogin::query()
        .filter(SiteDatabaseLogin::site_id.is_in(hosts.keys().copied()))
        .select_column(SiteDatabaseLogin::site_id)
        .add_select(["username"])
        .get()
        .await?;
    for (site, user) in logins {
        names.entry(hosts[&site.cast_unsigned()]).or_default().names.push(user);
    }
    let kept: Vec<(i64, String)> = KeptDatabase::query()
        .filter(KeptDatabase::server_id.is_in(names.keys().copied()))
        .select_column(KeptDatabase::server_id)
        .add_select(["name"])
        .get()
        .await?;
    for (server, name) in kept {
        names.entry(server.cast_unsigned()).or_default().names.push(name);
    }
    for (id, copies) in SiteMove::installations(&names.keys().copied().collect::<Vec<_>>()).await? {
        let taken = names.entry(id).or_default();
        for copy in copies {
            taken.reserve(copy, returning);
        }
    }
    Ok(names)
}

/// Those in use on a server that keeps databases for others.
pub async fn taken_on_host(server_id: u64) -> laravel::Result<Vec<String>> {
    let guests = Site::query().filter(Site::database_server_id.eq(server_id));
    reserved_names(server_id, guests, false).await
}

async fn reserved_names(server_id: u64, sites: db::Builder<Site>, local: bool) -> laravel::Result<Vec<String>> {
    let rows: Vec<(i64, Option<String>, Option<String>)> = sites
        .select_column(Site::id)
        .add_select(["database_role", "user_name"])
        .get()
        .await?;
    let ids = rows.iter().map(|(id, _, _)| id.cast_unsigned());
    let mut taken = SiteDatabaseLogin::query()
        .filter(SiteDatabaseLogin::site_id.is_in(ids))
        .pluck(SiteDatabaseLogin::username)
        .await?;
    for (id, role, user) in rows {
        let legacy = || sokmo_engine::database::database_name(id.cast_unsigned());
        taken.push(role.unwrap_or_else(legacy));
        if local {
            taken.push(user.unwrap_or_else(legacy));
        }
    }
    taken.extend(names_on(server_id).await?);
    Ok(taken)
}

/// Gives a site without a database the next free name, after the server refused the one it has: a database
/// was kept there that the panel does not remember. The same for its Linux user, which PostgreSQL would let in
/// as the role of that name. Returns whether the setup can run again.
pub async fn take_next_name(
    remote: &dyn Remote,
    site: &mut Site,
    error: &laravel::Error,
    tried: &mut Tried,
) -> laravel::Result<bool> {
    let reason = error.to_string();
    if !refused(&reason) || site.may_be_running() || site.databases().exists().await? {
        return Ok(false);
    }
    // PostgreSQL on the same server refuses before anything of the site is there. Elsewhere the server
    // knows the site by then.
    let registered = site.database_server_id.is_some() || site.database_program() != DatabaseKind::Postgresql;
    let (database, user) = (site.database_name(), site.unix_user());
    let (change_database, change_user) = match refused_name(&reason) {
        Some(name) if name == user && name != database => (false, true),
        Some(name) if name == database => (true, name == user && !registered),
        // The user is meant too when it has the same name. Otherwise only the second time, because the first new
        // name of the database can be enough.
        _ => {
            let either = reason.contains("role already exists") && !tried.databases.is_empty();
            (true, !registered && (user == database || either))
        }
    };
    let change_user = change_user && site.shared_with.is_none();
    if !change_database && !change_user {
        return Ok(false);
    }
    if change_database {
        tried.databases.push(database.clone());
    }
    if change_user {
        tried.users.push(user);
    }
    let mut old = Some(false);
    if registered && change_database {
        let mut server = Server::find_or_fail(site.server_id).await?;
        let connection = remote.connect(&server).await?;
        let agent = Box::pin(keep_current_now(&connection, &mut server, DATABASE_NAME_AGENT)).await?;
        if agent.is_none_or(|agent| agent < DATABASE_NAME_AGENT) {
            return Ok(false);
        }
        // A setup that was cut off can have opened the way to the database already, under the name it had.
        if site.database_server_id.is_some() {
            old = close_for_rename(remote, site, error).await?;
        }
    }
    let changed = db::transaction(async |_| {
        let Some(mut latest) = lock_for_rename(site).await? else {
            return Ok(None);
        };
        let here = sites::reserving_names(latest.server_id);
        let mut taken = reserved_names(latest.server_id, here, true).await?;
        taken.extend(tried.databases.iter().chain(&tried.users).cloned());
        if change_user {
            let user_name = next_name(&latest.slug, tried.users.first().unwrap_or(&latest.slug), &taken, "");
            update!(latest { user_name }).await?;
        }
        if change_database {
            if let Some(id) = latest.database_server_id {
                if old != Some(false) {
                    // This only blocks reuse. Removal sends the site's new identity, never this reservation.
                    remember_name(id, &latest, latest.database_name(), old == Some(true)).await?;
                } else if latest.database_login_unsure {
                    forget_names(id, &latest, &[latest.database_name()]).await?;
                }
                taken.extend(taken_on_host(id).await?);
            }
            let database_role = next_name(
                &latest.slug,
                tried.databases.first().unwrap_or(&latest.slug),
                &taken,
                "_",
            );
            // Its server just said that nothing is open under the name before.
            update!(latest {
                database_role,
                database_login_unsure: false,
            })
            .await?;
        }
        Ok(Some(latest))
    })
    .await?;
    let Some(latest) = changed else {
        tracing::warn!(
            site = site.id,
            "the site changed while its setup looked for another name"
        );
        return Ok(false);
    };
    *site = latest;
    Ok(true)
}

/// Closing the login does not say whether an interrupted setup made the database.
async fn close_for_rename(remote: &dyn Remote, site: &Site, error: &laravel::Error) -> laravel::Result<Option<bool>> {
    let host = databases::host(site).await?;
    let db = remote.connect(&host).await?;
    databases::revoke(&db, site.database_identity()).await?;
    if !site.database_login_unsure || error.is::<databases::NameRefused>() {
        return Ok(Some(false));
    }
    if !can_ask(&host) {
        return Ok(None);
    }
    Ok(exists(&*db.runner, site.database_program(), &site.database_name()).await)
}

/// What a person edits meanwhile, such as the health path, is no reason to stop.
async fn lock_for_rename(site: &Site) -> laravel::Result<Option<Site>> {
    let ids = [Some(site.server_id), site.database_server_id];
    let servers = Server::query()
        .filter(Server::id.is_in(ids.into_iter().flatten()) & Server::team_id.eq(site.team_id))
        .order_by(Server::id)
        .lock_for_update()
        .get()
        .await?;
    if servers.len() != ids.into_iter().flatten().count() {
        return Ok(None);
    }
    let latest = databases::lock_placement(site).await?;
    if !databases::same_setup(site, &latest)
        || latest.unix_user() != site.unix_user()
        || latest.shared_with != site.shared_with
        || latest.may_be_running()
        || latest.databases().exists().await?
    {
        return Ok(None);
    }
    Ok(Some(latest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sokmo_engine::{FakeResponse, FakeRunner, RemoteCommand, RunnerError, RunningCommand};
    use std::time::Duration;

    #[test]
    fn returning_ignores_only_the_same_installations_names() {
        let shop = Installation {
            owner: Uuid::nil(),
            user: "merchant".into(),
            slug: "store".into(),
            database: "orders".into(),
            php: Some("8.4".into()),
            port: 8001,
            hostnames: vec!["shop.example.com".into()],
            complete: true,
        };
        for owner in [None, Some(Uuid::from_u128(1)), Some(shop.owner)] {
            let mut taken = Reservations::default();
            taken.names.push("reports".into());
            taken.reserve(shop.clone(), owner);
            assert_eq!(taken.php, ["8.4"]);
            if owner == Some(shop.owner) {
                assert!(taken.has_installation);
                assert_eq!(taken.names, ["reports"]);
                assert!(taken.folders.is_empty() && taken.ports.is_empty());
            } else {
                assert!(!taken.has_installation);
                assert_eq!(taken.names, ["reports", "merchant", "orders"]);
                assert_eq!(taken.folders, ["store"]);
                assert_eq!(taken.ports, [8001]);
            }
        }
    }

    struct Slow(FakeRunner);

    #[async_trait::async_trait]
    impl Runner for Slow {
        async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
            tokio::time::sleep(Duration::from_secs(11)).await;
            self.0.run(command).await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn all_kept_names_share_one_time_limit_and_the_last_question_counts() {
        let runner = Slow(FakeRunner::new());
        runner.0.on_key("database.exists", FakeResponse::ok().stdout("false"));
        let kept = (1..=3)
            .map(|id| KeptDatabase {
                id,
                server_id: 1,
                name: format!("shop_{id}"),
                kind: "postgresql".into(),
                domain: "shop.example.com".into(),
                confirmed: false,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
                __connection: Default::default(),
            })
            .collect();
        let start = Instant::now();
        let answers = ask_kept(&runner, kept).await;
        assert_eq!(start.elapsed(), QUESTIONS);
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].1, Some(false));
        assert_eq!(answers[1].1, None);
    }

    #[test]
    fn the_server_says_which_name_it_means() {
        for (reason, name) in [
            (
                "Error: A PostgreSQL role already exists for another site. It is named shop_2.",
                Some("shop_2"),
            ),
            ("Error: Database role sudo matches an existing Unix group", Some("sudo")),
            ("Error: Database role shop matches another Unix account", Some("shop")),
            ("Error: Unix group wheel already exists", Some("wheel")),
            ("Error: Unmanaged user shop", Some("shop")),
            ("Error: Unmanaged home /home/shop", Some("shop")),
            ("Error: A PostgreSQL role already exists for another site.", None),
            ("Error: The PostgreSQL database has another owner.", None),
        ] {
            assert!(refused(reason), "{reason}");
            assert_eq!(refused_name(reason), name, "{reason}");
        }
    }

    #[test]
    fn a_new_setup_goes_on_after_the_number_it_has() {
        for (name, separator, next) in [
            ("shop", "_", "shop_2"),
            ("shop_6", "_", "shop_7"),
            ("shop6", "", "shop7"),
            ("shop2027", "", "shop20272"),
            ("orders", "_", "orders_2"),
        ] {
            assert_eq!(next_name("shop", name, &[name.to_owned()], separator), next);
        }
        assert_eq!(next_name("site", "site", &["site".to_owned()], "_"), "site2");
    }
}
