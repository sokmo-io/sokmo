use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::models::{Team, TeamRole, User};

/// A pending invitation. It is deleted once it is used or cancelled, and a new link replaces the
/// hash, so a row always stands for the one link that may still work.
#[model(route_key = "public_id")]
pub struct TeamInvitation {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub invited_by_id: u64,
    /// Lowercase, like the emails people sign in with.
    pub email: String,
    pub role: TeamRole,
    #[serde(skip)]
    pub token_hash: String,
    pub expires_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub invited_by: BelongsTo<User>,
}

impl TeamInvitation {
    pub const VALID_DAYS: i64 = 7;

    pub fn digest(token: &str) -> String {
        hex::encode(Sha256::digest(token))
    }

    pub fn has_expired(&self) -> bool {
        self.expires_at <= laravel::now().timestamp()
    }

    /// Whether the person who invited still has a role that may give this one.
    pub async fn is_backed(&self) -> laravel::Result<bool> {
        let inviter = User::find_or_fail(self.invited_by_id).await?;
        Ok(inviter
            .teams()
            .joined()
            .find(self.team_id)
            .await?
            .is_some_and(|membership| membership.join.role.can_manage_role(self.role)))
    }

    /// The invitation a link stands for, or `None` when it no longer works for any reason.
    pub async fn open(digest: &str) -> laravel::Result<Option<Self>> {
        let Some(invitation) = Self::query()
            .filter(Self::token_hash.eq(digest))
            .with((Self::team, Self::invited_by))
            .first()
            .await?
        else {
            return Ok(None);
        };
        Ok((!invitation.has_expired() && invitation.is_backed().await?).then_some(invitation))
    }

    pub fn is_for(&self, user: &User) -> bool {
        user.email.to_lowercase() == self.email
    }
}
