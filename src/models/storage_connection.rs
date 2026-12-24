use std::fmt;

use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::model::{BelongsTo, HasMany, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Backup, Team, TeamRole, User, team_access};

/// A bucket on S3-compatible storage that the team connected once, for its sites and backups.
#[model(route_key = "public_id")]
pub struct StorageConnection {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub name: String,
    /// The service's address without the bucket or a trailing slash, such as `https://s3.example.com`.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// The folder everything goes in, without slashes at either end.
    pub prefix: Option<String>,
    #[serde(skip)]
    pub keys: Encrypted<StorageKeys>,
    pub tested_at: Option<Timestamp>,
    /// Why the last test failed, in words safe to show: never a key or the service's own text.
    pub test_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[has_many]
    pub backups: HasMany<Backup>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, laravel::db::Json)]
pub struct StorageKeys {
    pub access_key: String,
    pub secret_key: String,
}

impl fmt::Debug for StorageKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StorageKeys([redacted])")
    }
}

impl StorageKeys {
    /// The end of the access key, enough to tell two keys apart. A short key gives nothing away.
    pub fn hint(&self) -> Option<String> {
        let start = self.access_key.len().checked_sub(4).filter(|start| *start >= 12)?;
        self.access_key.get(start..).map(|end| format!("…{end}"))
    }
}

/// A connection as the site page offers it.
#[derive(Serialize)]
pub struct StorageOption {
    #[serde(skip)]
    pub key: u64,
    pub id: Uuid,
    pub name: String,
    pub bucket: String,
    pub prefix: Option<String>,
}

impl StorageConnection {
    pub async fn options(team_id: u64) -> laravel::Result<Vec<StorageOption>> {
        let connections = Self::query()
            .filter(Self::team_id.eq(team_id))
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await?;
        Ok(connections
            .into_iter()
            .map(|connection| StorageOption {
                key: connection.id,
                id: connection.public_id,
                name: connection.name,
                bucket: connection.bucket,
                prefix: connection.prefix,
            })
            .collect())
    }

    /// Where Sokmo keeps an object of its own, under `sokmo/` in the connection's folder.
    pub fn object_key(&self, name: &str) -> String {
        Self::key_in(self.prefix.as_deref(), name)
    }

    pub fn key_in(prefix: Option<&str>, name: &str) -> String {
        match prefix {
            Some(prefix) => format!("{prefix}/sokmo/{name}"),
            None => format!("sokmo/{name}"),
        }
    }

    /// Whether both reach the same bucket with the same keys, so a test of one holds for the other.
    pub fn same_destination(&self, other: &Self) -> bool {
        self.endpoint == other.endpoint
            && self.region == other.region
            && self.bucket == other.bucket
            && self.prefix == other.prefix
            && *self.keys == *other.keys
    }
}

pub struct StorageConnectionPolicy;

#[policy]
impl StorageConnectionPolicy {
    /// Every member may see where files and backups go.
    pub async fn view_any(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_view).await
    }

    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn update(user: &User, connection: &StorageConnection) -> laravel::Result<Access> {
        team_access(user, connection.team_id, TeamRole::can_manage).await
    }

    pub async fn delete(user: &User, connection: &StorageConnection) -> laravel::Result<Access> {
        team_access(user, connection.team_id, TeamRole::can_manage).await
    }
}
