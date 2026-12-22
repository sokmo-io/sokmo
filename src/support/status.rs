//! The overall state of the team's fleet, shown in the header and on the overview.

use laravel::db;
use laravel::prelude::*;
use serde::Serialize;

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
    pub servers_failed: u64,
    pub servers_provisioning: u64,
}

#[derive(db::FromRow)]
struct StateCount {
    state: String,
    total: i64,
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
        let team_id = i64::try_from(team_id)?;
        let sites: Vec<StateCount> = db::query!(
            "SELECT CASE
                    WHEN status = 'down' THEN 'down'
                    WHEN status = 'deploying' OR EXISTS (
                        SELECT 1 FROM deployments
                        WHERE deployments.site_id = sites.id AND deployments.status IN ('queued', 'running')
                    ) THEN 'deploying'
                    ELSE status
                END AS state,
                COUNT(*) AS total
            FROM sites
            WHERE team_id = {team_id} AND ({project}::bigint IS NULL OR project_id = {project})
            GROUP BY 1"
        )
        .select_as()
        .await?;
        let servers: Vec<StateCount> = db::query!(
            "SELECT status AS state, COUNT(*) AS total FROM servers
            WHERE team_id = {team_id} AND ({project}::bigint IS NULL OR project_id = {project}
                OR id IN (SELECT server_id FROM sites WHERE project_id = {project}))
            GROUP BY status"
        )
        .select_as()
        .await?;

        let mut counts = Self::default();
        for row in sites {
            let total = u64::try_from(row.total).unwrap_or_default();
            match row.state.as_str() {
                "up" => counts.sites_up = total,
                "down" => counts.sites_down = total,
                "deploying" => counts.sites_deploying = total,
                "waiting" => counts.sites_waiting = total,
                _ => {}
            }
        }
        for row in servers {
            let total = u64::try_from(row.total).unwrap_or_default();
            match row.state.as_str() {
                "failed" => counts.servers_failed = total,
                "provisioning" => counts.servers_provisioning = total,
                _ => {}
            }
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

        let recently_rolled_back = deployments
            .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
            .filter(Deployment::finished_at.ge(laravel::now().minus(30.minutes()).timestamp()))
            .exists()
            .await?;

        Ok(if recently_rolled_back {
            Overall::Recovered
        } else {
            Overall::Ok
        })
    }
}
