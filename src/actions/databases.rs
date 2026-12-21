use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use laravel::db;
use laravel::model::{create, update};
use laravel::time::Timestamp;
use laravel::validation::invalid;
use sokmo_engine::{
    RemoteCommand,
    agent::{self, RemoteDatabase},
};

use crate::models::{Server, ServerRole, ServerStatus, Site, SiteDatabase};
use crate::services::{
    commands,
    remote::{Connection, Remote},
};

/// Only a managed placement can enable forwarding. User-supplied URLs never select a destination.
pub fn tunnel_address(site: &Site) -> Option<IpAddr> {
    if site.database_revoking_at.is_some() {
        return None;
    }
    match site.database.as_str() {
        "local" => Some(std::net::Ipv4Addr::LOCALHOST.into()),
        "server" if site.database_server_id.is_some() && site.database_network.is_some() => {
            remote_address(site.environment.as_deref()?)
        }
        _ => None,
    }
}

fn remote_address(environment: &str) -> Option<IpAddr> {
    let raw = environment
        .lines()
        .find_map(|line| line.strip_prefix("DATABASE_URL="))?;
    let url = super::environments::unquote(raw);
    let (_, authority) = url.strip_prefix("postgres://")?.split_once('@')?;
    let endpoint = authority.split_once('/')?.0.parse::<SocketAddr>().ok()?;
    (endpoint.port() == 5432 && !endpoint.ip().is_loopback()).then_some(endpoint.ip())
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

pub async fn create(
    remote: &dyn Remote,
    app: &Server,
    connection: &Connection,
    site: &mut Site,
) -> laravel::Result<()> {
    let mut server = host(site).await?;
    if server.status != ServerStatus::Ready || server.switching_agent {
        return Err(laravel::Error::msg("Database server is not ready."));
    }
    let db = remote.connect(&server).await?;
    if server
        .agent_version
        .as_deref()
        .and_then(|v| agent::parse_version(&format!("sokmo-agent {v}")))
        .is_none_or(|v| v < agent::REMOTE_DATABASE_AGENT)
    {
        let version = super::agent_updates::keep_current_now(&db, &mut server).await?;
        if version.is_some_and(|v| v < agent::REMOTE_DATABASE_AGENT) {
            return Err(laravel::Error::msg(format!(
                "{} needs sokmo-agent 0.8.0 or later to host a site's database. Sokmo could not update it; see the server page.",
                server.name
            )));
        }
    }
    let password = laravel::str::random(32);
    let private = app
        .private_ip_address
        .zip(server.private_ip_address)
        .filter(|(a, b)| agent::private_pair(*a, *b));
    let mut candidates =
        private
            .into_iter()
            .map(|(a, b)| (a, b, false))
            .chain([(app.ip_address, server.ip_address, true)]);
    let (address, public) = loop {
        let Some((source, address, public)) = candidates.next() else {
            return Err(laravel::Error::msg(
                "The app server cannot reach PostgreSQL on port 5432.",
            ));
        };
        let grant = RemoteDatabase::Grant {
            site: site.database_identity(),
            password: password.clone(),
            source,
            address,
            public,
        }
        .command()?;
        let result = commands::capture(&*db.runner, &grant).await;
        match result {
            Ok(output) if output.succeeded => {}
            failure => {
                let pending = failure.is_ok_and(|out| out.last_line().contains("Restart PostgreSQL"));
                if pending {
                    update!(server {
                        postgres_restart_pending: true
                    })
                    .await?;
                    return Err(laravel::Error::msg(format!(
                        "Restart PostgreSQL on {} to bind its public address, then retry setup.",
                        server.name
                    )));
                }
                revoke(&db, site, false).await?;
                return Err(laravel::Error::msg(
                    "Could not create the remote database. Check agent 0.8.0, role ownership, TLS and ufw.",
                ));
            }
        }
        let probe = commands::capture(&*connection.runner, &probe(address)).await;
        if probe.is_ok_and(|out| out.succeeded) {
            break (address, public);
        }
        revoke(&db, site, false).await?;
    };
    let name = site.database_name();
    let network = if public { "public" } else { "private" };
    let tls = if public { "?sslmode=require" } else { "" };
    let url = format!(
        "postgres://{name}:{password}@{}/{name}{tls}",
        SocketAddr::new(address, 5432)
    );
    let saved = db::transaction(async |_| {
        create!(SiteDatabase {
            site: &*site,
            name: &name,
            username: &name
        })
        .await?;
        update!(site {
            database_network: Some(network)
        })
        .await?;
        super::environments::set_database_url(site, &url).await?;
        super::site_keys::placement_changed(site).await
    })
    .await;
    if saved.is_err() {
        revoke(&db, site, false).await?;
    }
    saved
}

fn probe(address: IpAddr) -> RemoteCommand {
    RemoteCommand {
        key: "database.probe".into(),
        display: "Check PostgreSQL reachability".into(),
        script: format!(
            "exec /usr/bin/timeout 5 /usr/bin/python3 -c 'import socket; socket.create_connection((\"{address}\",5432), 3).close()'"
        ),
        stdin: None,
        timeout: Duration::from_secs(12),
    }
}

pub async fn revoke(connection: &Connection, site: &Site, drop_database: bool) -> laravel::Result<()> {
    let command = RemoteDatabase::Revoke {
        site: site.database_identity(),
        drop_database,
    }
    .command()?;
    commands::require(connection, &command).await?;
    Ok(())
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
    super::site_keys::placement_changed(site).await?;
    Ok(server)
}

pub(super) async fn finish_revoke(site: &Site, succeeded: bool) -> laravel::Result<Site> {
    let mut latest = Site::query()
        .filter(Site::id.eq(site.id) & Site::team_id.eq(site.team_id))
        .filter(Site::database_revoking_at.eq(site.database_revoking_at.ok_or_else(|| laravel::abort(409))?))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if succeeded {
        latest.databases().delete().await?;
        update!(latest {
            database_network: None::<String>,
            database_revoking_at: None::<Timestamp>
        })
        .await?;
    } else {
        cancel_revoke(&mut latest).await?;
    }
    Ok(latest)
}

pub(super) async fn cancel_revoke(site: &mut Site) -> laravel::Result<()> {
    update!(site {
        database_revoking_at: None::<Timestamp>
    })
    .await?;
    // A sync may already have disabled the tunnel. Restore it with a newer version.
    super::site_keys::placement_changed(site).await
}

pub async fn undo_setup(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    let (claimed, server) = db::transaction(async |_| {
        let mut latest = lock_placement(site).await?;
        let server = begin_revoke(&mut latest).await?;
        Ok((latest, server))
    })
    .await?;
    let result = async {
        let connection = remote.connect(&server).await?;
        revoke(&connection, &claimed, false).await
    }
    .await;
    *site = db::transaction(async |_| finish_revoke(&claimed, result.is_ok()).await).await?;
    result
}

/// Fetch all sizes in a single SSH round trip without reading table names.
pub async fn sizes(server: &Server) -> laravel::Result<std::collections::HashMap<String, u64>> {
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect(server).await?;
    let output = commands::require(&connection, &RemoteDatabase::Sizes {}.command()?).await?;
    Ok(output
        .lines
        .iter()
        .filter_map(|line| {
            let (name, bytes) = line.split_once('|')?;
            Some((name.to_owned(), bytes.parse().ok()?))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_managed_url_selects_only_the_postgres_ip() {
        for (host, ip) in [
            ("10.2.4.5", "10.2.4.5"),
            ("203.0.113.9", "203.0.113.9"),
            ("[2001:db8::9]", "2001:db8::9"),
        ] {
            let env = format!(
                "OTHER_URL=postgres://other@10.0.0.1:5432/db\nDATABASE_URL=postgres://shop:secret@{host}:5432/shop?sslmode=require\n"
            );
            assert_eq!(remote_address(&env), Some(ip.parse().unwrap()));
        }
        for host in ["example.org:5432", "10.2.4.5:22", "127.0.0.1:5432", "10.2.4.5"] {
            assert_eq!(
                remote_address(&format!("DATABASE_URL=postgres://shop:secret@{host}/shop")),
                None
            );
        }
    }
}
