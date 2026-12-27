//! The team's storage connections: checking what someone typed, testing it, and writing it to a
//! site's `.env`.

use std::collections::HashMap;

use laravel::crypt::Encrypted;
use laravel::db;
use laravel::model::update;
use laravel::validation::{InvalidInput, invalid};
use serde_json::json;
use url::{Host, Url};

use super::environments::{self, UpdateEnvironment};
use crate::config::sokmo::Sokmo;
use crate::models::{
    AuditLog, BackupStorage, Shared, Site, StorageConnection, StorageKeys, User, bucket_address, environment_key,
};
use crate::services::object_storage::{self, Bucket, Place, StorageError};
use crate::services::public_http::{Resolver, is_local_name, is_public_ip};
use crate::support::counted;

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
    let saved = Box::pin(environments::save_storage(user, site, &changes, connection)).await?;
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

/// Whether storage is for a site or for backups is decided one by one in a team, until the transaction ends.
/// Take it after the rows of sites and of the storage.
pub(super) async fn decide(team_id: u64) -> laravel::Result<()> {
    let name = format!("storage of team {team_id}");
    db::query!("SELECT pg_advisory_xact_lock(hashtextextended({name}, 683))")
        .statement()
        .await?;
    Ok(())
}

/// A site gets no storage that reaches the team's backups. Call it in the transaction that saves the `.env`,
/// with the site locked.
pub(super) async fn check_for_site(connection: &StorageConnection) -> laravel::Result<()> {
    decide(connection.team_id).await?;
    match BackupStorage::of(connection.team_id).await?.shared_with(connection) {
        None => Ok(()),
        Some(Shared::Key) => invalid!(
            connection => "This key also reaches your backups. Connect a bucket with a key of its own for this site."
        ),
        Some(Shared::Bucket) => {
            invalid!(connection => "Your backups are in this bucket. Choose another bucket for this site.")
        }
    }
}

/// The same for any change of the `.env`, which `had` one text before and `has` another one now. What a site
/// has already stays, so it can move away step by step.
pub(super) async fn check_change(team_id: u64, had: &str, has: &str) -> laravel::Result<()> {
    let (had, mut new) = (Found::read(had), Found::read(has));
    new.values.retain(|value, _| !had.values.contains_key(value));
    new.buckets.retain(|address, _| !had.buckets.contains_key(address));
    if new.values.is_empty() && new.buckets.is_empty() {
        return Ok(());
    }
    decide(team_id).await?;
    let backups = BackupStorage::of(team_id).await?;
    if let Some((_, name)) = new.values.iter().find(|(value, _)| backups.has_key(value)) {
        invalid!(key => format!(
            "{name} has the key of your backups. Use a bucket with a key of its own for this site."
        ));
    }
    if let Some((_, name)) = new.buckets.iter().find(|(address, _)| backups.has_bucket(address)) {
        invalid!(key => format!("{name} is the bucket of your backups. Choose another bucket for this site."));
    }
    Ok(())
}

/// What the `.env` of a site says about storage, whatever the names are there.
pub struct SiteStorage {
    pub domain: String,
    now: Found,
    /// With the lines that the app may still use, although a change took them out.
    all: Found,
    /// A change from before Sokmo kept those lines is not in use yet.
    unknown: bool,
}

/// Each with the name it has in the `.env`.
struct Found {
    values: HashMap<String, String>,
    buckets: HashMap<String, String>,
}

/// The domain, the `.env`, the lines that a change took out, and whether those are not known.
type Row = (String, Encrypted<String>, Option<Encrypted<String>>, bool);

impl SiteStorage {
    pub async fn of_team(team_id: u64) -> laravel::Result<Vec<Self>> {
        let team_id = i64::try_from(team_id)?;
        let sites: Vec<Row> = db::query!(
            "SELECT domain, environment, environment_before,
                 environment_before IS NULL AND environment_changes <> '[]'
                     AND (setup_status = 'ok' OR current_release_id IS NOT NULL)
             FROM sites WHERE team_id = {team_id} AND environment IS NOT NULL ORDER BY domain"
        )
        .select_as()
        .await?;
        Ok(sites
            .into_iter()
            .map(|(domain, environment, before, unknown)| Self {
                domain,
                unknown,
                now: Found::read(&environment),
                all: Found::read(&format!(
                    "{}\n{}",
                    environment.as_str(),
                    before.as_deref().map_or("", String::as_str)
                )),
            })
            .collect())
    }

    /// Its `.env` names this bucket. The key alone says little: one key can open many buckets.
    pub fn uses(&self, connection: &StorageConnection) -> bool {
        self.now.bucket(&connection.endpoint, &connection.bucket)
    }

    pub fn reaches(&self, connection: &StorageConnection) -> bool {
        self.all.key(&connection.keys) || self.all.bucket(&connection.endpoint, &connection.bucket)
    }
}

impl Found {
    fn read(environment: &str) -> Self {
        let lines: Vec<(&str, String)> = environment
            .lines()
            .filter_map(|line| Some((environment_key(line)?, line.split_once('=')?.1)))
            .map(|(name, value)| (name, environments::unquote(value.trim().trim_matches('\''))))
            .filter(|(_, value)| !value.is_empty())
            .collect();
        let endpoints: Vec<&str> = lines
            .iter()
            .filter(|(name, value)| is_endpoint(name) || value.starts_with("http"))
            .map(|(_, value)| value.as_str())
            .collect();
        // Without an address of its own, a bucket is on S3 itself.
        let on_s3 = |name: &str| {
            let family = name.split("BUCKET").next().unwrap_or_default();
            !lines
                .iter()
                .any(|(name, _)| is_endpoint(name) && name.starts_with(family))
        };
        let buckets = lines
            .iter()
            .filter(|(name, _)| name.contains("BUCKET"))
            .flat_map(|(name, bucket)| {
                let own = on_s3(name).then_some("");
                let all = endpoints.iter().copied().chain(own);
                all.map(|endpoint| (bucket_address(endpoint, bucket), (*name).to_owned()))
            })
            .collect();
        Self {
            buckets,
            values: lines
                .into_iter()
                .map(|(name, value)| (value, name.to_owned()))
                .collect(),
        }
    }

    fn key(&self, keys: &StorageKeys) -> bool {
        self.values.contains_key(&keys.access_key)
    }

    fn bucket(&self, endpoint: &str, bucket: &str) -> bool {
        self.buckets.contains_key(&bucket_address(endpoint, bucket))
    }
}

/// `AWS_ENDPOINT`, but not `AWS_USE_PATH_STYLE_ENDPOINT`, which is yes or no.
fn is_endpoint(name: &str) -> bool {
    name.contains("ENDPOINT") && !name.contains("PATH_STYLE")
}

/// Why nobody can say yet whether a site still has the storage that is chosen for backups.
fn unknown(sites: &[SiteStorage]) -> Option<String> {
    let site = sites.iter().find(|site| site.unknown)?;
    Some(format!(
        "Sokmo does not know which storage {} still uses: a change of its .env from before the last update of Sokmo \
         is not in use yet. Finish that on its Environment page, then try again.",
        site.domain
    ))
}

/// The sites that have something, for a message.
struct Named {
    /// "shop.example.com and 2 other sites"
    domains: String,
    many: bool,
    /// A change took it out of the `.env` of all of them, and is not in use yet.
    waits: bool,
}

impl Named {
    fn of(sites: &[SiteStorage], has: impl Fn(&Found) -> bool) -> Option<Self> {
        let found: Vec<_> = sites.iter().filter(|site| has(&site.all)).collect();
        let (first, more) = found.split_first()?;
        Some(Self {
            domains: match more.len() as u64 {
                0 => first.domain.clone(),
                more => format!("{} and {}", first.domain, counted(more, "other site")),
            },
            many: !more.is_empty(),
            waits: found.iter().all(|site| !has(&site.now)),
        })
    }

    fn verb(&self, one: &'static str, many: &'static str) -> &'static str {
        if self.many { many } else { one }
    }

    /// `what` is "the key of Backups", for example.
    fn still(&self, what: &str) -> String {
        format!(
            "{} still {} {what}, because {} last change of the .env is not in use yet. Finish that on {} Environment \
             page, then try again.",
            self.domains,
            self.verb("has", "have"),
            self.verb("its", "their"),
            self.verb("its", "their"),
        )
    }
}

/// Backups do not begin in storage that a site can reach by itself. Where they are already, they go on:
/// the Storage page names the sites. Call it in the transaction that saves the choice.
pub async fn check_for_backups(connection: &StorageConnection) -> laravel::Result<()> {
    if let Some(reason) = not_for_backups(connection).await? {
        invalid!(storage => reason);
    }
    Ok(())
}

/// Why no backup may begin there, for a copy that nobody asks for at this moment. Where a schedule sends its
/// copies they always may: that was checked when it was chosen, and no site gets that storage since.
pub(super) async fn not_for_backups(connection: &StorageConnection) -> laravel::Result<Option<String>> {
    decide(connection.team_id).await?;
    if BackupStorage::of(connection.team_id).await?.uses(connection) {
        return Ok(None);
    }
    let sites = SiteStorage::of_team(connection.team_id).await?;
    let name = &connection.name;
    if let Some(found) = Named::of(&sites, |site| site.key(&connection.keys)) {
        return Ok(Some(if found.waits {
            found.still(&format!("the key of {name}"))
        } else {
            format!(
                "The key of {name} is in the .env of {}. Choose a bucket with a key of its own for backups.",
                found.domains
            )
        }));
    }
    if let Some(found) = Named::of(&sites, |site| site.bucket(&connection.endpoint, &connection.bucket)) {
        return Ok(Some(if found.waits {
            found.still(&format!("the bucket of {name}"))
        } else {
            format!(
                "{} {} the bucket of {name}. Choose a bucket of their own for backups.",
                found.domains,
                found.verb("uses", "use")
            )
        }));
    }
    Ok(unknown(&sites))
}

/// The same for storage that is used for backups and gets another key or bucket. What it has already stays.
/// Call it with the connection locked.
pub async fn check_edit(connection: &StorageConnection, typed: &Checked) -> laravel::Result<()> {
    let key = typed.keys.access_key != connection.keys.access_key;
    let bucket =
        bucket_address(&typed.endpoint, &typed.bucket) != bucket_address(&connection.endpoint, &connection.bucket);
    if !key && !bucket {
        return Ok(());
    }
    decide(connection.team_id).await?;
    if !BackupStorage::of(connection.team_id).await?.uses(connection) {
        return Ok(());
    }
    let sites = SiteStorage::of_team(connection.team_id).await?;
    if let Some(found) = Named::of(&sites, |site| key && site.key(&typed.keys)) {
        invalid!(access_key => if found.waits {
            found.still("this key")
        } else {
            format!("This key is in the .env of {}. Use a key of its own for backups.", found.domains)
        });
    }
    if let Some(found) = Named::of(&sites, |site| bucket && site.bucket(&typed.endpoint, &typed.bucket)) {
        invalid!(bucket => if found.waits {
            found.still("this bucket")
        } else {
            format!(
                "{} {} this bucket. Choose a bucket of their own for backups.",
                found.domains,
                found.verb("uses", "use")
            )
        });
    }
    if let Some(reason) = unknown(&sites) {
        if key {
            invalid!(access_key => reason);
        }
        invalid!(bucket => reason);
    }
    Ok(())
}

fn environment(site: &Site, connection: &StorageConnection, restart: bool) -> Vec<UpdateEnvironment> {
    let set = |key: &str, kind: &str, value: &str| UpdateEnvironment {
        key: key.to_owned(),
        value: Some(value.to_owned()),
        kind: Some(kind.to_owned()),
        remove: false,
        restart,
        replace_app_key: None,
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
