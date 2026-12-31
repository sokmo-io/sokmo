//! What a server carries, for the first look at its page: databases, queue workers, backups, and its last deploy.

use std::collections::HashMap;

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{DeploymentStatus, Server, ServerRole};

/// Which lists a server has a page for: a list without a row has none.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ServerLists {
    /// Sites that run on it.
    pub sites: bool,
    /// Databases that it keeps, also without a site, or a database program beside the PostgreSQL of its setup.
    pub databases: bool,
    /// Databases to back up: those it keeps for others, or those of its own sites, wherever they are.
    pub backups: bool,
}

impl ServerLists {
    pub async fn of(server: &Server) -> laravel::Result<Self> {
        let mut lists = Self::load(server.team_id, Some(server.id)).await?;
        Ok(lists.remove(&server.public_id).unwrap_or_default())
    }

    /// Of every server of the team, by its public ID.
    pub async fn of_team(team_id: u64) -> laravel::Result<HashMap<Uuid, Self>> {
        Self::load(team_id, None).await
    }

    async fn load(team_id: u64, server_id: Option<u64>) -> laravel::Result<HashMap<Uuid, Self>> {
        let team_id = i64::try_from(team_id)?;
        let server_id = server_id.map(i64::try_from).transpose()?;
        let keeps = ServerRole::Database;
        let rows: Vec<(Uuid, bool, bool, bool)> = db::query!(
            "SELECT o.public_id, own.sites > 0,
                own.here > 0 OR hosted.sites > 0 OR EXISTS (SELECT FROM server_databases p WHERE p.server_id = o.id)
                    OR EXISTS (SELECT FROM kept_databases k WHERE k.server_id = o.id)
                    OR EXISTS (SELECT FROM open_database_logins l WHERE l.server_id = o.id),
                CASE WHEN o.role = {keeps} THEN hosted.databases > 0 ELSE own.databases > 0 END
             FROM servers o
             CROSS JOIN LATERAL (
                SELECT count(*) AS sites, count(d.site_id) AS databases,
                    count(d.site_id) FILTER (WHERE s.database_server_id IS NULL) AS here
                FROM sites s LEFT JOIN site_databases d ON d.site_id = s.id AND s.removing_at IS NULL
                WHERE s.server_id = o.id
             ) own
             CROSS JOIN LATERAL (
                SELECT count(*) AS sites, count(d.site_id) AS databases
                FROM sites s LEFT JOIN site_databases d ON d.site_id = s.id AND s.removing_at IS NULL
                WHERE s.database_server_id = o.id AND s.database_network IS NOT NULL
             ) hosted
             WHERE o.team_id = {team_id} AND ({server_id}::bigint IS NULL OR o.id = {server_id})"
        )
        .select_as()
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, sites, databases, backups)| {
                let lists = Self {
                    sites,
                    databases,
                    backups,
                };
                (id, lists)
            })
            .collect())
    }
}

#[derive(Serialize)]
pub struct ServerContents {
    /// Of its sites, or that it keeps for sites of other servers.
    databases: i64,
    /// The programs that those are in, such as `postgresql`.
    database_kinds: Vec<String>,
    /// The other servers: those that keep the databases of its sites, or those whose sites use its databases.
    others: Vec<OtherServer>,
    workers: i64,
    /// Sites whose queue workers stopped by themselves.
    workers_failed: i64,
    /// The only one of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    worker_failed_site: Option<Uuid>,
    /// How many of its databases are backed up on a schedule.
    backed_up: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_backup_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latest_deploy: Option<LatestDeploy>,
    /// In US dollars, as the provider said when Sokmo made the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    price_monthly: Option<String>,
}

#[derive(db::FromRow, Serialize)]
struct OtherServer {
    id: Uuid,
    name: String,
}

#[derive(db::FromRow, Serialize)]
struct LatestDeploy {
    id: Uuid,
    site: String,
    status: DeploymentStatus,
    at: Timestamp,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    build_stopped: bool,
}

#[derive(db::FromRow)]
struct Counts {
    databases: i64,
    #[db(json)]
    database_kinds: Vec<String>,
    workers: i64,
    workers_failed: i64,
    worker_failed_site: Option<Uuid>,
    backed_up: i64,
    last_backup_at: Option<Timestamp>,
    price_monthly: Option<String>,
}

impl ServerContents {
    pub async fn of(server: &Server) -> laravel::Result<Self> {
        let id = i64::try_from(server.id)?;
        let team_id = i64::try_from(server.team_id)?;
        let keeps = server.role == ServerRole::Database;
        let counts = db::query!(
            "WITH mine AS (
                SELECT id, CASE WHEN horizon THEN 1 ELSE workers END AS workers FROM sites
                WHERE team_id = {team_id}
                    AND CASE WHEN {keeps} THEN database_server_id = {id} AND database_network IS NOT NULL ELSE server_id = {id} END
            )
            SELECT
                (SELECT COUNT(*) FROM site_databases WHERE site_id IN (SELECT id FROM mine)) AS databases,
                to_jsonb(ARRAY(SELECT DISTINCT s.database_kind FROM sites s JOIN site_databases d ON d.site_id = s.id
                    WHERE s.id IN (SELECT id FROM mine) ORDER BY 1)) AS database_kinds,
                (SELECT COALESCE(SUM(mine.workers), 0)::bigint FROM mine
                    WHERE EXISTS (SELECT 1 FROM daemons d WHERE d.site_id = mine.id AND d.kind = 'worker')) AS workers,
                (SELECT COUNT(*) FROM daemons WHERE kind = 'worker' AND status = 'failed'
                    AND site_id IN (SELECT id FROM mine)) AS workers_failed,
                (SELECT s.public_id FROM daemons d JOIN sites s ON s.id = d.site_id
                    WHERE d.kind = 'worker' AND d.status = 'failed' AND d.site_id IN (SELECT id FROM mine)
                    ORDER BY d.id LIMIT 1) AS worker_failed_site,
                (SELECT COUNT(*) FROM site_databases d JOIN backup_plans p ON p.site_id = d.site_id
                    WHERE p.next_run_at IS NOT NULL AND d.site_id IN (SELECT id FROM mine)) AS backed_up,
                (SELECT MAX(good.started_at) FROM mine CROSS JOIN LATERAL (
                    SELECT started_at FROM backups WHERE site_id = mine.id AND kind = 'database' AND status = 'succeeded'
                    ORDER BY started_at DESC, id DESC LIMIT 1
                ) AS good) AS last_backup_at,
                (SELECT price_monthly FROM droplets WHERE server_id = {id} AND droplet_id IS NOT NULL
                    ORDER BY id DESC LIMIT 1) AS price_monthly"
        )
        .select_as::<Counts>()
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| laravel::abort(500))?;
        let others = db::query!(
            "SELECT DISTINCT o.public_id AS id, o.name
            FROM sites s JOIN servers o ON o.id = CASE WHEN {keeps} THEN s.server_id ELSE s.database_server_id END
            WHERE s.team_id = {team_id} AND s.database_network IS NOT NULL AND o.id <> {id}
                AND CASE WHEN {keeps} THEN s.database_server_id ELSE s.server_id END = {id}
            ORDER BY o.name"
        )
        .select_as()
        .await?;
        let latest_deploy = db::query!(
            "SELECT d.public_id AS id, s.name AS site, d.status, d.build_stopped,
                COALESCE(d.finished_at, d.started_at, d.created_at) AS at
            FROM sites s CROSS JOIN LATERAL (
                SELECT * FROM deployments WHERE site_id = s.id ORDER BY created_at DESC, id DESC LIMIT 1
            ) AS d
            WHERE s.team_id = {team_id} AND s.server_id = {id}
            ORDER BY d.id DESC LIMIT 1"
        )
        .select_as()
        .await?
        .into_iter()
        .next();
        Ok(Self {
            databases: counts.databases,
            database_kinds: counts.database_kinds,
            others,
            workers: counts.workers,
            workers_failed: counts.workers_failed,
            worker_failed_site: counts.worker_failed_site.filter(|_| counts.workers_failed == 1),
            backed_up: counts.backed_up,
            last_backup_at: counts.last_backup_at,
            latest_deploy,
            price_monthly: counts.price_monthly,
        })
    }
}
