use laravel::model::{BelongsTo, create, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::{Server, Team, User};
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

/// These rows of a person are about that person. A release before this one wrote their email address as the
/// target, also while an update runs, so nobody reads or finds it.
pub const ABOUT_THE_PERSON: [&str; 4] = ["two_factor.enable", "two_factor.disable", "login", "sessions.revoke"];

pub(crate) enum ServerKey {
    Id(u64),
    PublicId(Uuid),
    Name,
}

impl AuditLog {
    /// Older entries use `server` for the public ID. An unreadable ID must never fall back to a name.
    pub(crate) fn server_key(&self) -> Option<ServerKey> {
        let meta = self.meta.as_ref();
        let field = |key: &str| meta?.get(key).filter(|value| !value.is_null());
        match field("server_id").or_else(|| field("server")) {
            Some(Value::String(id)) => id.parse().ok().map(ServerKey::PublicId),
            Some(number) => number.as_u64().map(ServerKey::Id),
            None => Some(ServerKey::Name),
        }
    }

    pub fn shown_target(&self) -> &str {
        if self.actor_type == ActorType::User && ABOUT_THE_PERSON.contains(&self.action.as_str()) {
            ""
        } else {
            &self.target
        }
    }

    pub async fn on_server(
        user: &User,
        server: &Server,
        action: &str,
        result: &str,
        meta: Option<Value>,
    ) -> laravel::Result<AuditLog> {
        let mut meta = meta.unwrap_or_default();
        meta["server_id"] = server.id.into();
        Self::for_team(user, server.team_id, action, &server.name, result, Some(meta)).await
    }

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
