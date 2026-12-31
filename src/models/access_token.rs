use laravel::auth::{Access, policy};
use laravel::db::Builder;
use laravel::model::{BelongsTo, BelongsToMany, create, model, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::{Site, Team, TeamRole, User, team_access};

/// A personal access token for the MCP endpoint. Only the SHA-256 hash is stored...
#[model(route_key = "public_id")]
pub struct AccessToken {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns, so URLs do not reveal or walk row IDs.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub user_id: u64,
    pub name: String,
    pub scope: TokenScope,
    /// Kept apart from `sites`, so a token whose last site is deleted reaches nothing, not every site.
    #[default]
    pub limited_to_sites: bool,
    #[serde(skip)]
    pub token_hash: String,
    pub expires_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to_many]
    pub sites: BelongsToMany<Site>,
}

/// Each scope includes the ones before it: `admin` can do what `deploy` can, and `deploy` what `read` can...
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TokenScope {
    Read = 1,
    Deploy = 2,
    Admin = 3,
    /// A name from a newer panel. It is below every other scope and allows nothing.
    #[serde(other)]
    Unknown = 0,
}

/// What a new token looks like before it is stored: the plain text is shown once and then dropped...
pub struct NewToken {
    pub token: AccessToken,
    pub plain_text: String,
}

impl AccessToken {
    const PREFIX: &str = "sokmo_";

    /// The team's tokens that have not expired.
    pub fn usable(team_id: u64) -> Builder<Self> {
        Self::query()
            .filter(Self::team_id.eq(team_id))
            .filter(Self::expires_at.is_null() | Self::expires_at.gt(laravel::now().timestamp()))
    }

    pub async fn issue(user: &User, name: &str, scope: TokenScope) -> laravel::Result<NewToken> {
        Self::issue_until(user, name, scope, Some(laravel::now().plus(90.days()).timestamp())).await
    }

    pub async fn issue_until(
        user: &User,
        name: &str,
        scope: TokenScope,
        expires_at: Option<Timestamp>,
    ) -> laravel::Result<NewToken> {
        let plain_text = format!("{}{}", Self::PREFIX, laravel::str::random(40));

        let token = create!(AccessToken {
            team_id: user.current_team_id,
            user,
            name,
            scope,
            expires_at,
            token_hash: Self::hash(&plain_text),
        })
        .await?;

        Ok(NewToken { token, plain_text })
    }

    pub async fn limit_to_sites(&mut self, site_ids: &[u64]) -> laravel::Result<()> {
        update!(self { limited_to_sites: true }).await?;
        self.sites().sync(site_ids).await?;
        Ok(())
    }

    /// The sites the token may reach, or `None` for every site of its team.
    pub async fn allowed_sites(&self) -> laravel::Result<Option<Vec<u64>>> {
        if !self.limited_to_sites {
            return Ok(None);
        }
        let sites = self.sites().get().await?;
        Ok(Some(sites.into_iter().map(|site| site.id).collect()))
    }

    pub async fn is_active(&self) -> laravel::Result<bool> {
        if self
            .expires_at
            .is_some_and(|expiry| expiry <= laravel::now().timestamp())
        {
            return Ok(false);
        }
        let Some(user) = User::find(self.user_id).await? else {
            return Ok(false);
        };
        let Some(member) = user.teams().joined().find(self.team_id).await? else {
            return Ok(false);
        };
        let role = member.join.role;
        Ok(match self.scope {
            TokenScope::Read => role.can_view(),
            TokenScope::Deploy => role.can_deploy(),
            TokenScope::Admin => role.can_manage(),
            TokenScope::Unknown => false,
        })
    }

    pub fn hash(plain_text: &str) -> String {
        hex::encode(Sha256::digest(plain_text.as_bytes()))
    }
}

pub struct AccessTokenPolicy;

#[policy]
impl AccessTokenPolicy {
    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn delete(user: &User, token: &AccessToken) -> laravel::Result<Access> {
        team_access(user, token.team_id, TeamRole::can_manage).await
    }
}
