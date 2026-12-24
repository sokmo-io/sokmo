//! How the backups of each site are doing, for every page and check that asks.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::backup_plans::MISSING_AFTER_DAYS;
use crate::models::{BackupEvery, BackupStatus, Server, ServerRole};

/// How a site's backups are doing, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// They fail, or there is no good one for two days.
    Problem,
    /// Nothing is planned.
    Unplanned,
    /// The first one is still to come.
    Pending,
    Good,
}

/// Whose sites to look at.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    Team(u64),
    Project(u64),
    /// Its sites. Of a server that only keeps databases: the sites that these belong to.
    Server(&'a Server),
    Site(u64),
}

/// A server that Sokmo still reaches as root.
#[derive(Clone, Debug, Serialize)]
pub struct OldServer {
    pub id: Uuid,
    pub name: String,
    /// The switch to the agent is on its way.
    pub switching: bool,
}

impl OldServer {
    /// `server` holds the database, and may keep its sites from having backups.
    pub fn from_server(server: &Server) -> Option<Self> {
        (!server.on_agent()).then(|| Self {
            id: server.public_id,
            switching: server.switching_agent,
            name: server.name.clone(),
        })
    }
}

/// One site and its backups.
#[derive(Serialize)]
pub struct SiteCoverage {
    pub id: Uuid,
    pub name: String,
    pub domain: String,
    pub server_id: Uuid,
    pub server: String,
    pub project_id: Uuid,
    pub project: String,
    pub state: Coverage,
    pub every: BackupEvery,
    pub keep_days: Option<i16>,
    pub storage: Option<Uuid>,
    pub next_run_at: Option<Timestamp>,
    pub last_good_at: Option<Timestamp>,
    /// The size of the last good one.
    pub bytes: Option<i64>,
    pub active: Option<BackupStatus>,
    /// The database's server, when it is not on the Sokmo agent: then no backup can run.
    pub needs_agent: Option<OldServer>,
    /// Why the last one failed, while there is a problem.
    pub reason: Option<String>,
    /// Why the last restore test failed, until one passes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_failed: Option<String>,
    /// One letter for each of the last nights, only on the Backups page.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nights: String,
    /// The place of a night and of its reason in the page's list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub night_reasons: Vec<(usize, usize)>,
    #[serde(skip)]
    pub time_zone: Option<String>,
    #[serde(skip)]
    pub turned_on_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct CoverageRow {
    id: Uuid,
    name: String,
    domain: String,
    server_id: Uuid,
    server: String,
    project_id: Uuid,
    project: String,
    every: Option<BackupEvery>,
    keep_days: Option<i16>,
    storage: Option<Uuid>,
    next_run_at: Option<Timestamp>,
    time_zone: Option<String>,
    turned_on_at: Option<Timestamp>,
    failing_since: Option<Timestamp>,
    last_good_at: Option<Timestamp>,
    bytes: Option<i64>,
    active: Option<BackupStatus>,
    old_server_id: Option<Uuid>,
    old_server: Option<String>,
    old_server_switching: bool,
    reason: Option<String>,
    test_failed: Option<String>,
}

impl SiteCoverage {
    /// The sites that have a database which Sokmo can back up.
    pub async fn load(of: Of<'_>) -> laravel::Result<Vec<Self>> {
        let (mut team, mut project, mut site) = (None, None, None);
        let (mut server, mut keeper) = (None, None);
        match of {
            Of::Team(id) => team = Some(i64::try_from(id)?),
            Of::Project(id) => project = Some(i64::try_from(id)?),
            Of::Server(of) if of.role == ServerRole::Database => keeper = Some(i64::try_from(of.id)?),
            Of::Server(of) => server = Some(i64::try_from(of.id)?),
            Of::Site(id) => site = Some(i64::try_from(id)?),
        }
        let agent = sokmo_engine::agent::USER;
        // Sokmo does not back up MariaDB, so there is nothing to plan for it.
        let not_backed_up = DatabaseKind::Mariadb.key();
        let rows: Vec<CoverageRow> = db::query!(
            "SELECT sites.public_id AS id, sites.name, sites.domain, servers.public_id AS server_id,
                servers.name AS server,
                projects.public_id AS project_id, projects.name AS project, plans.every, plans.keep_days, storage.public_id AS storage, plans.next_run_at,
                plans.time_zone, plans.turned_on_at, plans.failing_since, good.finished_at AS last_good_at, good.bytes,
                active.status AS active, old.public_id AS old_server_id, old.name AS old_server,
                COALESCE(old.switching_agent, false) AS old_server_switching,
                CASE WHEN plans.failing_since IS NOT NULL THEN (
                    SELECT error FROM backups WHERE site_id = sites.id AND status = 'failed' ORDER BY id DESC LIMIT 1
                ) END AS reason,
                CASE WHEN plans.test_failing_since IS NOT NULL AND plans.every <> 'off' THEN (
                    SELECT error FROM backup_restores WHERE site_id = sites.id AND purpose <> 'keep' AND status = 'failed'
                    ORDER BY id DESC LIMIT 1
                ) END AS test_failed
             FROM sites
             JOIN servers ON servers.id = sites.server_id
             JOIN projects ON projects.id = sites.project_id
             LEFT JOIN servers old ON old.id = COALESCE(sites.database_server_id, sites.server_id) AND old.ssh_user <> {agent}
             LEFT JOIN backup_plans plans ON plans.site_id = sites.id
             LEFT JOIN storage_connections storage ON storage.id = plans.storage_connection_id
             LEFT JOIN backups active ON active.site_id = sites.id AND active.status IN ('queued', 'running')
             LEFT JOIN LATERAL (
                SELECT finished_at, bytes FROM backups WHERE site_id = sites.id AND status = 'succeeded'
                ORDER BY finished_at DESC, id DESC LIMIT 1
             ) good ON true
             WHERE sites.removing_at IS NULL AND (sites.team_id = {team} OR sites.project_id = {project} OR sites.id = {site}
                    OR sites.server_id = {server} OR (sites.database_server_id = {keeper} AND sites.database_network IS NOT NULL))
                AND EXISTS (SELECT 1 FROM site_databases WHERE site_databases.site_id = sites.id)
                AND sites.database_kind <> {not_backed_up}
             ORDER BY sites.name, sites.id"
        )
        .select_as()
        .await?;
        Ok(rows.into_iter().map(Self::from).collect())
    }
}

impl From<CoverageRow> for SiteCoverage {
    fn from(row: CoverageRow) -> Self {
        let every = row.every.unwrap_or(BackupEvery::Off);
        Self {
            state: Coverage::of(every, row.failing_since, row.turned_on_at, row.last_good_at),
            id: row.id,
            name: row.name,
            domain: row.domain,
            server_id: row.server_id,
            server: row.server,
            project_id: row.project_id,
            project: row.project,
            every,
            keep_days: row.keep_days,
            storage: row.storage,
            next_run_at: row.next_run_at,
            last_good_at: row.last_good_at,
            bytes: row.bytes,
            needs_agent: row.old_server_id.zip(row.old_server).map(|(id, name)| OldServer {
                id,
                name,
                switching: row.old_server_switching,
            }),
            active: row.active,
            reason: row.reason,
            test_failed: row.test_failed,
            nights: String::new(),
            night_reasons: Vec::new(),
            time_zone: row.time_zone,
            turned_on_at: row.turned_on_at,
        }
    }
}

impl Coverage {
    /// The same rule as the "No good backup" alert.
    pub fn of(
        every: BackupEvery,
        failing_since: Option<Timestamp>,
        turned_on_at: Option<Timestamp>,
        last_good_at: Option<Timestamp>,
    ) -> Self {
        let long_ago = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
        if every == BackupEvery::Off {
            Self::Unplanned
        } else if failing_since.is_some() || last_good_at.max(turned_on_at).is_none_or(|at| at <= long_ago) {
            Self::Problem
        } else if last_good_at.is_none() {
            Self::Pending
        } else {
            Self::Good
        }
    }
}
