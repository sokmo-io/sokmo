use laravel::crypt::Encrypted;
use laravel::db;
use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Team;

/// The team's GitHub App, registered through GitHub's manifest flow. Its secrets are encrypted...
#[model(table = "github_apps")]
pub struct GitHubApp {
    pub id: u64,
    pub team_id: u64,
    pub app_id: u64,
    pub slug: Option<String>,
    pub name: String,
    pub client_id: Option<String>,
    pub html_url: String,
    #[serde(skip)]
    pub client_secret: Encrypted<String>,
    #[serde(skip)]
    pub webhook_secret: Encrypted<String>,
    #[serde(skip)]
    pub private_key: Encrypted<String>,
    /// The installation the owner set up last, for deploys that do not come from a webhook...
    pub installation_id: Option<u64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
}

impl GitHubApp {
    pub async fn connected(team_id: u64) -> laravel::Result<bool> {
        Self::query()
            .filter(Self::team_id.eq(team_id) & Self::installation_id.is_not_null())
            .exists()
            .await
    }

    /// The issuer for app JWTs: the client ID when GitHub gave one, otherwise the app ID...
    pub fn jwt_issuer(&self) -> String {
        self.client_id.clone().unwrap_or_else(|| self.app_id.to_string())
    }

    /// The page where the owner installs the app on chosen repositories...
    pub fn install_url(&self) -> Option<String> {
        self.slug
            .as_ref()
            .map(|slug| format!("https://github.com/apps/{slug}/installations/new"))
    }
}

/// A webhook delivery by its `X-GitHub-Delivery` id, so a redelivery is skipped once it was handled...
#[model(table = "github_deliveries")]
pub struct GitHubDelivery {
    pub id: u64,
    pub delivery_id: String,
    pub event: String,
    /// The build to deploy, until the jobs of all its sites are queued. See [`crate::actions::builds`].
    pub pending_build: Option<PendingBuild>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A successful workflow run whose deploys are not all scheduled yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct PendingBuild {
    pub team_id: u64,
    pub installation_id: u64,
    /// `owner/name` in lowercase.
    pub repository: String,
    pub branch: String,
    pub sha: String,
    pub run_id: u64,
    pub run_attempt: u64,
    #[serde(default)]
    pub started_at: Option<Timestamp>,
    pub message: String,
}

pub struct GitHubAppPolicy;

#[laravel::auth::policy]
impl GitHubAppPolicy {
    /// Registering and installing the app is for owners and admins of the current team.
    pub async fn manage(user: &crate::models::User) -> laravel::Result<laravel::auth::Access> {
        crate::models::team_access(user, user.current_team_id, crate::models::TeamRole::can_manage).await
    }
}
