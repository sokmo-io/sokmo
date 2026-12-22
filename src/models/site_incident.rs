use laravel::auth::{Access, policy};
use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Site, TeamRole, User, team_access};

/// A time a site was in trouble: found by the checks, or opened by a member.
#[model(route_key = "public_id")]
pub struct SiteIncident {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub site_id: u64,
    /// `None` for an automatic incident, which each page titles with the site's public name.
    pub title: Option<String>,
    #[default]
    pub automatic: bool,
    pub started_at: Timestamp,
    /// The last failed check of an automatic incident.
    pub last_failed_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum IncidentState {
    Investigating,
    Identified,
    Monitoring,
    Resolved,
}

#[model(route_key = "public_id")]
pub struct IncidentNote {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub incident_id: u64,
    pub state: IncidentState,
    /// Plain text.
    pub body: String,
    /// For the team only: visitors never see who wrote a note.
    pub author_name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct SiteIncidentPolicy;

#[policy]
impl SiteIncidentPolicy {
    pub async fn update(user: &User, incident: &SiteIncident) -> laravel::Result<Access> {
        let team_id = Site::query()
            .filter(Site::id.eq(incident.site_id))
            .value(Site::team_id)
            .await?;
        match team_id {
            Some(team_id) => team_access(user, team_id, TeamRole::can_deploy).await,
            None => Ok(Access::deny_as_not_found()),
        }
    }
}
