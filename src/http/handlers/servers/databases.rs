//! The databases of a server: those that sites use, and those that stayed without one.

use std::collections::{HashMap, HashSet};

use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use super::tabs::{Open, ServerTab};
use crate::http::resources::{MetricsSnapshot, response_ms, show_unchecked};
use crate::http::server_programs::ServerPrograms;
use crate::models::{
    KeptDatabase, OpenDatabaseLogin, Server, ServerDatabase, ServerRole, SetupStatus, Site, SiteStatus,
};

/// A database that a site uses.
#[derive(Serialize)]
struct DatabaseRow {
    name: String,
    site_id: Uuid,
    site_name: String,
    kind: DatabaseKind,
    status: SiteStatus,
    response_ms: Option<i32>,
    app_server: String,
    app_server_id: Uuid,
    /// `private` or `public`. `null` on the server of the site.
    network: Option<String>,
}

/// A database that stayed when its site was removed.
#[derive(Serialize)]
struct KeptDatabaseRow {
    name: String,
    kind: String,
    domain: String,
    kept_at: Timestamp,
    confirmed: bool,
}

/// The login of a removed site that the server did not say is closed.
#[derive(Serialize)]
struct OpenLoginRow {
    name: String,
    domain: String,
}

/// `added` and `latest` are the second database program and the newest measurement of the server.
pub(super) async fn props(
    server: &Server,
    open: Open,
    added: Option<ServerDatabase>,
    latest: Option<&MetricsSnapshot>,
    can_manage: bool,
) -> laravel::Result<Props> {
    let keeps = server.role == ServerRole::Database;
    let counts = keeps && (open.shows(ServerTab::Overview) || open.shows(ServerTab::Settings));
    let databases = if counts || open.shows(ServerTab::Databases) {
        used_by_sites(server).await?
    } else {
        Vec::new()
    };
    let names: HashSet<String> = databases.iter().map(|database| database.name.clone()).collect();
    let mut found = props! { databases };
    // Only a server that keeps databases for others can say how large they are.
    if keeps && !names.is_empty() {
        let host = server.clone();
        found.insert(
            "database_sizes",
            inertia::optional(async move || sizes(&host, &names).await),
        );
    }
    if open.shows(ServerTab::Databases) {
        let kept = kept(server.id).await?;
        if !kept.is_empty() {
            found.insert("kept_databases", kept);
        }
        let logins = open_logins(server.id).await?;
        if !logins.is_empty() {
            found.insert("open_logins", logins);
        }
    }
    if open.is(ServerTab::Databases) {
        let programs = Box::pin(ServerPrograms::of(server, added, latest, can_manage)).await?;
        found.insert("database_programs", programs);
    }
    Ok(found)
}

async fn used_by_sites(server: &Server) -> laravel::Result<Vec<DatabaseRow>> {
    let here = if server.role == ServerRole::Database {
        server.hosted_databases()
    } else {
        Site::query()
            .filter(Site::server_id.eq(server.id) & Site::database_server_id.is_null() & Site::databases.exists())
    };
    let mut hosted = here
        .filter(Site::team_id.eq(server.team_id))
        .with(Site::server)
        .order_by(Site::name)
        .get()
        .await?;
    Site::load_latest_check(&mut hosted).await?;
    show_unchecked(&mut hosted).await?;
    Ok(hosted
        .into_iter()
        .map(|site| DatabaseRow {
            name: site.database_name(),
            kind: site.database_program(),
            response_ms: response_ms(&site),
            site_id: site.public_id,
            app_server: site.server.name.clone(),
            app_server_id: site.server.public_id,
            site_name: site.name,
            status: site.status,
            network: site.database_network,
        })
        .collect())
}

async fn kept(server_id: u64) -> laravel::Result<Vec<KeptDatabaseRow>> {
    // A setup that failed can leave one, and its site is still there to use it.
    let unfinished: HashSet<_> = Site::query()
        .filter(Site::database_server_id.eq(server_id) & Site::setup_status.ne(SetupStatus::Ok))
        .get()
        .await?
        .iter()
        .map(Site::database_name)
        .collect();
    let kept = KeptDatabase::query()
        .filter(KeptDatabase::server_id.eq(server_id))
        .order_by(KeptDatabase::id.desc())
        .get()
        .await?;
    Ok(kept
        .into_iter()
        .filter(|kept| !unfinished.contains(&kept.name))
        .map(|kept| KeptDatabaseRow {
            name: kept.name,
            kind: kept.kind,
            domain: kept.domain,
            kept_at: kept.created_at,
            confirmed: kept.confirmed,
        })
        .collect())
}

async fn open_logins(server_id: u64) -> laravel::Result<Vec<OpenLoginRow>> {
    let open = OpenDatabaseLogin::query()
        .filter(OpenDatabaseLogin::server_id.eq(server_id))
        .order_by(OpenDatabaseLogin::id.desc())
        .get()
        .await?;
    Ok(open
        .into_iter()
        .map(|login| OpenLoginRow {
            name: login.database.name.clone(),
            domain: login.domain,
        })
        .collect())
}

/// The server answers this itself. What it said is remembered for the lists.
async fn sizes(host: &Server, names: &HashSet<String>) -> HashMap<String, u64> {
    let mut sizes = crate::actions::databases::sizes(host).await.unwrap_or_default();
    sizes.retain(|name, _| names.contains(name));
    if let Err(error) = crate::actions::database_sizes::keep(host, &sizes).await {
        tracing::warn!(server_id = host.id, %error, "could not remember the sizes of the databases");
    }
    sizes
}
