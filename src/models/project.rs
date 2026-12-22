use laravel::auth::{Access, policy};
use laravel::db::Builder;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Team, TeamRole, User, team_access};

#[model(route_key = "public_id")]
pub struct Project {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
}

impl Project {
    pub fn for_team(team_id: u64) -> Builder<Self> {
        Self::query().filter(Self::team_id.eq(team_id))
    }

    pub async fn resolve(team_id: u64, id: Option<Uuid>) -> laravel::Result<Self> {
        let projects = Self::for_team(team_id);
        match id {
            Some(id) => projects.filter(Self::public_id.eq(id)).first_or_fail().await,
            None => projects.order_by(Self::id).first_or_fail().await,
        }
    }

    /// The project a page is filtered by. An unknown ID, or one of another team, is no filter.
    pub async fn chosen(team_id: u64, id: Option<Uuid>) -> laravel::Result<Option<Self>> {
        match id {
            Some(id) => Self::for_team(team_id).filter(Self::public_id.eq(id)).first().await,
            None => Ok(None),
        }
    }
}

pub struct ProjectPolicy;

#[policy]
impl ProjectPolicy {
    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn view(user: &User, project: &Project) -> laravel::Result<Access> {
        team_access(user, project.team_id, TeamRole::can_view).await
    }

    pub async fn manage(user: &User, project: &Project) -> laravel::Result<Access> {
        team_access(user, project.team_id, TeamRole::can_manage).await
    }
}
