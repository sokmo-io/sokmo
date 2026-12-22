use laravel::auth::{Access, policy};
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Team, TeamRole, User, team_access};

/// A public page with the state of some of the team's sites, at `/status/{slug}`.
#[model(route_key = "public_id")]
pub struct StatusPage {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    /// The title visitors see. The team's own name is never public.
    pub name: String,
    pub slug: String,
    #[default]
    pub published: bool,
    /// Whether search engines may list the page.
    #[default]
    pub indexable: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
}

impl StatusPage {
    /// Nobody guesses 12 random letters and digits.
    pub fn random_slug() -> String {
        laravel::str::random(12).to_lowercase()
    }
}

#[model]
pub struct StatusPageSite {
    pub id: u64,
    pub status_page_id: u64,
    pub site_id: u64,
    pub public_name: String,
    #[default]
    pub show_domain: bool,
    pub position: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct StatusPagePolicy;

#[policy]
impl StatusPagePolicy {
    pub async fn view_any(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_view).await
    }

    pub async fn view(user: &User, page: &StatusPage) -> laravel::Result<Access> {
        team_access(user, page.team_id, TeamRole::can_view).await
    }

    /// Owners and admins decide what the public sees.
    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn update(user: &User, page: &StatusPage) -> laravel::Result<Access> {
        team_access(user, page.team_id, TeamRole::can_manage).await
    }

    pub async fn open_incident(user: &User, page: &StatusPage) -> laravel::Result<Access> {
        team_access(user, page.team_id, TeamRole::can_deploy).await
    }
}
