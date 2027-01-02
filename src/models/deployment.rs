use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db::{self, Builder, Condition};
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{BuildCommands, Release, Runtime, Server, Site, Team, TeamRole, User, team_access};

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
    /// Its release was live already when it was queued. Then it has no previous release to go back to.
    #[default]
    pub was_live: bool,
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
    /// The first good check after a deploy that was [`OUT_OF_REACH`]. An outage after that has another reason.
    pub reached_at: Option<Timestamp>,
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
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    RolledBack,
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}

impl DeploymentStatus {
    /// Waits or runs. An unknown one counts until the deploy has ended.
    pub fn is_active(self, finished_at: Option<Timestamp>) -> bool {
        match self {
            Self::Queued | Self::Running => true,
            Self::Unknown => finished_at.is_none(),
            Self::Succeeded | Self::Failed | Self::RolledBack => false,
        }
    }
}

/// The `cause` of a deploy whose release works and stays live, while visitors do not reach its server.
pub const OUT_OF_REACH: &str = "domain";

impl Deployment {
    /// Those whose server and site this panel knows. Any other waits for the panel that does.
    pub(crate) fn can_begin() -> Builder<Self> {
        Self::query()
            .filter(Self::site_id.is_in(Server::deploy_site_ids()))
            .filter(Self::site_id.is_not_in(Site::unfamiliar_setup().select_column(Site::id)))
    }

    /// [`DeploymentStatus::is_active`] in SQL. The queries that are text say the same. The names stand in it, or
    /// PostgreSQL cannot use the index `deployments_open_index` once it plans the question for any names.
    pub fn active() -> Condition {
        db::raw!(
            "(deployments.status NOT IN ('succeeded', 'failed', 'rolled_back')
                AND (deployments.finished_at IS NULL OR deployments.status IN ('queued', 'running')))"
        )
        .into()
    }

    /// Somebody has to look at why. A release that visitors cannot reach works, and its site is down until they can.
    pub fn went_wrong(&self) -> bool {
        matches!(self.status, DeploymentStatus::Failed | DeploymentStatus::RolledBack)
            && !self.build_stopped
            && !self.out_of_reach()
    }

    /// Its release works and stays live. Only the way of the visitors was broken.
    pub fn out_of_reach(&self) -> bool {
        self.cause.as_deref() == Some(OUT_OF_REACH)
    }

    /// The release that visitors had before it, if Sokmo knew it.
    pub fn release_before(&self) -> Option<&Release> {
        let live = self.was_live.then_some(&*self.release);
        self.previous_release.as_ref().or(live)
    }

    /// Its release worked, whether visitors reached it or not.
    pub fn has_worked(&self) -> bool {
        self.status == DeploymentStatus::Succeeded || self.out_of_reach()
    }

    /// PHP reads the new files at the switch. A compiled program serves the old release until restart.
    fn live_step(runtime: Runtime) -> &'static str {
        if runtime == Runtime::Php {
            sokmo_engine::deploy::keys::SWITCH
        } else {
            sokmo_engine::deploy::keys::RESTART
        }
    }

    pub async fn live_steps(ids: Vec<u64>, runtime: Runtime) -> laravel::Result<Vec<DeploymentStep>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.is_in(ids))
            .filter(DeploymentStep::key.eq(Self::live_step(runtime)))
            .filter(DeploymentStep::finished_at.is_not_null())
            .get()
            .await
    }

    pub fn live_at(&self, runtime: Runtime, steps: &[DeploymentStep]) -> Option<Timestamp> {
        if !self.has_worked() {
            return None;
        }
        steps
            .iter()
            .find(|step| step.deployment_id == self.id && step.key == Self::live_step(runtime))
            .and_then(|step| step.finished_at)
            // A deploy from before the steps were kept has only its end.
            .or(self.finished_at)
    }

    /// The same for a query.
    pub fn worked() -> Condition {
        Self::status.eq(DeploymentStatus::Succeeded) | Self::cause.eq(OUT_OF_REACH)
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
    /// Only a newer panel knows it. It is never saved, and the step has not finished.
    #[serde(other)]
    Unknown,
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
