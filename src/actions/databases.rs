use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use laravel::db;
use laravel::model::{create, update};
use laravel::time::Timestamp;
use laravel::validation::invalid;
use sokmo_engine::{
    RemoteCommand, RunnerError,
    agent::{self, RemoteDatabase},
    copies::{AgreedCopy, RemovedDatabases},
    database::DatabaseKind,
    look::LoginLook,
    mysql::agent_for,
};

use super::database_logins::OwnDatabase;
use super::pair_network::Shared;
use super::server_pairs;
use crate::models::{
    PairNetwork, PairState, Runtime, Server, ServerDatabase, ServerPair, ServerRole, ServerStatus, SetupStatus, Site,
    SiteDatabase, SiteDatabaseLogin,
};
use crate::services::{
    commands,
    remote::{Connection, Remote},
    site_data,
};
use crate::support::writes::boxed_transaction;

/// Only a managed placement can enable forwarding. User-supplied URLs never select a destination.
pub fn tunnel_address(site: &Site) -> Option<IpAddr> {
    if site.database_revoking_at.is_some() || site.database_login_open {
        return None;
    }
    match site.database.as_str() {
        "local" => Some(std::net::Ipv4Addr::LOCALHOST.into()),
        "server" if site.database_server_id.is_some() && site.database_network.is_some() => {
            remote_url(site.environment.as_deref()?, site.database_program())
                // Already the address of somebody else's database, while the old login is still to close.
                .filter(|(_, url)| site.pending_database_url.as_deref() != Some(url))
                .map(|(ip, _)| ip)
        }
        _ => None,
    }
}

/// The words of an address for this program, as Laravel, Laravel for Rust and Go read them.
fn scheme(kind: DatabaseKind) -> &'static str {
    match kind {
        DatabaseKind::Postgresql => "postgres",
        DatabaseKind::Mysql => "mysql",
        DatabaseKind::Mariadb => "mariadb",
    }
}

/// What the app gets as `DATABASE_URL`.
pub fn url(kind: DatabaseKind, name: &str, password: &str, address: IpAddr) -> String {
    let address = SocketAddr::new(address, kind.port());
    format!("{}://{name}:{password}@{address}/{name}", scheme(kind))
}

/// Where the socket of the server's own PostgreSQL is. The second is the same folder: `/var/run` is a link.
pub const SOCKET_FOLDERS: [&str; 2] = ["/var/run/postgresql", "/run/postgresql"];

/// The same for PostgreSQL on the app's own server, over its socket. Laravel for PHP, Rust and Go let the
/// option decide over the host. What does not know the option still comes in, over the network address.
pub fn socket_url(name: &str, password: &str) -> String {
    let url = url(
        DatabaseKind::Postgresql,
        name,
        password,
        std::net::Ipv4Addr::LOCALHOST.into(),
    );
    format!("{url}?host={}", SOCKET_FOLDERS[0])
}

/// What PostgreSQL on the site's own server says to this password, at an address or at its socket.
pub async fn sign_in(
    connection: &Connection,
    site: &sokmo_engine::SiteTarget,
    host: &str,
    password: &str,
) -> LoginLook {
    ask_sign_in(connection, site, host, password)
        .await
        .unwrap_or(LoginLook::Unknown)
}

/// The same, with `None` when the server did not answer at all.
pub(super) async fn ask_sign_in(
    connection: &Connection,
    site: &sokmo_engine::SiteTarget,
    host: &str,
    password: &str,
) -> Option<LoginLook> {
    let command = site_data::sign_in(site, connection.agent(), host, password);
    let said = commands::capture_data(&*connection.runner, &command).await.ok()?;
    if said.disconnected {
        return None;
    }
    Some(match LoginLook::from_psql(&said.lines.join("\n")) {
        LoginLook::Ok if !said.succeeded => LoginLook::Unknown,
        look => look,
    })
}

/// Why this has to wait, for a site whose database is not in PostgreSQL. `what` is what Sokmo cannot
/// make for it.
pub fn not_yet(site: &Site, what: &str) -> Option<String> {
    let kind = site.database_program();
    (site.database != "none" && kind != DatabaseKind::Postgresql)
        .then(|| format!("Sokmo cannot make {what} for {} yet.", kind.name()))
}

/// A site in MySQL or MariaDB needs a newer agent on each server that has a part in it. The older ones refuse the
/// whole request.
pub async fn ready_for(connection: &Connection, server: &mut Server, kind: DatabaseKind) -> laravel::Result<()> {
    if kind == DatabaseKind::Postgresql {
        return Ok(());
    }
    let needed = agent_for(kind);
    let known = server.agent_version.as_deref();
    let known = known.and_then(|version| agent::parse_version(&format!("sokmo-agent {version}")));
    let enough = |version: Option<_>| version.is_some_and(|version| version >= needed);
    if enough(known) || enough(Box::pin(super::agent_updates::keep_current_now(connection, server, needed)).await?) {
        return Ok(());
    }
    if let Some(newer) = server.newer_agent() {
        return Err(laravel::Error::msg(newer));
    }
    let (major, minor, patch) = needed;
    Err(laravel::Error::msg(format!(
        "{} needs sokmo-agent {major}.{minor}.{patch} or later for a site with {}. Check the server page and retry.",
        server.name,
        kind.name()
    )))
}

fn remote_url(environment: &str, kind: DatabaseKind) -> Option<(IpAddr, String)> {
    let raw = environment
        .lines()
        .find_map(|line| line.strip_prefix("DATABASE_URL="))?;
    let url = super::environments::unquote(raw);
    let (_, authority) = url.strip_prefix(scheme(kind))?.strip_prefix("://")?.split_once('@')?;
    let endpoint = authority.split_once('/')?.0.parse::<SocketAddr>().ok()?;
    (endpoint.port() == kind.port() && !endpoint.ip().is_loopback()).then_some((endpoint.ip(), url))
}

pub async fn host(site: &Site) -> laravel::Result<Server> {
    Server::query()
        .filter(
            Server::id.eq(site.database_server_id.ok_or_else(|| laravel::abort(409))?)
                & Server::team_id.eq(site.team_id)
                & Server::role.eq(ServerRole::Database),
        )
        .first_or_fail()
        .await
}

/// The database program has to restart before it takes the login. This says nothing about one from before: the agent
/// asks for the restart also when that is active at the same address.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct WaitsForRestart(String);

fn restart_message(server: &Server, kind: DatabaseKind) -> String {
    match kind {
        DatabaseKind::Postgresql => format!(
            "Restart PostgreSQL on {} to bind its public address, then retry setup.",
            server.name
        ),
        // It reads every address only at its start, a private one too.
        _ => format!(
            "Restart {} on {} so that it listens for this site, then retry setup. Its page has the button.",
            kind.name(),
            server.name
        ),
    }
}

/// The restart of PostgreSQL that this site waits for.
pub fn needs_restart(site: &Site, server: &Server) -> bool {
    server.postgres_restart_pending
        && server.role == ServerRole::Database
        && site.database_server_id == Some(server.id)
        && site.setup_status == SetupStatus::Failed
        && site.setup_error.as_deref() == Some(restart_message(server, DatabaseKind::Postgresql).as_str())
}

async fn tls_agent(connection: &Connection, server: &mut Server) -> laravel::Result<()> {
    if (!connection.agent() && server.role != ServerRole::Database)
        || server
            .agent_version
            .as_deref()
            .and_then(|v| agent::parse_version(&format!("sokmo-agent {v}")))
            .is_some_and(|v| v >= agent::DATABASE_TLS_AGENT)
    {
        return Ok(());
    }
    let version = if connection.agent() {
        Box::pin(super::agent_updates::keep_current_now(
            connection,
            server,
            agent::DATABASE_TLS_AGENT,
        ))
        .await?
    } else {
        let report = commands::require(connection, &agent::version()).await?;
        agent::parse_version(&report.lines.join("\n"))
    };
    if version.is_none_or(|v| v < agent::DATABASE_TLS_AGENT) {
        return Err(laravel::Error::msg(server.newer_agent().unwrap_or_else(|| {
            format!(
                "{} needs sokmo-agent 0.8.2 for public PostgreSQL. Check the server page.",
                server.name
            )
        })));
    }
    Ok(())
}

async fn install_ca(
    connection: &Connection,
    server: &mut Server,
    site: &Site,
    output: commands::Captured,
) -> laravel::Result<()> {
    let pem = format!("{}\n", output.lines.join("\n").trim_end());
    if !agent::valid_postgres_ca(&pem) || server.postgres_ca_pem.as_ref().is_some_and(|saved| saved != &pem) {
        return Err(laravel::Error::msg(
            "The CA of the database server is missing, invalid or has changed. Check the database server.",
        ));
    }
    let install = agent::database_ca(&site.target()?, site.database_program(), connection.agent(), &pem)?;
    commands::require(connection, &install).await?;
    if server.postgres_ca_pem.is_none() {
        update!(server {
            postgres_ca_pem: Some(pem)
        })
        .await?;
    }
    Ok(())
}

/// The address with the check of the certificate. Its other options can choose the database, so they stay.
fn verified_url(kind: DatabaseKind, url: &str, base_dir: &str) -> String {
    const CHECKS: &[&str] = &["sslmode", "ssl-mode", "sslrootcert", "ssl-ca"];
    let (base, options) = url.split_once('?').unwrap_or((url, ""));
    let kept: String = options
        .split('&')
        .filter(|option| !option.is_empty() && !CHECKS.contains(&option.split('=').next().unwrap_or_default()))
        .flat_map(|option| [option, "&"])
        .collect();
    let file = format!("{base_dir}/shared/{}", agent::database_ca_file(kind));
    match kind {
        DatabaseKind::Postgresql => format!("{base}?{kept}sslmode=verify-full&sslrootcert={file}"),
        DatabaseKind::Mysql | DatabaseKind::Mariadb => {
            format!("{base}?{kept}ssl-mode=verify_identity&ssl-ca={file}")
        }
    }
}

/// The site's database on `server`, at each address that it can have there.
fn own_on(server: &Server, site: &Site) -> OwnDatabase {
    OwnDatabase {
        addresses: std::iter::once(server.ip_address)
            .chain(server.private_ip_address)
            .collect(),
        ..own_at(server.ip_address, site)
    }
}

fn own_at(address: IpAddr, site: &Site) -> OwnDatabase {
    OwnDatabase {
        kind: site.database_program(),
        name: site.database_name(),
        addresses: vec![address],
    }
}

/// As Sokmo makes the password of a site's database.
pub(super) fn made_here(password: &str) -> bool {
    password.len() == 32 && password.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// The password that Sokmo gave this login before, from the address that the app reads. A new one would leave an
/// address that somebody wrote in another key with the old one.
fn password_before(server: &Server, site: &Site) -> Option<String> {
    let own = own_on(server, site);
    let php = site.runtime == Runtime::Php;
    let environment = super::environments::contents(site);
    let value = |key| super::environments::last_value(environment, key).flatten();
    let ours = |user: &str, password: &str| (user == own.name && made_here(password)).then(|| password.to_owned());
    let in_address = |key| {
        let url = url::Url::parse(&value(key)?).ok()?;
        ours(url.username(), url.password()?).filter(|_| own.is_in(environment, key, php) == Some(true))
    };
    let in_parts = || {
        let used = own.is_in_parts(environment, php);
        ours(&value("DB_USERNAME")?, &value("DB_PASSWORD")?).filter(|_| used)
    };
    php.then(|| in_address("DB_URL").or_else(in_parts))
        .flatten()
        .or_else(|| in_address("DATABASE_URL"))
}

/// Refresh an existing public placement without rotating its password or re-opening access.
pub async fn refresh_public(
    remote: &dyn Remote,
    app: &mut Server,
    connection: &Connection,
    site: &mut Site,
) -> laravel::Result<()> {
    let mut server = host(site).await?;
    let refreshed = Box::pin(refresh_on(&mut server, remote, app, connection, site)).await;
    refreshed.map_err(|error| name_host(error, &server))
}

async fn refresh_on(
    server: &mut Server,
    remote: &dyn Remote,
    app: &mut Server,
    connection: &Connection,
    site: &mut Site,
) -> laravel::Result<()> {
    if server.status != ServerStatus::Ready || server.switching_agent {
        return Err(laravel::Error::msg("Database server is not ready."));
    }
    let kind = site.database_program();
    let php = site.runtime == Runtime::Php;
    let own = OwnDatabase {
        kind,
        name: site.database_name(),
        addresses: vec![server.ip_address],
    };
    let environment = super::environments::contents(site);
    // PHP can have the address in either key, and something else in the other one.
    let keys: Vec<_> = ["DATABASE_URL", "DB_URL"]
        .into_iter()
        .filter(|key| (php || *key == "DATABASE_URL") && own.is_in(environment, key, php) == Some(true))
        .collect();
    if keys.is_empty() && own.is_used(environment, php) != Some(true) {
        return Err(laravel::Error::msg(format!(
            "Missing or unexpected managed {} address.",
            kind.name()
        )));
    }
    let db = remote.connect(server).await?;
    Box::pin(ready_for(&db, server, kind)).await?;
    Box::pin(ready_for(connection, app, kind)).await?;
    Box::pin(tls_agent(&db, server)).await?;
    Box::pin(tls_agent(connection, app)).await?;
    let command = RemoteDatabase::Certificate {
        site: site.database_identity(),
    }
    .command()?;
    let output = Box::pin(commands::capture_data(&*db.runner, &command)).await?;
    if !output.succeeded {
        return Err(laravel::Error::msg(format!(
            "Could not verify the existing public {} grant.",
            kind.name()
        )));
    }
    Box::pin(install_ca(connection, server, site, output)).await?;
    for key in keys {
        // The second one can be a reference to the first, which is right by then.
        let Some(url) = super::environments::last_value(super::environments::contents(site), key).flatten() else {
            continue;
        };
        let verified = verified_url(kind, &url, &site.base_dir());
        if url != verified {
            super::environments::set_address(site, key, &verified).await?;
        }
    }
    Ok(())
}

/// The private addresses to use, when the two servers certainly share a network. Two networks can use the
/// same addresses, so the addresses alone prove nothing. `only`: the site has no other way.
async fn private_way(
    [from, to]: [&Connection; 2],
    app: &mut Server,
    database: &mut Server,
    only: bool,
) -> laravel::Result<Option<(IpAddr, IpAddr)>> {
    let pair = ServerPair::first_where(ServerPair::app_server_id.eq(app.id))
        .await?
        .filter(|pair| pair.database_server_id == database.id && pair.state == PairState::Connected);
    match pair.and_then(|pair| pair.network) {
        // The test of the pair saved the addresses that worked. When they changed since, it is tested again.
        Some(PairNetwork::Private) => {
            let saved = app.private_ip_address.zip(database.private_ip_address);
            if let Some((source, address)) = saved
                && agent::private_pair(source, address)
            {
                return Ok(Some((source, address)));
            }
        }
        // Perhaps they share a network, and only the port of the database did not answer there.
        Some(PairNetwork::Encrypted) if !only => return Ok(None),
        Some(PairNetwork::Encrypted) => {}
        None => {}
    }
    let mut shared = Box::pin(server_pairs::private_way([from, to], app, database)).await?;
    if matches!(shared, Shared::OldAgent) {
        let minimum = agent::NETWORK_PROOF_AGENT;
        let version = Box::pin(super::agent_updates::keep_current_now(to, database, minimum)).await?;
        if version.is_some_and(|version| version >= minimum) {
            shared = Box::pin(server_pairs::private_way([from, to], app, database)).await?;
        }
    }
    Ok(match shared {
        Shared::Yes(way) => Some((way.source, way.address)),
        Shared::No | Shared::OldAgent => None,
    })
}

/// Why a site of Laravel for Go cannot use the database of the other server. `found`: the two share a private
/// network.
fn no_private_way(app: &Server, server: &Server, kind: DatabaseKind, found: bool) -> laravel::Error {
    let (app, server, name) = (&app.name, &server.name, kind.name());
    laravel::Error::msg(if found {
        format!(
            "{app} cannot reach {name} on {server} over their private network. Check that the firewall of {server} \
             and of its provider let {app} in on port {}, then retry setup.",
            kind.port()
        )
    } else {
        format!(
            "Laravel for Go reaches {name} on another server only over a private network. Sokmo could not prove that \
             {app} and {server} share one. Put both in one, then retry setup."
        )
    })
}

/// The server has one address for the login of a site, and the app may be using it.
fn open_elsewhere(app: &Server, server: &Server) -> laravel::Error {
    let (app, server) = (&app.name, &server.name);
    laravel::Error::msg(format!(
        "{server} has the login of this site open at another address. The app may be using it, so Sokmo did not close \
         it. Check on the pages of {app} and {server} that their addresses are right and that both are in the same \
         private network as before, then retry setup."
    ))
}

fn address_changed(app: &Server, server: &Server) -> laravel::Error {
    laravel::Error::msg(format!(
        "Another setup changed the private address of {} or {} meanwhile. Retry setup.",
        app.name, server.name
    ))
}

/// The reason of a failed setup for a reader without the page, which says the rest on a line of its own: the other
/// server may still let the site in.
pub async fn with_warning(site: &Site, reason: &str) -> String {
    if !site.database_login_unsure {
        return reason.to_owned();
    }
    let host = Box::pin(host(site)).await.map(|host| host.name);
    let host = host.as_deref().unwrap_or("its server");
    let first = reason.trim_end();
    let stop = if first.ends_with('.') { "" } else { "." };
    format!(
        "{first}{stop} The database on {host} may still be open to this site. Retry the setup, or remove the site to \
         close it."
    )
}

/// An error about the host key has only the address, and the setup has two servers.
fn name_host(error: laravel::Error, server: &Server) -> laravel::Error {
    match error.downcast_ref() {
        Some(RunnerError::HostKeyMismatch { host }) if *host == server.ip_address.to_string() => {
            laravel::Error::msg(format!("Could not connect to {}. {error}", server.name))
        }
        _ => error,
    }
}

fn cannot_reach(kind: DatabaseKind) -> laravel::Error {
    laravel::Error::msg(format!(
        "The app server cannot reach {} on port {}.",
        kind.name(),
        kind.port()
    ))
}

pub async fn create(
    remote: &dyn Remote,
    app: &mut Server,
    connection: &Connection,
    site: &mut Site,
) -> laravel::Result<()> {
    let mut server = host(site).await?;
    let mut open = site.database_login_unsure;
    let made = Box::pin(create_on(&mut server, &mut open, remote, app, connection, site)).await;
    if made.is_err()
        && site.database_login_unsure
        && !open
        && let Err(error) = Box::pin(login_closed(site)).await
    {
        tracing::warn!(site_id = site.id, %error, "could not save that the login of a database is closed");
    }
    made.map_err(|error| name_host(error, &server))
}

/// Makes the login, also when an earlier setup made one and did not end with it. `open` says after an error whether
/// the server may still let the site in.
async fn create_on(
    server: &mut Server,
    open: &mut bool,
    remote: &dyn Remote,
    app: &mut Server,
    connection: &Connection,
    site: &mut Site,
) -> laravel::Result<()> {
    if server.status != ServerStatus::Ready || server.switching_agent {
        return Err(laravel::Error::msg("Database server is not ready."));
    }
    let db = remote.connect(server).await?;
    if server
        .agent_version
        .as_deref()
        .and_then(|v| agent::parse_version(&format!("sokmo-agent {v}")))
        .is_none_or(|v| v < agent::REMOTE_DATABASE_AGENT)
    {
        let version = Box::pin(super::agent_updates::keep_current_now(
            &db,
            server,
            agent::REMOTE_DATABASE_AGENT,
        ))
        .await?;
        if version.is_some_and(|v| v < agent::REMOTE_DATABASE_AGENT) {
            return Err(laravel::Error::msg(format!(
                "{} needs sokmo-agent 0.8.0 or later to host a site's database. Sokmo could not update it; see the server page.",
                server.name
            )));
        }
    }
    let kind = site.database_program();
    // Before a request that an older agent cannot read, and before the first change.
    Box::pin(ready_for(&db, server, kind)).await?;
    Box::pin(ready_for(connection, app, kind)).await?;
    let password = password_before(server, site).unwrap_or_else(|| laravel::str::random(32));
    let before = own_on(server, site);
    let php = site.runtime == Runtime::Php;
    let live = site.may_be_running();
    // Its driver takes the authority of MySQL only from the code of the app, not from an address.
    let only_private = kind != DatabaseKind::Postgresql && site.runtime == Runtime::Go;
    let private = Box::pin(private_way([connection, &db], app, server, only_private)).await?;
    let mut candidates =
        private
            .into_iter()
            .map(|(a, b)| (a, b, false))
            .chain([(app.ip_address, server.ip_address, true)]);
    let mut elsewhere = false;
    let mut in_use = false;
    let (source, address, public) = loop {
        let Some((source, address, public)) = candidates.next() else {
            return Err(if in_use {
                open_elsewhere(app, server)
            } else {
                cannot_reach(kind)
            });
        };
        if public && only_private {
            if in_use {
                return Err(open_elsewhere(app, server));
            }
            return Err(no_private_way(app, server, kind, private.is_some()));
        }
        if public {
            Box::pin(tls_agent(&db, server)).await?;
            Box::pin(tls_agent(connection, app)).await?;
        }
        let grant = RemoteDatabase::Grant {
            site: site.database_identity(),
            password: password.clone(),
            source,
            address,
            public,
        }
        .command()?;
        // Before the server is asked: the answer can get lost, and this worker too.
        if !site.database_login_unsure {
            update!(site {
                database_login_unsure: true
            })
            .await?;
        }
        let mut result = Box::pin(commands::capture_data(&*db.runner, &grant)).await;
        // Perhaps an earlier setup of this site opened its database on another address and was cut off. The
        // server keeps its name then, so no other one would work.
        if result
            .as_ref()
            .is_ok_and(|output| !output.succeeded && output.last_line().contains(super::kept_databases::STILL_GRANTED))
        {
            *open = true;
            if live {
                // The next address can be the one that is open.
                in_use = true;
                continue;
            }
            if let Err(error) = Box::pin(revoke(&db, site.database_identity())).await {
                if !public || private.is_none() {
                    return Err(error);
                }
                // The private way did not work, and that is why the setup came here.
                tracing::warn!(site_id = site.id, %error, "could not close the database for another address");
                return Err(cannot_reach(kind));
            }
            *open = false;
            result = Box::pin(commands::capture_data(&*db.runner, &grant)).await;
        }
        let output = match result {
            Ok(output) if output.succeeded => output,
            Err(error) if commands::never_ran(&error) => return Err(error),
            failure => {
                let wanted = format!("Restart {}", kind.name());
                let output = failure.as_ref().ok();
                if output.is_some_and(|out| out.last_line().contains(&wanted)) {
                    // It takes no second grant for another address, so the private one of this try is closed. One
                    // from before can be active at this address. The page looks for exactly this message.
                    *open &= !elsewhere;
                    if kind == DatabaseKind::Postgresql {
                        update!(server {
                            postgres_restart_pending: true
                        })
                        .await?;
                    } else {
                        ServerDatabase::query()
                            .filter(ServerDatabase::server_id.eq(server.id))
                            .update()
                            .restart_pending(true)
                            .await?;
                    }
                    return Err(WaitsForRestart(restart_message(server, kind)).into());
                }
                let grant = Grant::failed(output);
                let closed = Box::pin(clean_up(&db, site, grant, live)).await;
                // A name of somebody else opens nothing.
                *open = !closed && (*open || !matches!(grant, Grant::Refused));
                let (name, kind) = (&server.name, kind.name());
                return Err(laravel::Error::msg(match grant {
                    Grant::Refused => format!(
                        "{name} already has a user {} that is not of this site.",
                        site.database_name()
                    ),
                    Grant::Made => format!(
                        "{name} made the database, but could not open it for this site. Check the firewall of {name}, \
                         then retry setup."
                    ),
                    Grant::Silent => format!(
                        "{name} did not say whether it made the database. Check that it is online, then retry setup."
                    ),
                    // An agent before 0.15.0 never says that the database is there.
                    Grant::Unfinished => format!(
                        "{name} did not finish setting up the database. Check on its page that {kind} is running, then \
                         retry setup."
                    ),
                }));
            }
        };
        let probe = Box::pin(commands::capture(&*connection.runner, &probe(kind, address))).await;
        let silent = probe.as_ref().map_or(true, |out| out.disconnected || out.timed_out);
        if silent && live {
            // Another address would close this one, and the app may be using it.
            *open = true;
            return Err(laravel::Error::msg(format!(
                "{} did not say whether it reaches {}. Check that it is online, then retry setup.",
                app.name,
                kind.name()
            )));
        }
        if probe.is_ok_and(|out| out.succeeded) {
            if public && let Err(error) = Box::pin(install_ca(connection, server, site, output)).await {
                *open = !Box::pin(clean_up(&db, site, Grant::Made, live)).await;
                return Err(error);
            }
            break (source, address, public);
        }
        // The server has the login only here now. The app has no use for that when it certainly reads another address:
        // one that the panel saved may not have reached it.
        let environment = super::environments::contents(site);
        let here = own_at(address, site);
        let unused = site.environment_changes.0.is_empty()
            && before.is_used(environment, php) == Some(true)
            && here.is_used(environment, php) == Some(false)
            && here.is_in(environment, "DATABASE_URL", php) != Some(true);
        *open = !Box::pin(clean_up(&db, site, Grant::Made, live && !unused)).await;
        elsewhere = true;
    };
    let name = site.database_name();
    let network = if public { "public" } else { "private" };
    let now = own_at(address, site);
    // The same address keeps the other options that somebody gave it.
    let environment = super::environments::contents(site);
    let base = super::environments::last_value(environment, "DATABASE_URL")
        .flatten()
        .filter(|old| old.contains(&format!("//{name}:{password}@")))
        .filter(|_| now.is_in(environment, "DATABASE_URL", php) == Some(true))
        .unwrap_or_else(|| url(kind, &name, &password, address));
    let url = if public {
        verified_url(kind, &base, &site.base_dir())
    } else {
        base
    };
    let saved = Box::pin(boxed_transaction(async || {
        if !public && !Box::pin(super::pair_network::keep(app, server, (source, address))).await? {
            return Err(address_changed(app, server));
        }
        if !site.databases().exists().await? {
            create!(SiteDatabase {
                site: &*site,
                name: &name,
                username: &name
            })
            .await?;
        }
        // The login stays unsure until the setup is done, because a later step can fail and take it back.
        update!(site {
            database_network: Some(network)
        })
        .await?;
        super::kept_databases::forget(server.id, site).await?;
        let led = |key| before.is_in(super::environments::contents(site), key, php) == Some(true);
        let written = php && led("DB_URL");
        let parts = before.is_in_parts(super::environments::contents(site), php);
        // PHP can have an address of its own there, beside the one that it reads.
        let own_address = !(written || parts) || led("DATABASE_URL");
        if parts {
            Box::pin(super::environments::set_parts(site, address, &password, &url)).await?;
        }
        if own_address {
            Box::pin(super::environments::set_database_url(site, &url)).await?;
        }
        // Somebody wrote the address by hand, and the database answers at another one now.
        if written && now.is_in(super::environments::contents(site), "DB_URL", php) != Some(true) {
            Box::pin(super::environments::set_address(site, "DB_URL", &url)).await?;
        }
        Box::pin(super::site_keys::placement_changed(site)).await
    }))
    .await;
    if saved.is_err() {
        *open = !Box::pin(clean_up(&db, site, Grant::Made, live)).await;
    }
    saved
}

#[derive(Clone, Copy)]
enum Grant {
    Made,
    Silent,
    Refused,
    Unfinished,
}

impl Grant {
    fn failed(output: Option<&commands::Captured>) -> Self {
        let Some(out) = output else { return Self::Silent };
        if super::kept_databases::refused(out.last_line()) {
            Self::Refused
        } else if out.lines.iter().any(|line| line.contains(agent::DATABASE_LEFT)) {
            Self::Made
        } else if out.disconnected || out.timed_out {
            Self::Silent
        } else {
            Self::Unfinished
        }
    }

    fn reserves_name(self) -> bool {
        matches!(self, Self::Made | Self::Silent)
    }
}

/// Returns whether the login is certainly closed. One that an app may be using stays open.
async fn clean_up(connection: &Connection, site: &Site, grant: Grant, in_use: bool) -> bool {
    if in_use {
        return false;
    }
    let remembered = if matches!(grant, Grant::Unfinished) {
        Ok(())
    } else {
        db::transaction(async |_| {
            let server_id = super::kept_databases::lock_server(site).await?;
            if grant.reserves_name() {
                super::kept_databases::remember(server_id, site).await
            } else {
                // A retry can reveal that the name reserved after a lost answer belongs to somebody else.
                super::kept_databases::forget_names(server_id, site, &[site.database_name()]).await
            }
        })
        .await
    };
    let revoked = revoke(connection, site.database_identity()).await;
    let closed = revoked.is_ok();
    for error in [remembered, revoked].into_iter().filter_map(Result::err) {
        tracing::warn!(site_id = site.id, %error, "could not clean up after a failed database setup");
    }
    closed
}

pub(super) fn probe(kind: DatabaseKind, address: IpAddr) -> RemoteCommand {
    let port = kind.port();
    RemoteCommand {
        key: "database.probe".into(),
        display: format!("Check {} reachability", kind.name()),
        script: format!(
            "exec /usr/bin/timeout 5 /usr/bin/python3 -c 'import socket; socket.create_connection((\"{address}\",{port}), 3).close()'"
        ),
        stdin: None,
        timeout: Duration::from_secs(12),
    }
}

/// Closes the access of a site, and keeps its database.
pub async fn revoke(connection: &Connection, site: agent::DatabaseIdentity) -> laravel::Result<()> {
    let command = RemoteDatabase::Revoke {
        site,
        drop_database: false,
        copies: None,
    };
    commands::require(connection, &command.command()?).await?;
    Ok(())
}

/// Deletes the database of a site with these copies. The server refuses while there is another one. Returns the
/// names that it deleted, for PostgreSQL.
pub async fn delete(
    connection: &Connection,
    site: agent::DatabaseIdentity,
    copies: Vec<AgreedCopy>,
) -> laravel::Result<Vec<String>> {
    let command = RemoteDatabase::Revoke {
        site,
        drop_database: true,
        copies: Some(copies),
    };
    let answer = commands::require(connection, &command.command()?).await?;
    Ok(RemovedDatabases::parse(&answer.lines).unwrap_or_default().databases)
}

pub(super) async fn lock_placement(site: &Site) -> laravel::Result<Site> {
    Site::query()
        .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
        .lock_for_update()
        .first_or_fail()
        .await
}

pub(super) async fn begin_revoke(site: &mut Site) -> laravel::Result<Server> {
    if site.removing() || site.revoking_database() || site.database_network.is_none() {
        invalid!(key => "Finish database setup before changing DATABASE_URL.");
    }
    let server = host(site).await?;
    update!(site {
        database_revoking_at: laravel::now()
    })
    .await?;
    Box::pin(super::site_keys::placement_changed(site)).await?;
    Ok(server)
}

pub(super) async fn finish_revoke(site: &Site, succeeded: bool) -> laravel::Result<Site> {
    let server_id = super::kept_databases::lock_server(site).await?;
    let mut latest = Site::query()
        .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
        .filter(Site::database_revoking_at.eq(site.database_revoking_at.ok_or_else(|| laravel::abort(409))?))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if succeeded {
        end_placement(server_id, &mut latest, &[]).await?;
    } else {
        cancel_revoke(&mut latest).await?;
    }
    Ok(latest)
}

/// The server closed the login. The database is only kept there now.
async fn end_placement(server_id: u64, site: &mut Site, missing: &[String]) -> laravel::Result<()> {
    site.databases().delete().await?;
    super::kept_databases::remember_except(server_id, site, missing).await?;
    // The server dropped them with the grant.
    SiteDatabaseLogin::query()
        .filter(SiteDatabaseLogin::site_id.eq(site.id))
        .delete()
        .await?;
    update!(site {
        database_network: None::<String>,
        database_revoking_at: None::<Timestamp>,
        database_login_open: false,
        database_login_unsure: false,
    })
    .await?;
    Ok(())
}

/// The server closed the login for a removal, and `dropped` the database too. The site can stay after that, when its
/// own server fails, and then its next setup makes both.
pub async fn closed_for_removal(site: &Site, dropped: bool, missing: &[String]) -> laravel::Result<()> {
    db::transaction(async |_| {
        let server_id = super::kept_databases::lock_server(site).await?;
        let mut latest = lock_placement(site).await?;
        if latest.database_login_open {
            // The app has another database, and its next change in the environment ends this placement.
            if dropped {
                latest.databases().delete().await?;
            }
        } else if latest.database_login_unsure {
            end_placement(server_id, &mut latest, missing).await?;
            Box::pin(super::site_keys::placement_changed(&mut latest)).await?;
        } else if !missing.is_empty() {
            // A previous attempt already closed the login and reserved these names.
            super::kept_databases::forget_names(server_id, &latest, missing).await?;
        }
        if dropped {
            super::kept_databases::forget(server_id, site).await?;
        }
        Ok(())
    })
    .await
}

/// A setup that failed left no login open. One that an earlier setup had saved is gone too, so the next one makes it.
async fn login_closed(site: &mut Site) -> laravel::Result<()> {
    *site = db::transaction(async |_| {
        let server_id = super::kept_databases::lock_server(site).await?;
        let mut latest = lock_placement(site).await?;
        if latest.database_network.is_some() {
            end_placement(server_id, &mut latest, &[]).await?;
            Box::pin(super::site_keys::placement_changed(&mut latest)).await?;
        } else {
            update!(latest {
                database_login_unsure: false
            })
            .await?;
        }
        Ok(latest)
    })
    .await?;
    Ok(())
}

pub(super) async fn cancel_revoke(site: &mut Site) -> laravel::Result<()> {
    update!(site {
        database_revoking_at: None::<Timestamp>
    })
    .await?;
    // A sync may already have disabled the tunnel. Restore it with a newer version.
    Box::pin(super::site_keys::placement_changed(site)).await
}

pub async fn undo_setup(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    let (claimed, server) = db::transaction(async |_| {
        let mut latest = lock_placement(site).await?;
        let server = Box::pin(begin_revoke(&mut latest)).await?;
        update!(latest {
            database_login_unsure: true
        })
        .await?;
        Ok((latest, server))
    })
    .await?;
    let result = async {
        let connection = remote.connect(&server).await?;
        revoke(&connection, claimed.database_identity()).await
    }
    .await;
    *site = db::transaction(async |_| Box::pin(finish_revoke(&claimed, result.is_ok())).await).await?;
    result
}

/// Fetch all sizes in a single SSH round trip without reading table names.
pub async fn sizes(server: &Server) -> laravel::Result<std::collections::HashMap<String, u64>> {
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect_for_poll(server).await?;
    let (sizes, unfinished) = super::database_sizes::ask(&connection, &RemoteDatabase::Sizes {}.command()?).await?;
    if let Some(error) = unfinished {
        tracing::warn!(server_id = server.id, %error, "not every size of a database came");
    }
    Ok(sizes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_lost_grant_reserves_the_name_unless_the_server_refused_it() {
        use sokmo_engine::{FakeResponse, FakeRunner};

        let taken = "A PostgreSQL role already exists for another site.";
        for (exit, said, reserve) in [
            (1, agent::DATABASE_LEFT, true),
            (1, "No firewall", false),
            (255, taken, false),
            (255, "", true),
            (124, "", true),
        ] {
            let runner = FakeRunner::new();
            let command = agent::version();
            runner.on_key(&command.key, FakeResponse::exit(exit).stderr(said));
            let output = commands::capture_data(&runner, &command).await.unwrap();
            assert_eq!(Grant::failed(Some(&output)).reserves_name(), reserve, "{exit}: {said}");
        }
        assert!(Grant::failed(None).reserves_name());
    }

    #[test]
    fn the_managed_url_selects_only_the_ip_of_its_program() {
        const PG: DatabaseKind = DatabaseKind::Postgresql;
        for (host, ip) in [
            ("10.2.4.5", "10.2.4.5"),
            ("203.0.113.9", "203.0.113.9"),
            ("[2001:db8::9]", "2001:db8::9"),
        ] {
            let env = format!(
                "OTHER_URL=postgres://other@10.0.0.1:5432/db\nDATABASE_URL=postgres://shop:secret@{host}:5432/shop?sslmode=require\n"
            );
            let (address, url) = remote_url(&env, PG).unwrap();
            assert_eq!(remote_url(&env, DatabaseKind::Mysql), None);
            assert_eq!(address, ip.parse::<IpAddr>().unwrap());
            let expected = format!(
                "postgres://shop:secret@{host}:5432/shop?sslmode=verify-full&sslrootcert=/home/shop/api/shared/pg-ca.pem"
            );
            assert_eq!(verified_url(PG, &url, "/home/shop/api"), expected);
            assert_eq!(verified_url(PG, &expected, "/home/shop/api"), expected);
            assert_eq!(remote_url(&format!("DATABASE_URL={expected}"), PG).unwrap().0, address);

            // The options that choose the database and the login stay.
            let orders = verified_url(
                PG,
                &url.replace("?sslmode=require", "?dbname=orders&sslmode=require&user=x"),
                "/home/shop/api",
            );
            assert_eq!(orders, expected.replace("?", "?dbname=orders&user=x&"));
            assert_eq!(verified_url(PG, &orders, "/home/shop/api"), orders);

            let mysql = super::url(DatabaseKind::Mysql, "shop", "secret", address);
            assert_eq!(mysql, format!("mysql://shop:secret@{host}:3306/shop"));
            let verified = verified_url(DatabaseKind::Mysql, &mysql, "/home/shop/api");
            assert_eq!(
                verified,
                format!("{mysql}?ssl-mode=verify_identity&ssl-ca=/home/shop/api/shared/database-ca.pem")
            );
            let env = format!("DATABASE_URL=\"{verified}\"");
            assert_eq!(remote_url(&env, DatabaseKind::Mysql).unwrap(), (address, verified));
            assert_eq!(remote_url(&env, PG), None);
        }
        for host in ["example.org:5432", "10.2.4.5:22", "127.0.0.1:5432", "10.2.4.5"] {
            assert_eq!(
                remote_url(&format!("DATABASE_URL=postgres://shop:secret@{host}/shop"), PG),
                None
            );
        }
    }
}
