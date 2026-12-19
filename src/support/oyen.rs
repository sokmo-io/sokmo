//! Oyen, the cat who guards the servers, shows how the whole team's fleet is doing.

use laravel::prelude::*;
use serde::Serialize;

use crate::models::{Deployment, DeploymentStatus, Server, ServerStatus, Site, SiteStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    /// Every site is up and nothing is moving...
    Sleepy,
    /// A deploy is queued or running...
    Focused,
    /// A site is down or a server failed to provision...
    Shocked,
    /// A failed deploy was rolled back in the last 30 minutes...
    Smug,
}

impl Mood {
    pub async fn for_team(team_id: u64) -> laravel::Result<Mood> {
        let site_down = Site::query()
            .filter(Site::team_id.eq(team_id) & Site::status.eq(SiteStatus::Down))
            .exists()
            .await?;
        let server_failed = Server::query()
            .filter(Server::team_id.eq(team_id) & Server::status.eq(ServerStatus::Failed))
            .exists()
            .await?;

        if site_down || server_failed {
            return Ok(Mood::Shocked);
        }

        let deploying = Deployment::query()
            .filter(Deployment::team_id.eq(team_id))
            .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
            .exists()
            .await?;

        if deploying {
            return Ok(Mood::Focused);
        }

        let recently_rolled_back = Deployment::query()
            .filter(Deployment::team_id.eq(team_id) & Deployment::status.eq(DeploymentStatus::RolledBack))
            .filter(Deployment::finished_at.ge(laravel::now().minus(30.minutes()).timestamp()))
            .exists()
            .await?;

        Ok(if recently_rolled_back { Mood::Smug } else { Mood::Sleepy })
    }
}
