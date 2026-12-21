use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use laravel::db;
use laravel::model::{create, update};
use sokmo_engine::{
    RemoteCommand,
    agent::{self, RemoteDatabase},
};

use crate::models::{Server, ServerRole, ServerStatus, Site, SiteDatabase};
use crate::services::{
    commands,
    remote::{Connection, Remote},
};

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
        // Setup is an explicit action, so update now instead of waiting for the hourly retry.
        update!(server {
            agent_update_tried_at: None
        })
        .await?;
        let version = super::agent_updates::keep_current(&db, &mut server).await?;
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
        super::environments::set_database_url(site, &url).await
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

pub async fn undo_setup(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    let server = host(site).await?;
    let connection = remote.connect(&server).await?;
    db::transaction(async |_| {
        site.databases().delete().await?;
        update!(site {
            database_network: None::<String>
        })
        .await?;
        revoke(&connection, site, false).await
    })
    .await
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
