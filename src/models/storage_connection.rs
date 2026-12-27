use std::collections::HashSet;
use std::fmt;

use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db;
use laravel::model::{BelongsTo, HasMany, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use url::Url;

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
    /// Only on the Backups page, for the logo of the service. The pages of a site do without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    pub bucket: String,
    pub prefix: Option<String>,
    /// It reaches the team's backups, so no site gets it.
    pub for_backups: bool,
}

impl StorageOption {
    pub async fn for_site(team_id: u64) -> laravel::Result<Vec<Self>> {
        let options = StorageConnection::options(team_id).await?.into_iter();
        Ok(options
            .map(|option| Self {
                endpoint: None,
                ..option
            })
            .collect())
    }
}

impl StorageConnection {
    pub async fn options(team_id: u64) -> laravel::Result<Vec<StorageOption>> {
        let connections = Self::query()
            .filter(Self::team_id.eq(team_id))
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await?;
        let backups = BackupStorage::of(team_id).await?;
        Ok(connections
            .into_iter()
            .map(|connection| StorageOption {
                for_backups: backups.shared_with(&connection).is_some(),
                key: connection.id,
                id: connection.public_id,
                name: connection.name,
                endpoint: Some(connection.endpoint),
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

/// What two places have in common, so that whoever has the one reaches the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shared {
    Key,
    Bucket,
}

/// One bucket in one form, however its address is written: with or without the bucket in the host, the
/// usual port or a scheme. The buckets of S3 itself have one name in all regions.
pub fn bucket_address(endpoint: &str, bucket: &str) -> String {
    const S3: &str = "s3.amazonaws.com";
    let endpoint = endpoint.trim();
    let full = if endpoint.contains("://") {
        endpoint.to_owned()
    } else {
        format!("https://{endpoint}")
    };
    let url = Url::parse(&full).ok();
    let host = url.as_ref().and_then(Url::host_str).unwrap_or(S3).trim_end_matches('.');
    let host = host.strip_prefix(&format!("{bucket}.")).unwrap_or(host);
    let own = host.ends_with(".amazonaws.com") && (host.starts_with("s3.") || host.starts_with("s3-"));
    let host = if own { S3 } else { host };
    match url.as_ref().and_then(Url::port) {
        Some(port) => format!("{host}:{port}/{bucket}"),
        None => format!("{host}/{bucket}"),
    }
}

/// The storage that holds backups of the team or copies of the panel, or that a schedule or the choice for new
/// sites sends them to.
pub struct BackupStorage {
    connections: HashSet<u64>,
    keys: HashSet<String>,
    buckets: HashSet<String>,
}

impl BackupStorage {
    // The first backup from this storage on is one step in the index. With `EXISTS`, PostgreSQL reads every
    // backup there is for each storage without one.
    pub async fn of(team_id: u64) -> laravel::Result<Self> {
        let team_id = i64::try_from(team_id)?;
        let used: Vec<(i64, String, String, Encrypted<StorageKeys>)> = db::query!(
            "SELECT id, endpoint, bucket, keys FROM storage_connections storage WHERE team_id = {team_id} AND (
                (SELECT storage_connection_id FROM backups WHERE storage_connection_id >= storage.id
                    AND status NOT IN ('failed', 'stopped') ORDER BY storage_connection_id LIMIT 1) = storage.id
                OR EXISTS (SELECT 1 FROM backup_plans WHERE storage_connection_id = storage.id AND every <> 'off')
                OR EXISTS (SELECT 1 FROM backup_defaults WHERE storage_connection_id = storage.id)
                OR EXISTS (SELECT 1 FROM panel_copy_plans WHERE storage_connection_id = storage.id)
                OR EXISTS (SELECT 1 FROM panel_copies WHERE storage_connection_id = storage.id AND status <> 'failed')
             )"
        )
        .select_as()
        .await?;
        let mut all = Self {
            connections: HashSet::new(),
            keys: HashSet::new(),
            buckets: HashSet::new(),
        };
        for (id, endpoint, bucket, keys) in used {
            all.connections.insert(u64::try_from(id)?);
            all.keys.insert(keys.into_inner().access_key);
            all.buckets.insert(bucket_address(&endpoint, &bucket));
        }
        Ok(all)
    }

    pub fn has_key(&self, access_key: &str) -> bool {
        self.keys.contains(access_key)
    }

    /// `address` comes from [`bucket_address`].
    pub fn has_bucket(&self, address: &str) -> bool {
        self.buckets.contains(address)
    }

    pub fn uses(&self, connection: &StorageConnection) -> bool {
        self.connections.contains(&connection.id)
    }

    /// The same key or bucket can be connected twice.
    pub fn shared_with(&self, connection: &StorageConnection) -> Option<Shared> {
        if self.keys.contains(&connection.keys.access_key) {
            Some(Shared::Key)
        } else {
            let address = bucket_address(&connection.endpoint, &connection.bucket);
            self.buckets.contains(&address).then_some(Shared::Bucket)
        }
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

#[cfg(test)]
mod tests {
    use super::bucket_address;

    #[test]
    fn one_bucket_has_one_address() {
        for (endpoint, address) in [
            ("https://s3.example.com", "s3.example.com/shop"),
            (" HTTPS://S3.Example.com:443/ ", "s3.example.com/shop"),
            ("s3.example.com", "s3.example.com/shop"),
            ("https://shop.s3.example.com", "s3.example.com/shop"),
            ("https://s3.example.com:9000", "s3.example.com:9000/shop"),
            ("", "s3.amazonaws.com/shop"),
            ("https://s3.eu-west-1.amazonaws.com", "s3.amazonaws.com/shop"),
            ("https://shop.s3-eu-west-1.amazonaws.com", "s3.amazonaws.com/shop"),
        ] {
            assert_eq!(bucket_address(endpoint, "shop"), address, "{endpoint}");
        }
    }
}
