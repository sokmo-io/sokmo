use laravel::model::{BelongsTo, create, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::{Team, User};
use crate::support::writes::once;

/// One line of the team's diary: who did what to which target, and how it ended...
#[model]
pub struct AuditLog {
    pub id: u64,
    pub team_id: u64,
    pub actor_type: ActorType,
    pub actor_name: String,
    pub action: String,
    pub target: String,
    pub result: String,
    pub meta: Option<Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ActorType {
    User,
    Agent,
    Github,
    Sokmo,
}

impl AuditLog {
    /// Records something a signed-in user did in the panel...
    pub async fn user(
        user: &User,
        action: &str,
        target: &str,
        result: &str,
        meta: Option<Value>,
    ) -> laravel::Result<AuditLog> {
        Self::for_team(user, user.current_team_id, action, target, result, meta).await
    }

    pub async fn for_team(
        user: &User,
        team_id: u64,
        action: &str,
        target: &str,
        result: &str,
        meta: Option<Value>,
    ) -> laravel::Result<AuditLog> {
        once(create!(AuditLog {
            team_id,
            actor_type: ActorType::User,
            actor_name: &user.name,
            action,
            target,
            result,
            meta,
        }))
        .await
    }
}
