use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db::Builder;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{BuildCommands, Release, Site, Team, TeamRole, User, team_access};

#[model(route_key = "public_id")]
pub struct Deployment {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns, so URLs do not reveal or walk row IDs.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub site_id: u64,
    pub release_id: u64,
    /// The release the site served before; a failed deploy rolls back to it...
    pub previous_release_id: Option<u64>,
    pub trigger: Trigger,
    /// The GitHub build that started it, unique per site; empty for a manual or MCP deploy.
    pub github_run_id: Option<u64>,
    pub github_run_attempt: Option<u64>,
    pub actor: String,
    #[default]
    pub status: DeploymentStatus,
    pub release_check_started_at: Option<Timestamp>,
    pub cause: Option<String>,
    pub findings: Option<laravel::db::Json<Vec<sokmo_engine::Finding>>>,
    pub restored_healthy: Option<bool>,
    /// A person stopped its build. Its status is `failed`, and nothing went wrong.
    #[default]
    pub build_stopped: bool,
    /// Those of the site when it was queued. A change after that is for the next one. They stay, because the log
    /// hides their lines.
    #[serde(skip)]
    pub build_commands: Option<Encrypted<BuildCommands>>,
    /// The run that took it from the queue.
    pub claim_id: Option<Uuid>,
    pub claimed_at: Option<Timestamp>,
    /// With the build on its server, if it had one.
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    /// When the Diary and the team's channels got how it ended.
    pub told_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub site: BelongsTo<Site>,
    #[belongs_to]
    pub release: BelongsTo<Release>,
    #[belongs_to]
    pub previous_release: BelongsTo<Option<Release>>,
    #[has_many]
    pub steps: HasMany<DeploymentStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Push,
    Manual,
    Mcp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    RolledBack,
}

impl Deployment {
    /// It did not go live, and somebody has to look at why.
    pub fn went_wrong(&self) -> bool {
        matches!(self.status, DeploymentStatus::Failed | DeploymentStatus::RolledBack) && !self.build_stopped
    }

    /// The team's deploys, or those of the sites in one project.
    pub fn in_project(team_id: u64, project_id: Option<u64>) -> Builder<Self> {
        let deployments = Self::query().filter(Self::team_id.eq(team_id));
        match project_id {
            Some(_) => {
                deployments.filter(Self::site_id.is_in(Site::in_project(team_id, project_id).select_column(Site::id)))
            }
            None => deployments,
        }
    }

    /// Wall time from start to finish, once both are known...
    pub fn duration_ms(&self) -> Option<i64> {
        let (started_at, finished_at) = (self.started_at?, self.finished_at?);

        Some(finished_at.duration_since(started_at).as_millis() as i64)
    }
}

#[model]
pub struct DeploymentStep {
    pub id: u64,
    pub deployment_id: u64,
    pub position: i16,
    pub key: String,
    pub label: String,
    pub command: String,
    #[default]
    pub status: StepStatus,
    #[default]
    pub output: String,
    pub duration_ms: Option<i32>,
    /// When the step began running; `None` for pending and skipped steps, and for steps recorded
    /// before the column existed.
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub deployment: BelongsTo<Deployment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    Ok,
    Failed,
    Skipped,
}

pub struct DeploymentPolicy;

#[policy]
impl DeploymentPolicy {
    pub async fn view(user: &User, deployment: &Deployment) -> laravel::Result<Access> {
        team_access(user, deployment.team_id, TeamRole::can_view).await
    }

    pub async fn deploy(user: &User, deployment: &Deployment) -> laravel::Result<Access> {
        team_access(user, deployment.team_id, TeamRole::can_deploy).await
    }
}

#[factory(Deployment)]
pub struct DeploymentFactory;

impl DeploymentFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Deployment> {
        create!(Deployment {
            team: Team::factory(),
            site: Site::factory(),
            release: Release::factory(),
            trigger: Trigger::Manual,
            actor: fake.name(),
        })
    }
}
