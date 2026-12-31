//! The overall state of the team's fleet, shown in the header and on the overview.

use laravel::db;
use laravel::prelude::*;
use serde::Serialize;

use crate::actions::health::Unchecked;
use crate::models::{Deployment, DeploymentStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Overall {
    /// Every site is up and nothing is moving...
    Ok,
    /// A deploy is queued or running...
    Deploying,
    /// A site is down or a server failed to provision...
    Failing,
    /// A failed deploy was rolled back in the last 30 minutes...
    Recovered,
    /// Nobody knows how a site is: its checks stopped...
    Unchecked,
}

/// The team's sites by state and its servers that need a look. Each site is counted once:
/// `down` wins over `deploying`, and a site with a queued or running deploy counts as
/// `deploying` whatever its status says, so the counts agree with [`Overall`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FleetCounts {
    pub sites_up: u64,
    pub sites_down: u64,
    pub sites_deploying: u64,
    pub sites_waiting: u64,
    /// Up at the last check, which is too long ago. Or only a newer panel knows its status.
    pub sites_unchecked: u64,
    pub servers_total: u64,
    pub servers_waiting: u64,
    pub servers_failed: u64,
    pub servers_provisioning: u64,
    /// Ready, but the last checks could not reach them.
    pub servers_unreachable: u64,
}

#[derive(db::FromRow)]
struct StateCount {
    state: String,
    total: i64,
}

#[derive(db::FromRow)]
struct ServerCounts {
    total: i64,
    waiting: i64,
    failed: i64,
    provisioning: i64,
    unreachable: i64,
}

impl FleetCounts {
    #[laravel::once]
    pub async fn for_team(team_id: u64) -> laravel::Result<FleetCounts> {
        Self::counts(team_id, None).await
    }

    /// One project's sites and the servers it uses, or the whole team.
    pub async fn for_project(team_id: u64, project_id: Option<u64>) -> laravel::Result<FleetCounts> {
        match project_id {
            None => Self::for_team(team_id).await,
            project => Self::counts(team_id, project).await,
        }
    }

    async fn counts(team_id: u64, project_id: Option<u64>) -> laravel::Result<FleetCounts> {
        let project = project_id.map(i64::try_from).transpose()?;
        let unchecked = Unchecked::of_team(team_id).await?.ids();
        let team_id = i64::try_from(team_id)?;
        let sites: Vec<StateCount> = db::query!(
            "SELECT CASE
                    WHEN status = 'down' THEN 'down'
                    WHEN status = 'deploying' OR EXISTS (
                        SELECT 1 FROM deployments
                        WHERE deployments.site_id = sites.id AND deployments.status NOT IN ('succeeded', 'failed', 'rolled_back')
                            AND (deployments.finished_at IS NULL OR deployments.status IN ('queued', 'running'))
                    ) THEN 'deploying'
                    WHEN status = 'up' AND id = ANY({unchecked}::bigint[]) THEN 'unchecked'
                    ELSE status
                END AS state,
                COUNT(*) AS total
            FROM sites
            WHERE team_id = {team_id} AND ({project}::bigint IS NULL OR project_id = {project})
            GROUP BY 1"
        )
        .select_as()
        .await?;
        let servers: Option<ServerCounts> = db::query!(
            "SELECT COUNT(*) AS total,
                COUNT(*) FILTER (WHERE status = 'waiting') AS waiting,
                COUNT(*) FILTER (WHERE status = 'failed') AS failed,
                COUNT(*) FILTER (WHERE status = 'provisioning') AS provisioning,
                COUNT(*) FILTER (
                    WHERE status = 'ready' AND metrics_failed_at IS NOT NULL AND metrics_failures >= 2
                ) AS unreachable
            FROM (
                SELECT metrics_failed_at, metrics_failures,
                    CASE WHEN role IN ('app', 'app_database', 'database') AND web_server IN ('caddy', 'nginx')
                        THEN status END AS status
                FROM servers
                WHERE team_id = {team_id} AND ({project}::bigint IS NULL OR project_id = {project}
                    OR id IN (SELECT server_id FROM sites WHERE project_id = {project}))
            ) AS fleet"
        )
        .select_one_as()
        .await?;

        let mut counts = Self::default();
        for row in sites {
            let total = u64::try_from(row.total).unwrap_or_default();
            match row.state.as_str() {
                "up" => counts.sites_up = total,
                "down" => counts.sites_down = total,
                "deploying" => counts.sites_deploying = total,
                "waiting" => counts.sites_waiting = total,
                // Nobody checks a site with an unknown status.
                _ => counts.sites_unchecked += total,
            }
        }
        if let Some(servers) = servers {
            let count = |total: i64| u64::try_from(total).unwrap_or_default();
            counts.servers_total = count(servers.total);
            counts.servers_waiting = count(servers.waiting);
            counts.servers_failed = count(servers.failed);
            counts.servers_provisioning = count(servers.provisioning);
            counts.servers_unreachable = count(servers.unreachable);
        }

        Ok(counts)
    }

    /// The headline state these counts give. Only `recovered` needs another query.
    pub async fn overall(&self, team_id: u64) -> laravel::Result<Overall> {
        self.overall_for(Deployment::query().filter(Deployment::team_id.eq(team_id)))
            .await
    }

    pub async fn overall_for(&self, deployments: db::Builder<Deployment>) -> laravel::Result<Overall> {
        if self.sites_down > 0 || self.servers_failed > 0 {
            return Ok(Overall::Failing);
        }
        if self.sites_deploying > 0 {
            return Ok(Overall::Deploying);
        }
        if self.sites_unchecked > 0 {
            return Ok(Overall::Unchecked);
        }

        // The last one, and not whether there is one: that would read every deploy of a team that has none.
        let last_rolled_back = deployments
            .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
            .order_by(Deployment::created_at.desc())
            .order_by(Deployment::id.desc())
            .first()
            .await?;
        let recently_rolled_back = last_rolled_back
            .and_then(|deployment| deployment.finished_at)
            .is_some_and(|at| at >= laravel::now().minus(30.minutes()).timestamp());

        Ok(if recently_rolled_back {
            Overall::Recovered
        } else {
            Overall::Ok
        })
    }
}
