use std::fmt;

use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::model::model;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{TeamRole, User, team_access};

/// The DigitalOcean account a team connected, to create droplets in. A team has at most one.
#[model]
pub struct DigitaloceanAccount {
    pub id: u64,
    pub team_id: u64,
    #[serde(skip)]
    pub token: Encrypted<ApiToken>,
    pub token_changed_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, laravel::db::Json)]
pub struct ApiToken(pub String);

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiToken([redacted])")
    }
}

impl ApiToken {
    /// The end of the token, enough to tell two apart. A short one gives nothing away.
    pub fn hint(&self) -> Option<String> {
        let start = self.0.len().checked_sub(4).filter(|start| *start >= 12)?;
        self.0.get(start..).map(|end| format!("…{end}"))
    }
}

impl DigitaloceanAccount {
    pub async fn for_team(team_id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::team_id.eq(team_id)).await
    }
}

pub struct DigitaloceanAccountPolicy;

#[policy]
impl DigitaloceanAccountPolicy {
    /// Connecting, replacing and removing the account, and spending money with it.
    pub async fn manage(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }
}
