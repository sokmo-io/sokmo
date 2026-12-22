//! What a server carries, for the first look at its page: databases, queue workers, backups, and its last deploy.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::{Server, ServerRole};

#[derive(Serialize)]
pub struct ServerContents {
    /// Of its sites, or that it keeps for sites of other servers.
    databases: i64,
    /// The other servers: those that keep the databases of its sites, or those whose sites use its databases.
    others: Vec<OtherServer>,
    workers: i64,
    /// Sites whose queue workers stopped by themselves.
    workers_failed: i64,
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
    status: String,
    at: Timestamp,
}

#[derive(db::FromRow)]
struct Counts {
    databases: i64,
    workers: i64,
    workers_failed: i64,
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
                SELECT id, workers FROM sites
                WHERE team_id = {team_id}
                    AND CASE WHEN {keeps} THEN database_server_id = {id} AND database_network IS NOT NULL ELSE server_id = {id} END
            )
            SELECT
                (SELECT COUNT(*) FROM site_databases WHERE site_id IN (SELECT id FROM mine)) AS databases,
                (SELECT COALESCE(SUM(mine.workers), 0)::bigint FROM mine
                    WHERE EXISTS (SELECT 1 FROM daemons d WHERE d.site_id = mine.id AND d.kind = 'worker')) AS workers,
                (SELECT COUNT(*) FROM daemons WHERE kind = 'worker' AND status = 'failed'
                    AND site_id IN (SELECT id FROM mine)) AS workers_failed,
                (SELECT COUNT(*) FROM site_databases d JOIN backup_plans p ON p.site_id = d.site_id
                    WHERE p.next_run_at IS NOT NULL AND d.site_id IN (SELECT id FROM mine)) AS backed_up,
                (SELECT MAX(good.finished_at) FROM mine CROSS JOIN LATERAL (
                    SELECT finished_at FROM backups WHERE site_id = mine.id AND status = 'succeeded'
                    ORDER BY finished_at DESC, id DESC LIMIT 1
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
            "SELECT d.public_id AS id, s.name AS site, d.status, COALESCE(d.finished_at, d.started_at, d.created_at) AS at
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
            others,
            workers: counts.workers,
            workers_failed: counts.workers_failed,
            backed_up: counts.backed_up,
            last_backup_at: counts.last_backup_at,
            latest_deploy,
            price_monthly: counts.price_monthly,
        })
    }
}
