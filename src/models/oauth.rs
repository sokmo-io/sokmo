use laravel::db::{self, Builder};
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::Value;

use super::{TokenScope, User};

#[model(table = "oauth_clients")]
pub struct OAuthClient {
    pub id: u64,
    pub client_id: String,
    pub kind: String,
    pub name: String,
    pub redirect_uris: Value,
    pub metadata_fetched_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model(table = "oauth_grants", route_key = "public_id")]
pub struct OAuthGrant {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub client_id: u64,
    pub user_id: u64,
    pub team_id: u64,
    pub scope: TokenScope,
    pub resource: String,
    pub last_used_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub client: BelongsTo<OAuthClient>,
    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl OAuthGrant {
    /// The apps that can reach the team now.
    pub fn connected(team_id: u64) -> Builder<Self> {
        Self::active().filter(Self::team_id.eq(team_id))
    }

    /// The apps that can reach a team now.
    pub fn active() -> Builder<Self> {
        let active = OAuthToken::query()
            .filter(
                OAuthToken::grant_id.eq(Self::id)
                    & OAuthToken::revoked_at.is_null()
                    & OAuthToken::expires_at.gt(laravel::now().timestamp()),
            )
            .select_column(OAuthToken::id);
        Self::query()
            .filter(Self::revoked_at.is_null())
            .filter(db::exists(active))
    }
}

#[model(table = "oauth_codes")]
pub struct OAuthCode {
    pub id: u64,
    #[serde(skip)]
    pub hash: String,
    pub grant_id: u64,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub expires_at: Timestamp,
    pub used_at: Option<Timestamp>,
}

#[model(table = "oauth_tokens")]
pub struct OAuthToken {
    pub id: u64,
    #[serde(skip)]
    pub hash: String,
    pub grant_id: u64,
    pub kind: String,
    pub expires_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    pub replaced_by: Option<u64>,
}
