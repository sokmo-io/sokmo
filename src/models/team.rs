use laravel::auth::{Access, policy};
use laravel::model::{BelongsToMany, Faker, IntoCreate, create, factory, join_row, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::User;

#[model(route_key = "public_id")]
pub struct Team {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns, so URLs do not reveal or walk row IDs.
    #[default]
    pub public_id: Uuid,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to_many]
    pub users: BelongsToMany<User, Membership>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TeamRole {
    Owner,
    Admin,
    Deployer,
    Viewer,
}

impl TeamRole {
    pub const ALL: [Self; 4] = [Self::Owner, Self::Admin, Self::Deployer, Self::Viewer];

    pub fn can_view(self) -> bool {
        true
    }

    pub fn can_deploy(self) -> bool {
        matches!(self, Self::Owner | Self::Admin | Self::Deployer)
    }

    pub fn can_manage(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    /// Whether someone with this role may give `other`, or change or remove a member who has it.
    /// Admins cannot touch owners or admins, themselves included, so nobody raises their own role.
    pub fn can_manage_role(self, other: Self) -> bool {
        match self {
            Self::Owner => true,
            Self::Admin => matches!(other, Self::Deployer | Self::Viewer),
            Self::Deployer | Self::Viewer => false,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Deployer => "deployer",
            Self::Viewer => "viewer",
        }
    }

    /// "an admin", "a viewer".
    pub fn with_article(self) -> String {
        let article = if matches!(self, Self::Owner | Self::Admin) {
            "an"
        } else {
            "a"
        };
        format!("{article} {}", self.as_str())
    }
}

#[join_row(table = "team_user")]
pub struct Membership {
    /// The member's ID in URLs. It is per team, so it says nothing about the person's other teams.
    #[default]
    pub public_id: Uuid,
    pub role: TeamRole,
    /// Written at most every few minutes, see `http::middleware::require_team`.
    pub last_active_at: Option<Timestamp>,
    /// When the person put the first-run checklist away.
    pub first_run_hidden_at: Option<Timestamp>,
    /// When the person closed the hint about projects on the sites page.
    pub projects_hint_hidden_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Team {
    /// Lock any servers and sites first so moves and site creation take locks in the same order.
    pub(crate) async fn lock(id: u64) -> laravel::Result<()> {
        Self::query()
            .filter(Self::id.eq(id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        Ok(())
    }

    /// The team the user is working in. A user who is no longer a member gets a 403...
    pub async fn current(user: &User) -> laravel::Result<Team> {
        match user.teams().joined().find(user.current_team_id).await? {
            Some(membership) => Ok(membership.model),
            None => Err(laravel::abort_with(403, "You are not a member of this team.")),
        }
    }
}

/// Decides a team-scoped ability. Records of other teams answer 404 so their existence stays hidden...
pub async fn team_access(user: &User, team_id: u64, allows: fn(TeamRole) -> bool) -> laravel::Result<Access> {
    if user.current_team_id != team_id {
        return Ok(Access::deny_as_not_found());
    }

    let Some(membership) = user.teams().joined().find(team_id).await? else {
        return Ok(Access::deny_as_not_found());
    };

    if allows(membership.join.role) {
        Ok(Access::allow())
    } else {
        Ok(Access::deny("Your role in this team doesn't allow that."))
    }
}

pub struct TeamPolicy;

#[policy]
impl TeamPolicy {
    /// Any member may work in the team. To everyone else it does not exist.
    pub async fn switch(user: &User, team: &Team) -> laravel::Result<Access> {
        match user.teams().joined().find(team.id).await? {
            Some(_) => Ok(Access::allow()),
            None => Ok(Access::deny_as_not_found()),
        }
    }
}

#[factory(Team)]
pub struct TeamFactory;

impl TeamFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Team> {
        create!(Team { name: fake.company() })
    }
}
