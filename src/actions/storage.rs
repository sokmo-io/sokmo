//! The team's storage connections: checking what someone typed, testing it, and writing it to a
//! site's `.env`.

use laravel::db;
use laravel::model::update;
use laravel::validation::InvalidInput;
use serde_json::json;
use url::{Host, Url};

use super::environments::{self, UpdateEnvironment};
use crate::config::sokmo::Sokmo;
use crate::models::{AuditLog, Site, StorageConnection, StorageKeys, User, environment_key};
use crate::services::object_storage::{self, Bucket, Place, StorageError};
use crate::services::public_http::{Resolver, is_local_name, is_public_ip};

fn allows_private() -> bool {
    laravel::config().section::<Sokmo>().allow_private_storage
}

/// A connection's form, before it is checked. `None` keys keep the ones the connection has.
pub struct Destination {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: Option<String>,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
}

#[derive(Debug)]
pub struct Checked {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: Option<String>,
    pub keys: StorageKeys,
}

impl Destination {
    pub fn check(self, current: Option<&StorageKeys>) -> Result<Checked, InvalidInput> {
        self.check_with(current, allows_private())
    }

    fn check_with(self, current: Option<&StorageKeys>, allow_private: bool) -> Result<Checked, InvalidInput> {
        let mut errors = InvalidInput::new();

        let endpoint = endpoint(&self.endpoint, allow_private)
            .map_err(|message| errors.add("endpoint", message))
            .unwrap_or_default();
        let region = self.region.trim().to_owned();
        if !is_plain(&region, b"-_") {
            errors.add("region", "Use the region's short name, like eu-west-1.");
        }
        let bucket = self.bucket.trim().to_owned();
        if !is_bucket(&bucket) {
            errors.add(
                "bucket",
                "Use the bucket's name only: 3 to 63 lowercase letters, digits, dots or hyphens.",
            );
        }
        let prefix = self
            .prefix
            .map(|prefix| prefix.trim().trim_matches('/').to_owned())
            .filter(|prefix| !prefix.is_empty());
        if prefix.as_deref().is_some_and(|prefix| !is_folder(prefix)) {
            errors.add(
                "prefix",
                "Use letters, digits, dots, hyphens and underscores, with / between folders.",
            );
        }
        let keys = keys(self.access_key, self.secret_key, current, &mut errors);

        match keys {
            Some(keys) if errors.is_empty() => Ok(Checked {
                endpoint,
                region,
                bucket,
                prefix,
                keys,
            }),
            _ => Err(errors),
        }
    }
}

fn endpoint(raw: &str, allow_private: bool) -> Result<String, &'static str> {
    let url = Url::parse(raw.trim()).map_err(|_| "Enter the full address, like https://s3.example.com.")?;
    match url.scheme() {
        "https" => {}
        "http" if allow_private => {}
        _ => return Err("The endpoint must start with https://."),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Leave keys out of the endpoint. They have their own fields.");
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err("Use the address only, without the bucket or anything after the host.");
    }
    let private = match url.host() {
        Some(Host::Ipv4(ip)) => !is_public_ip(ip.into()),
        Some(Host::Ipv6(ip)) => !is_public_ip(ip.into()),
        Some(Host::Domain(name)) => is_local_name(name),
        None => true,
    };
    if private && !allow_private {
        return Err("Use an address on the public internet. This panel doesn't allow private or local ones.");
    }
    Ok(url.origin().ascii_serialization())
}

/// A new access key needs its own secret; a new secret alone replaces the one of the same key.
fn keys(
    access_key: Option<String>,
    secret_key: Option<String>,
    current: Option<&StorageKeys>,
    errors: &mut InvalidInput,
) -> Option<StorageKeys> {
    let typed = |value: Option<String>| {
        value
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let (typed_access, typed_secret) = (typed(access_key), typed(secret_key));
    for (field, value) in [("access_key", &typed_access), ("secret_key", &typed_secret)] {
        if value
            .as_deref()
            .is_some_and(|value| !value.bytes().all(|byte| byte.is_ascii_graphic()))
        {
            errors.add(field, "Paste the key as the storage service shows it, without spaces.");
        }
    }

    let access_key = typed_access.or_else(|| current.map(|keys| keys.access_key.clone()));
    let same_key = current.is_some_and(|keys| access_key.as_ref() == Some(&keys.access_key));
    let secret_key = typed_secret.or_else(|| current.filter(|_| same_key).map(|keys| keys.secret_key.clone()));
    if access_key.is_none() {
        errors.add("access_key", "Enter the access key.");
    }
    if secret_key.is_none() {
        errors.add(
            "secret_key",
            if current.is_some() {
                "Enter the secret key that belongs to the new access key."
            } else {
                "Enter the secret key."
            },
        );
    }

    Some(StorageKeys {
        access_key: access_key?,
        secret_key: secret_key?,
    })
}

fn is_plain(value: &str, also: &[u8]) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || also.contains(&byte))
}

fn is_bucket(name: &str) -> bool {
    let edge = |byte: Option<u8>| byte.is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    (3..=63).contains(&name.len())
        && edge(name.bytes().next())
        && edge(name.bytes().last())
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-'))
}

fn is_folder(prefix: &str) -> bool {
    prefix
        .split('/')
        .all(|part| is_plain(part, b"._-") && !matches!(part, "." | ".."))
}

/// Tests what somebody typed, before anything is saved.
pub async fn try_out(typed: &Checked, resolver: &Resolver) -> Result<(), InvalidInput> {
    let place = Place {
        endpoint: &typed.endpoint,
        region: &typed.region,
        bucket: &typed.bucket,
        prefix: typed.prefix.as_deref(),
        keys: &typed.keys,
    };
    object_storage::test(place, resolver, allows_private())
        .await
        .map_err(|error| {
            let mut errors = InvalidInput::new();
            // `test` tells the form that it may offer to save anyway.
            if let Some(field) = error.field {
                errors.add(field, error.to_string());
                errors.add("test", "The test did not work, so nothing is saved yet.");
            } else {
                errors.add("test", format!("{error} Nothing is saved yet."));
            }
            errors
        })
}

/// The connection's bucket, once its address is checked.
pub async fn open<'a>(connection: &'a StorageConnection, resolver: &Resolver) -> Result<Bucket<'a>, StorageError> {
    Bucket::open(connection, resolver, allows_private()).await
}

/// Tests the connection and keeps the result. `None` when someone changed it in the meantime, so
/// the result says nothing about what is saved now.
pub async fn test(
    user: &User,
    connection: &StorageConnection,
    resolver: &Resolver,
) -> laravel::Result<Option<Result<(), StorageError>>> {
    let result = object_storage::test(connection.into(), resolver, allows_private()).await;
    let reason = result.as_ref().err().map(ToString::to_string);

    let kept = db::transaction(async |_| {
        let current = StorageConnection::query()
            .filter(StorageConnection::id.eq(connection.id))
            .lock_for_update()
            .first()
            .await?;
        let Some(mut current) = current.filter(|current| current.same_destination(connection)) else {
            return Ok(false);
        };
        update!(current {
            tested_at: Some(laravel::now().timestamp()),
            test_error: reason.clone(),
        })
        .await?;
        AuditLog::for_team(
            user,
            connection.team_id,
            "storage.test",
            &connection.name,
            if reason.is_some() { "failed" } else { "succeeded" },
            reason.as_ref().map(|reason| json!({ "reason": reason })),
        )
        .await?;
        Ok(true)
    })
    .await?;

    Ok(kept.then_some(result))
}

/// Writes the connection's keys to the site's `.env`, so its `s3` disk uses the bucket.
pub async fn attach(user: &User, site: &Site, connection: &StorageConnection, restart: bool) -> laravel::Result<Site> {
    let changes = environment(site, connection, restart);
    let saved = Box::pin(environments::save(user, site, &changes)).await?;
    AuditLog::for_team(
        user,
        site.team_id,
        "storage.attach",
        &connection.name,
        "succeeded",
        Some(json!({ "site": site.domain })),
    )
    .await?;
    Ok(saved)
}

fn environment(site: &Site, connection: &StorageConnection, restart: bool) -> Vec<UpdateEnvironment> {
    let set = |key: &str, kind: &str, value: &str| UpdateEnvironment {
        key: key.to_owned(),
        value: Some(value.to_owned()),
        kind: Some(kind.to_owned()),
        remove: false,
        restart,
        written: None,
    };
    let mut changes = vec![
        set("FILESYSTEM_DISK", "config", "s3"),
        set("AWS_ACCESS_KEY_ID", "secret", &connection.keys.access_key),
        set("AWS_SECRET_ACCESS_KEY", "secret", &connection.keys.secret_key),
        set("AWS_DEFAULT_REGION", "config", &connection.region),
        set("AWS_BUCKET", "config", &connection.bucket),
        set("AWS_ENDPOINT", "config", &connection.endpoint),
        // The bucket in the path works on every service; the bucket in the host name doesn't.
        set("AWS_USE_PATH_STYLE_ENDPOINT", "config", "true"),
    ];
    let has_prefix = site
        .environment
        .as_deref()
        .is_some_and(|env| env.lines().any(|line| environment_key(line) == Some("AWS_PREFIX")));
    match &connection.prefix {
        Some(prefix) => changes.push(set("AWS_PREFIX", "config", prefix)),
        // A folder left from another bucket would put the files in the wrong place.
        None if has_prefix => changes.push(UpdateEnvironment {
            value: None,
            remove: true,
            ..set("AWS_PREFIX", "config", "")
        }),
        None => {}
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_are_public_https_origins() {
        for (raw, saved) in [
            ("https://s3.eu-west-1.example.com", "https://s3.eu-west-1.example.com"),
            (" https://S3.Example.com:443/ ", "https://s3.example.com"),
            ("https://storage.example.com:9000", "https://storage.example.com:9000"),
        ] {
            assert_eq!(endpoint(raw, false), Ok(saved.to_owned()));
        }
        for raw in [
            "",
            "s3.example.com",
            "http://s3.example.com",
            "ftp://s3.example.com",
            "https://key:secret@s3.example.com",
            "https://s3.example.com/acme",
            "https://s3.example.com/?a=1",
            "https://s3.example.com/#a",
            "https://localhost:9000",
            "https://storage",
            "https://storage.internal",
            "https://127.0.0.1",
            "https://2130706433",
            "https://10.0.0.5:9000",
            "https://169.254.169.254",
            "https://[::1]",
            "https://[::ffff:127.0.0.1]",
            "https://[fd00::1]",
        ] {
            assert!(endpoint(raw, false).is_err(), "{raw}");
        }
        for raw in [
            "http://127.0.0.1:9000",
            "https://storage.internal",
            "http://storage:9000",
        ] {
            assert_eq!(endpoint(raw, true), Ok(raw.to_owned()));
        }
    }

    #[test]
    fn bucket_and_folder_names_cannot_leave_their_place_in_the_path() {
        for name in ["acme-files", "a.b.c", "123"] {
            assert!(is_bucket(name), "{name}");
        }
        for name in [
            "ab",
            "Acme",
            "acme/files",
            "-acme",
            "acme.",
            "a..b",
            "a b",
            "a%2f",
            "...",
        ] {
            assert!(!is_bucket(name), "{name}");
        }
        for folder in ["shop", "shop/uploads", "v1.2/a_b-c"] {
            assert!(is_folder(folder), "{folder}");
        }
        for folder in ["", "..", "a/../b", "a//b", "a b", "a?b", "a%2e", "./a"] {
            assert!(!is_folder(folder), "{folder}");
        }
    }
}
