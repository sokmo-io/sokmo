//! The plain values a plan is built from: a server, a site and a release.
//!
//! The structs have public fields so the panel can fill them straight from its models. Each has a
//! `validate` method, and every plan and runner calls it again before it builds a command, so an
//! unchecked value never reaches a server.

use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::arrival::Arrival;
use crate::error::ValidationError;
use crate::php::PhpVersion;
use crate::php::extensions::{self, PhpExtensions};
use crate::php::settings::PhpSettings;
use crate::protection::Protection;
use crate::web_server::WebServer;

/// The server Sokmo connects to over SSH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerTarget {
    /// The IP address or host name.
    pub host: String,
    /// The SSH port, usually 22.
    pub port: u16,
    /// The user to log in as: `root` while provisioning, `sokmo` afterwards.
    pub user: String,
    /// The private key file the panel decrypted for this connection.
    pub key_path: PathBuf,
    /// What serves its sites. A database server has none, and this says nothing there.
    pub web_server: WebServer,
}

impl ServerTarget {
    /// Checks every field.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_host(&self.host)?;
        if self.port == 0 {
            return Err(ValidationError::SshPort);
        }
        validate_user(&self.user)?;
        let key = self.key_path.to_string_lossy();
        if !self.key_path.is_absolute() || key.contains('\0') {
            return Err(ValidationError::KeyPath);
        }
        Ok(())
    }

    /// Whether commands that need root must go through `sudo -n`.
    pub fn needs_sudo(&self) -> bool {
        self.user != "root"
    }
}

/// The framework a site is built with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    /// Laravel for Rust. Releases ship `resources/views/` next to the binary.
    Rust,
    /// Laravel for Go. Views are built into the binary; deploys also run `queue:restart`.
    Go,
    /// Laravel PHP. Only servers with the agent can have these sites.
    Php,
}

impl Runtime {
    /// The name stored in the `sites.runtime` column.
    pub fn as_str(self) -> &'static str {
        match self {
            Runtime::Rust => "rust",
            Runtime::Go => "go",
            Runtime::Php => "php",
        }
    }
}

impl fmt::Display for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Runtime::Rust => "Laravel for Rust",
            Runtime::Go => "Laravel for Go",
            Runtime::Php => "Laravel PHP",
        })
    }
}

/// The runtime name is not `rust`, `go` or `php`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a runtime: use rust, go or php")]
pub struct UnknownRuntime(pub String);

impl FromStr for Runtime {
    type Err = UnknownRuntime;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "rust" => Ok(Runtime::Rust),
            "go" => Ok(Runtime::Go),
            "php" => Ok(Runtime::Php),
            other => Err(UnknownRuntime(other.to_owned())),
        }
    }
}

/// A site on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteTarget {
    /// Stable ID for agent operations, independent of the account.
    pub id: u64,
    /// The database and role belong to this site alone.
    pub database: String,
    /// The domain, such as `app.example.com`.
    pub domain: String,
    /// The app's framework.
    pub runtime: Runtime,
    /// The PHP version, for [`Runtime::Php`] only.
    pub php: Option<PhpVersion>,
    /// What somebody chose for the PHP of its web pages.
    pub php_settings: PhpSettings,
    /// What somebody added to its PHP, for web pages, workers, scheduler and terminal.
    pub php_extensions: PhpExtensions,
    /// The binary's file name inside a release, such as `example-app`.
    pub binary_name: String,
    /// The managed Unix account, optionally shared with another site.
    pub user: String,
    /// The site's directory on the server, `/home/<user>/<slug>`, such as
    /// `/home/site_12/app-example-com`. Its last part is the site's slug, which names the systemd
    /// units, the web server's file and the timer (see `ops/templates/README.md`), so it may only
    /// hold lowercase letters, digits and hyphens.
    pub base_dir: String,
    /// The port the app listens on, on `127.0.0.1`.
    pub port: u16,
    /// The health check path, `/up` by default. It is checked on `domain`, never on an alias.
    pub health_path: String,
    /// Other domains the web server serves the same app on, such as `shop.example.net`. At most
    /// [`MAX_ALIASES`]. The app must trust them as hosts (`ops/templates/README.md`).
    pub aliases: Vec<String>,
    /// Whether the `www` counterpart of `domain` (`www.` added, or removed when `domain` starts
    /// with it) redirects to `domain` with a 301, keeping the path and query.
    pub www_redirect: bool,
    /// Other names that redirect to `domain`, such as the site's previous domain. They count
    /// towards [`MAX_ALIASES`] and the app never sees them.
    pub redirects: Vec<String>,
    /// Who the web server believes when it says who the visitor is.
    pub arrival: Arrival,
    /// What the web server refuses. The agent keeps it in a file of its own, see
    /// `docs/decisions/0033-protection.md`.
    pub protection: Protection,
    /// The queue workers.
    pub workers: Workers,
}

/// The most other domains a site may have, aliases and redirects together.
pub const MAX_ALIASES: usize = 20;
/// The most queue worker processes a site may run.
pub const MAX_WORKERS: u8 = 8;
/// The most queue names a site's workers may list.
pub const MAX_QUEUES: usize = 10;
/// The longest name of a queue, the same as in Amazon SQS. Older agents take 64 characters, see
/// [`LONG_QUEUE_NAMES_AGENT`](crate::agent::LONG_QUEUE_NAMES_AGENT).
pub const MAX_QUEUE_NAME: usize = 80;

/// A site's queue workers: `count` instances of `<slug>-worker@.service`, each running
/// `queue:work`, with `--queue=<queues>` when `queues` is not empty. Or one instance with Horizon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workers {
    /// How many worker processes run, from 1 to [`MAX_WORKERS`].
    pub count: u8,
    /// The queues to work, in priority order, such as `["high", "default"]`. Empty means the
    /// connection's default queue.
    pub queues: Vec<String>,
    /// [`Horizon`](crate::horizon) runs in place of them. A release without it still gets one usual worker, for
    /// `queues`.
    pub horizon: bool,
}

impl Default for Workers {
    fn default() -> Self {
        Self {
            count: 1,
            queues: Vec::new(),
            horizon: false,
        }
    }
}

impl Workers {
    /// How many instances of the unit run.
    pub fn units(&self) -> u8 {
        if self.horizon { 1 } else { self.count }
    }

    /// Checks the count and every queue name.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if !(1..=MAX_WORKERS).contains(&self.count) {
            return Err(ValidationError::Workers(self.count));
        }
        if self.queues.len() > MAX_QUEUES {
            return Err(ValidationError::TooManyQueues);
        }
        for (index, queue) in self.queues.iter().enumerate() {
            if !is_queue_name(queue) {
                return Err(ValidationError::Queue(queue.clone()));
            }
            if self.queues[..index].contains(queue) {
                return Err(ValidationError::Queue(queue.clone()));
            }
        }
        Ok(())
    }

    /// The arguments after `queue:work`: empty, or ` --queue=high,default`.
    pub fn queue_args(&self) -> String {
        if self.queues.is_empty() {
            String::new()
        } else {
            format!(" --queue={}", self.queues.join(","))
        }
    }
}

/// A queue name: `^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$`. No commas (they separate names), no colons
/// (`connection:queue`), and no `%` (a systemd specifier).
pub fn is_queue_name(name: &str) -> bool {
    (1..=MAX_QUEUE_NAME).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The `www` counterpart of a domain: `example.com` gives `www.example.com`, and
/// `www.example.com` gives `example.com`.
pub fn www_counterpart(domain: &str) -> String {
    match domain.strip_prefix("www.") {
        Some(apex) => apex.to_owned(),
        None => format!("www.{domain}"),
    }
}

impl SiteTarget {
    /// Checks every field.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_domain(&self.domain)?;
        validate_binary_name(&self.binary_name)?;
        if self.php.is_some() != (self.runtime == Runtime::Php) {
            return Err(ValidationError::PhpVersion);
        }
        self.php_settings.validate()?;
        if self.php.is_none() && !self.php_settings.is_default() {
            return Err(ValidationError::PhpSettings);
        }
        self.php_extensions.validate()?;
        if self.php.is_none() && !self.php_extensions.is_empty() {
            return Err(ValidationError::PhpExtension);
        }
        if self.id == 0
            || !crate::database::is_identifier(&self.database)
            || !(is_friendly_name(&self.database)
                || RESERVED_FOR_NEW.contains(&self.database.as_str())
                || self.database == crate::database::database_name(self.id))
        {
            return Err(ValidationError::Registration);
        }
        if !is_site_user(&self.user) {
            return Err(ValidationError::SiteUser(self.user.clone()));
        }
        validate_base_dir(&self.base_dir)?;
        if !is_slug(self.slug()) {
            return Err(ValidationError::Slug(self.base_dir.clone()));
        }
        if self.port < 1024 {
            return Err(ValidationError::Port(self.port));
        }
        validate_health_path(&self.health_path)?;
        if self.aliases.len() + self.redirects.len() > MAX_ALIASES {
            return Err(ValidationError::TooManyAliases);
        }
        let names = self.hostnames();
        for (index, name) in names.iter().enumerate() {
            validate_domain(name)?;
            if names[..index].contains(name) {
                return Err(ValidationError::DuplicateDomain(name.clone()));
            }
        }
        self.arrival.validate()?;
        self.protection.validate()?;
        if self.workers.horizon && self.php.is_none() {
            return Err(ValidationError::Horizon);
        }
        self.workers.validate()
    }

    /// Every host name the web server answers for this site: the domain, the aliases, the names that
    /// redirect, then the `www` counterpart when it redirects.
    pub fn hostnames(&self) -> Vec<String> {
        let mut names = Vec::with_capacity(self.aliases.len() + self.redirects.len() + 2);
        names.push(self.domain.clone());
        names.extend(self.aliases.iter().chain(&self.redirects).cloned());
        names.extend(self.redirect_from());
        names
    }

    /// The host that redirects to `domain`, when `www_redirect` is on.
    pub fn redirect_from(&self) -> Option<String> {
        self.www_redirect.then(|| www_counterpart(&self.domain))
    }

    /// The site's slug: the last part of `base_dir`.
    pub fn slug(&self) -> &str {
        self.base_dir.rsplit('/').next().unwrap_or_default()
    }

    /// Legacy server slug for sites created before the panel stored it independently.
    pub fn slug_for_domain(domain: &str) -> String {
        let slug: String = domain
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .take(63)
            .collect();
        slug.trim_matches('-').to_owned()
    }

    /// The web server's systemd unit, `<slug>-web.service`.
    pub fn web_unit(&self) -> String {
        format!("{}-web.service", self.slug())
    }

    /// The service of a PHP trial. No site can have `_` in its name, so it is never the one of another site.
    pub fn trial_unit(&self) -> String {
        format!("{}_trial.service", self.slug())
    }

    /// Where PHP finds the ini files of the site's own extensions. `None` without any.
    pub fn php_ini_folder(&self) -> Option<String> {
        extensions::folder(self.slug(), self.php?, self.php_extensions)
    }

    /// The socket of a PHP site, `<slug>-web.socket`. It starts the web unit at the next visit, so
    /// stopping the site means stopping both.
    pub fn socket_unit(&self) -> Option<String> {
        self.php.map(|_| format!("{}-web.socket", self.slug()))
    }

    /// Where visitors wait while the app restarts, `<slug>-hold.socket`, behind a web server that cannot
    /// hold them itself.
    pub fn hold_socket(&self) -> String {
        format!("{}-hold.socket", self.slug())
    }

    /// Passes on the visitors that waited, `<slug>-hold.service`.
    pub fn hold_unit(&self) -> String {
        format!("{}-hold.service", self.slug())
    }

    /// The scheduler runs once each time its timer fires.
    pub fn scheduler_unit(&self) -> String {
        format!("{}-scheduler.service", self.slug())
    }

    /// The timer stays active across deploys.
    pub fn scheduler_timer(&self) -> String {
        format!("{}-scheduler.timer", self.slug())
    }

    /// The queue workers' template unit, `<slug>-worker@.service`.
    pub fn worker_template_unit(&self) -> String {
        format!("{}-worker@.service", self.slug())
    }

    /// One unit per worker: `<slug>-worker@1.service` up to `<slug>-worker@<count>.service`.
    pub fn worker_units(&self) -> Vec<String> {
        (1..=self.workers.units())
            .map(|n| format!("{}-worker@{n}.service", self.slug()))
            .collect()
    }

    /// In this unit the agent runs the Artisan commands of a deploy, one at a time.
    pub fn artisan_unit(&self) -> String {
        format!("{}-artisan.service", self.slug())
    }

    /// The web unit, then every worker unit: what a deploy restarts.
    pub fn app_units(&self) -> Vec<String> {
        let mut units = vec![self.web_unit()];
        units.extend(self.worker_units());
        units
    }

    /// The URL the health check polls: `https://<domain><health_path>`.
    pub fn health_url(&self) -> String {
        format!("https://{}{}", self.domain, self.health_path)
    }
}

/// A build to deploy.
#[derive(Clone, PartialEq, Eq)]
pub struct Release {
    /// The commit sha.
    pub sha: String,
    /// Absent for existing folders named by commit alone.
    pub build_id: Option<u64>,
    /// None requires a complete copy on the server. Otherwise the download URL must be `https`. It may carry a signature, so it is never
    /// shown in step commands, errors or `Debug` output.
    pub artifact_url: Option<String>,
    /// The artifact's SHA-256 in lowercase hex, when the build system recorded one. The download is
    /// checked against it, and a mismatch stops the deploy.
    pub artifact_sha256: Option<String>,
}

impl fmt::Debug for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Release")
            .field("sha", &self.sha)
            .field("build_id", &self.build_id)
            .field("artifact_url", &self.artifact_url.as_deref().map(redact_url))
            .finish()
    }
}

impl Release {
    /// Checks the sha and the URL.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_sha(&self.sha)?;
        if let Some(url) = &self.artifact_url {
            validate_artifact_url(url, false)?;
        }
        Ok(())
    }
}

/// The directory name is also the exact content of its completion marker.
pub fn release_folder(sha: &str, build_id: Option<u64>) -> String {
    match build_id {
        Some(id) => format!("{sha}-{id}"),
        None => sha.to_owned(),
    }
}

/// Accept a bare legacy commit or a commit with a canonical decimal artifact ID.
pub fn parse_release_folder(name: &str) -> Result<(&str, Option<u64>), ValidationError> {
    let Some((sha, id)) = name.split_once('-') else {
        validate_sha(name)?;
        return Ok((name, None));
    };
    validate_sha(sha)?;
    let id = id
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 0 && id == value.to_string())
        .ok_or_else(|| ValidationError::Sha(name.to_owned()))?;
    Ok((sha, Some(id)))
}

/// What compiled a release, as its build wrote it: `Go 1.27.1`, `Rust 1.95.0-nightly` or `PHP 8.5.14`.
///
/// The text comes from the app's own repository, so anything else is refused, not cleaned up.
pub fn parse_built_with(text: &str) -> Option<&str> {
    let (language, version) = text.split_once(' ')?;
    if text.len() > 32 || !matches!(language, "Rust" | "Go" | "PHP") {
        return None;
    }
    let end = version
        .find(|c: char| c != '.' && !c.is_ascii_digit())
        .unwrap_or(version.len());
    let (numbers, suffix) = version.split_at(end);
    let mut parts = numbers.split('.');
    let numbered = (2..=3).contains(&parts.clone().count()) && parts.all(|part| (1..=4).contains(&part.len()));
    // `rc1`, `RC1`, `-beta.3` or `-nightly`.
    let tag = suffix.strip_prefix('-').unwrap_or(suffix);
    let tagged = suffix.is_empty()
        || (tag.starts_with(|c: char| c.is_ascii_alphabetic())
            && tag.ends_with(|c: char| c.is_ascii_alphanumeric())
            && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'));
    (numbered && tagged).then_some(text)
}

/// Checks a commit sha: 7 to 64 lowercase hex characters.
pub fn validate_sha(sha: &str) -> Result<(), ValidationError> {
    let ok = (7..=64).contains(&sha.len()) && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if ok {
        Ok(())
    } else {
        Err(ValidationError::Sha(sha.to_owned()))
    }
}

/// Checks an artifact digest: a SHA-256 as 64 lowercase hex characters.
pub fn validate_sha256(digest: &str) -> Result<(), ValidationError> {
    if digest.len() == 64 && digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        Err(ValidationError::ArtifactSha256(digest.to_owned()))
    }
}

/// Checks a domain: lowercase DNS labels joined by dots, at least two labels.
pub fn validate_domain(domain: &str) -> Result<(), ValidationError> {
    if is_dns_name(domain) && domain.contains('.') {
        Ok(())
    } else {
        Err(ValidationError::Domain(domain.to_owned()))
    }
}

fn is_dns_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        })
}

fn validate_host(host: &str) -> Result<(), ValidationError> {
    if host.parse::<IpAddr>().is_ok() || is_dns_name(host) {
        Ok(())
    } else {
        Err(ValidationError::Host(host.to_owned()))
    }
}

fn validate_user(user: &str) -> Result<(), ValidationError> {
    let mut bytes = user.bytes();
    let first_ok = matches!(bytes.next(), Some(b'a'..=b'z' | b'_'));
    let rest_ok = bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
    if first_ok && rest_ok && user.len() <= 32 {
        Ok(())
    } else {
        Err(ValidationError::User(user.to_owned()))
    }
}

fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn validate_binary_name(name: &str) -> Result<(), ValidationError> {
    if is_safe_file_name(name) {
        Ok(())
    } else {
        Err(ValidationError::BinaryName(name.to_owned()))
    }
}

/// Names unavailable to managed users and database roles.
const RESERVED_NAMES: &[&str] = &[
    "root",
    "sokmo",
    "sokmo-panel",
    "postgres",
    "template0",
    "template1",
    "public",
    "none",
    "all",
    "user",
    "current_user",
    "session_user",
    "current_role",
    "caddy",
    "www-data",
    "ubuntu",
    "admin",
    "nobody",
    "daemon",
    "bin",
    "sys",
    "sync",
    "games",
    "man",
    "lp",
    "mail",
    "news",
    "uucp",
    "proxy",
    "backup",
    "list",
    "irc",
    "gnats",
    "syslog",
    "messagebus",
    "sshd",
    "_apt",
    "tss",
    "uuidd",
    "tcpdump",
    "landscape",
    "fwupd-refresh",
    "polkitd",
    "usbmux",
    "lxd",
    "dnsmasq",
    "pollinate",
];

/// Reserved for new sites only, because an older site may have one of them as its user or its database.
const RESERVED_FOR_NEW: &[&str] = &[
    "sokmo-sites",
    "sokmo-build",
    "mysql",
    "mariadb",
    "redis",
    "valkey",
    "nginx",
    // Groups that Ubuntu has: a new user cannot have the name of one.
    "adm",
    "tty",
    "disk",
    "kmem",
    "dialout",
    "fax",
    "voice",
    "cdrom",
    "floppy",
    "tape",
    "sudo",
    "audio",
    "dip",
    "operator",
    "src",
    "shadow",
    "utmp",
    "video",
    "sasl",
    "plugdev",
    "staff",
    "users",
    "nogroup",
    "input",
    "sgx",
    "kvm",
    "render",
    "netdev",
    "crontab",
    "docker",
    "ssl-cert",
];

/// The names that a new site cannot have, for its user and its database.
pub fn reserved_names() -> Vec<&'static str> {
    RESERVED_NAMES.iter().chain(RESERVED_FOR_NEW).copied().collect()
}

/// A name selectable for a new site.
pub fn is_friendly_name(name: &str) -> bool {
    name.len() >= 3
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && validate_user(name).is_ok()
        && !name.starts_with("pg_")
        && !name.starts_with("site_")
        && !name.starts_with("systemd-")
        && !RESERVED_NAMES.contains(&name)
        && !RESERVED_FOR_NEW.contains(&name)
}

/// Use the ASCII first label, leaving room for the numeric suffix.
pub fn suggest_name(domain: &str, taken: &[String], separator: &str) -> String {
    let label = domain.split('.').next().unwrap_or_default();
    let ascii = url::Host::parse(&format!("{label}.example"))
        .map(|host| host.to_string())
        .unwrap_or_default();
    let label = ascii.split('.').next().unwrap_or_default();
    let base = if label.len() < 3
        || !label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        || !label.starts_with(|c: char| c.is_ascii_lowercase())
        || ["systemd-", "site_", "pg_"].iter().any(|own| label.starts_with(own))
    {
        "app"
    } else {
        label
    };
    // Every name that begins with `site_` belongs to Sokmo.
    let separator = if base == "site" { "" } else { separator };
    for i in 1u64.. {
        let suffix = if i == 1 {
            String::new()
        } else {
            format!("{separator}{i}")
        };
        let candidate = format!("{}{suffix}", &base[..base.len().min(32 - suffix.len())]);
        if is_friendly_name(&candidate) && !taken.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// A managed account, including legacy numeric names. Registration checks ownership.
pub fn is_site_user(user: &str) -> bool {
    is_friendly_name(user)
        || RESERVED_FOR_NEW.contains(&user)
        || user
            .strip_prefix("site_")
            .is_some_and(|id| id.parse::<u64>().is_ok_and(|n| n > 0 && n.to_string() == id))
}

/// A site slug: `^[a-z0-9][a-z0-9-]{0,62}$`.
fn is_slug(slug: &str) -> bool {
    (1..=63).contains(&slug.len())
        && !slug.starts_with('-')
        && slug.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

fn validate_base_dir(dir: &str) -> Result<(), ValidationError> {
    let parts: Vec<&str> = dir.split('/').collect();
    // An absolute path splits into an empty first part, then at least two clean names.
    let ok = dir.len() <= 512
        && parts.len() >= 3
        && parts[0].is_empty()
        && parts[1..].iter().all(|part| is_safe_file_name(part));
    if ok {
        Ok(())
    } else {
        Err(ValidationError::BaseDir(dir.to_owned()))
    }
}

/// Whether `path` can be a site's health path.
pub fn validate_health_path(path: &str) -> Result<(), ValidationError> {
    let ok = path.starts_with('/')
        && path.len() <= 256
        && !path.split('/').any(|part| part == "..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~'));
    if ok {
        Ok(())
    } else {
        Err(ValidationError::HealthPath(path.to_owned()))
    }
}

/// Checks an artifact URL. Only `https` is allowed; `allow_file` admits `file://` for tests.
pub(crate) fn validate_artifact_url(raw: &str, allow_file: bool) -> Result<(), ValidationError> {
    if raw.len() > 8192 {
        return Err(ValidationError::ArtifactUrl("it is longer than 8192 characters"));
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ValidationError::ArtifactUrl("it holds spaces or control characters"));
    }
    let url = url::Url::parse(raw).map_err(|_| ValidationError::ArtifactUrl("it is not a URL"))?;
    match url.scheme() {
        "https" if url.host_str().is_some_and(|host| !host.is_empty()) => Ok(()),
        "file" if allow_file => Ok(()),
        _ => Err(ValidationError::ArtifactUrl("it must start with https://")),
    }
}

/// The URL without its query string or credentials, for showing in logs.
pub(crate) fn redact_url(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(mut url) => {
            let had_query = url.query().is_some();
            url.set_query(None);
            url.set_fragment(None);
            let _ = url.set_username("");
            let _ = url.set_password(None);
            let mut shown = url.to_string();
            if had_query {
                shown.push_str("?…");
            }
            shown
        }
        Err(_) => "(artifact URL)".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> SiteTarget {
        SiteTarget {
            domain: "example.com".into(),
            runtime: Runtime::Rust,
            php: None,
            php_settings: Default::default(),
            php_extensions: Default::default(),
            binary_name: "example-app".into(),
            id: 1,
            database: "site_1".into(),
            user: "site_1".into(),
            base_dir: "/home/site_1/example-com".into(),
            port: 8000,
            health_path: "/up".into(),
            aliases: Vec::new(),
            www_redirect: false,
            redirects: Vec::new(),
            arrival: Default::default(),
            protection: Default::default(),
            workers: Workers::default(),
        }
    }

    #[test]
    fn friendly_users_and_role_suggestions() {
        for name in reserved_names() {
            assert!(!is_friendly_name(name));
            // Also with one name gone, there is a next one.
            for separator in ["", "_"] {
                let first = suggest_name(name, &[], separator);
                assert_ne!(suggest_name(name, std::slice::from_ref(&first), separator), first);
            }
        }
        for name in RESERVED_FOR_NEW {
            assert!(is_site_user(name), "an older site can have {name}");
        }
        for name in [
            "systemd-resolve",
            "pg_monitor",
            "pg_custom",
            "current_user",
            "session_user",
            "current_role",
            "public",
            "all",
            "site_4",
            "site_foo",
            "ab",
            "1app",
            "_app",
            "-app",
            "Abc",
            "a.b",
            "abc\n",
            "a/b",
            "élève",
        ] {
            assert!(!is_friendly_name(name), "{name}");
        }
        assert!(is_friendly_name("a_1-z"));
        assert!(is_friendly_name(&"a".repeat(32)));
        assert!(!is_friendly_name(&"a".repeat(33)));
        assert_eq!(suggest_name("shop.example.com", &[], ""), "shop");
        assert_eq!(suggest_name("app.159-2-3-4.sslip.io", &[], ""), "app");
        assert_eq!(suggest_name("159-2-3-4.sslip.io", &[], ""), "app");
        assert_eq!(suggest_name("bücher.example", &[], ""), "xn--bcher-kva");
        assert_eq!(suggest_name("root.test", &[], ""), "root2");
        assert_eq!(suggest_name("shop.test", &["shop".into()], ""), "shop2");
        assert_eq!(suggest_name("shop.test", &["shop".into()], "_"), "shop_2");
        assert_eq!(suggest_name("shop_api", &["shop_api".into()], ""), "shop_api2");
        assert_eq!(suggest_name("site_shop", &[], ""), "app");
        assert_eq!(suggest_name("site", &["site".into()], "_"), "site2");
        assert_eq!(suggest_name("video", &[], ""), "video2");
        assert_eq!(suggest_name("sokmo-sites", &[], ""), "sokmo-sites2");
        assert_eq!(suggest_name("sokmo-build", &[], ""), "sokmo-build2");
        assert!(!is_friendly_name("mysql") && is_site_user("mysql"));
        assert_eq!(
            suggest_name(&"a".repeat(50), &["a".repeat(32)], ""),
            format!("{}2", "a".repeat(31))
        );
    }

    #[test]
    fn accepts_a_normal_site() {
        assert_eq!(site().validate(), Ok(()));
        assert_eq!(site().slug(), "example-com");
        assert_eq!(site().web_unit(), "example-com-web.service");
        assert_eq!(site().worker_template_unit(), "example-com-worker@.service");
        assert_eq!(site().worker_units(), ["example-com-worker@1.service"]);
        assert_eq!(SiteTarget::slug_for_domain("App.Example.com"), "app-example-com");
        let dotted = SiteTarget {
            user: "site_1".into(),
            base_dir: "/home/site_1/example.com".into(),
            ..site()
        };
        assert!(matches!(dotted.validate(), Err(ValidationError::Slug(_))));
        assert_eq!(site().health_url(), "https://example.com/up");
    }

    #[test]
    fn a_name_that_redirects_counts_like_an_alias() {
        let with = |aliases: usize, redirects: Vec<String>| SiteTarget {
            aliases: (0..aliases).map(|n| format!("a{n}.example.net")).collect(),
            redirects,
            www_redirect: true,
            ..site()
        };
        let ok = with(1, vec!["old.example.net".into()]);
        ok.validate().unwrap();
        let www = ok.redirect_from().unwrap();
        assert_eq!(
            ok.hostnames(),
            [ok.domain.as_str(), "a0.example.net", "old.example.net", www.as_str()]
        );
        for bad in [
            ok.domain.as_str(),
            www.as_str(),
            "a0.example.net",
            "*.example.net",
            "a b",
            "x.example.net {",
        ] {
            assert!(with(1, vec![bad.into()]).validate().is_err(), "{bad} passed");
        }
        assert!(with(MAX_ALIASES, vec!["old.example.net".into()]).validate().is_err());
    }

    #[test]
    fn checks_aliases_and_the_www_redirect() {
        let site = SiteTarget {
            aliases: vec!["example.net".into(), "shop.example.org".into()],
            www_redirect: true,
            ..site()
        };
        assert_eq!(site.validate(), Ok(()));
        assert_eq!(
            site.hostnames(),
            ["example.com", "example.net", "shop.example.org", "www.example.com"]
        );
        assert_eq!(www_counterpart("www.example.com"), "example.com");

        for alias in ["*.example.net", "example.net; id", "localhost", "Example.net", "*"] {
            let bad = SiteTarget {
                aliases: vec![alias.into()],
                ..site.clone()
            };
            assert!(
                matches!(bad.validate(), Err(ValidationError::Domain(_))),
                "{alias:?} passed"
            );
        }
        for aliases in [
            vec!["example.com"],
            vec!["www.example.com"],
            vec!["a.example.net", "a.example.net"],
        ] {
            let bad = SiteTarget {
                aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
                ..site.clone()
            };
            assert!(
                matches!(bad.validate(), Err(ValidationError::DuplicateDomain(_))),
                "{aliases:?} passed"
            );
        }
        let many = SiteTarget {
            aliases: (0..=MAX_ALIASES).map(|n| format!("a{n}.example.net")).collect(),
            ..site.clone()
        };
        assert_eq!(many.validate(), Err(ValidationError::TooManyAliases));
        // `www.com` has no apex to redirect to that is a domain with a dot.
        let apex_less = SiteTarget {
            domain: "www.com".into(),
            ..site
        };
        assert!(matches!(apex_less.validate(), Err(ValidationError::Domain(_))));
    }

    #[test]
    fn checks_workers_and_queues() {
        let site = SiteTarget {
            workers: Workers {
                count: 3,
                queues: vec!["high".into(), "default".into(), "orders.fifo".into()],
                horizon: false,
            },
            ..site()
        };
        assert_eq!(site.validate(), Ok(()));
        assert_eq!(site.workers.queue_args(), " --queue=high,default,orders.fifo");
        assert_eq!(Workers::default().queue_args(), "");
        assert_eq!(
            site.app_units(),
            [
                "example-com-web.service",
                "example-com-worker@1.service",
                "example-com-worker@2.service",
                "example-com-worker@3.service"
            ]
        );
        for count in [0, MAX_WORKERS + 1] {
            let bad = Workers {
                count,
                ..Workers::default()
            };
            assert_eq!(bad.validate(), Err(ValidationError::Workers(count)));
        }
        assert!(is_queue_name(&"q".repeat(MAX_QUEUE_NAME)));
        assert!(!is_queue_name(&"q".repeat(MAX_QUEUE_NAME + 1)));
        for queue in ["", "a,b", "redis:high", "%i", "-x", "a b", "$(id)", "high\n"] {
            let bad = Workers {
                count: 1,
                queues: vec![queue.into()],
                horizon: false,
            };
            assert!(
                matches!(bad.validate(), Err(ValidationError::Queue(_))),
                "{queue:?} passed"
            );
        }
        let repeated = Workers {
            count: 1,
            queues: vec!["high".into(), "high".into()],
            horizon: false,
        };
        assert!(matches!(repeated.validate(), Err(ValidationError::Queue(_))));
        let many = Workers {
            count: 1,
            queues: (0..=MAX_QUEUES).map(|n| format!("q{n}")).collect(),
            horizon: false,
        };
        assert_eq!(many.validate(), Err(ValidationError::TooManyQueues));
    }

    #[test]
    fn rejects_malicious_domains() {
        for domain in [
            "example.com; rm -rf /",
            "$(reboot).com",
            "Example.com",
            "example",
            "-x.com",
            "a..b",
            "exa mple.com",
            "example.com\n",
            "ex'ample.com",
            "",
        ] {
            let target = SiteTarget {
                domain: domain.into(),
                ..site()
            };
            assert!(
                matches!(target.validate(), Err(ValidationError::Domain(_))),
                "{domain:?} passed"
            );
        }
    }

    #[test]
    fn rejects_bad_paths_and_names() {
        for dir in [
            "relative/dir",
            "/",
            "/home",
            "/home/../etc",
            "/home/site_1/",
            "/home/so kmo/x",
            "/home/$HOME/x",
        ] {
            let target = SiteTarget {
                user: "site_1".into(),
                base_dir: dir.into(),
                ..site()
            };
            assert!(
                matches!(target.validate(), Err(ValidationError::BaseDir(_))),
                "{dir:?} passed"
            );
        }
        for name in ["", "..", ".hidden", "-rf", "a/b", "a;b", "a b", "$(id)"] {
            let target = SiteTarget {
                binary_name: name.into(),
                ..site()
            };
            assert!(
                matches!(target.validate(), Err(ValidationError::BinaryName(_))),
                "{name:?} passed"
            );
        }
        for path in ["up", "/up?x=1", "/../etc", "/up;id", "/up x", "/$(id)"] {
            let target = SiteTarget {
                health_path: path.into(),
                ..site()
            };
            assert!(
                matches!(target.validate(), Err(ValidationError::HealthPath(_))),
                "{path:?} passed"
            );
        }
        let low_port = SiteTarget { port: 80, ..site() };
        assert_eq!(low_port.validate(), Err(ValidationError::Port(80)));
    }

    #[test]
    fn rejects_bad_shas_and_urls() {
        for sha in ["", "abc", "ABCDEF1", "abc123g", "abc1234; id", "../../../etc"] {
            assert!(validate_sha(sha).is_err(), "{sha:?} passed");
        }
        assert!(validate_sha("0123456789abcdef0123456789abcdef01234567").is_ok());
        for url in [
            "http://example.com/a.zip",
            "file:///etc/passwd",
            "ftp://x/y",
            "https://",
            "https://x/a b",
            "-o/tmp/x",
        ] {
            let release = Release {
                sha: "abcdef1".into(),
                artifact_url: Some(url.into()),
                build_id: None,
                artifact_sha256: None,
            };
            assert!(
                matches!(release.validate(), Err(ValidationError::ArtifactUrl(_))),
                "{url:?} passed"
            );
        }
    }

    #[test]
    fn rejects_bad_servers() {
        let server = ServerTarget {
            host: "203.0.113.10".into(),
            port: 22,
            user: "root".into(),
            key_path: "/tmp/key".into(),
            web_server: WebServer::Caddy,
        };
        assert_eq!(server.validate(), Ok(()));
        for host in ["-oProxyCommand=id", "a b", "host;id", ""] {
            let bad = ServerTarget {
                host: host.into(),
                ..server.clone()
            };
            assert!(bad.validate().is_err(), "{host:?} passed");
        }
        for user in ["Root", "-l", "a b", "root@x", ""] {
            let bad = ServerTarget {
                user: user.into(),
                ..server.clone()
            };
            assert!(bad.validate().is_err(), "{user:?} passed");
        }
        let relative = ServerTarget {
            key_path: "key".into(),
            ..server.clone()
        };
        assert_eq!(relative.validate(), Err(ValidationError::KeyPath));
        assert!(
            ServerTarget {
                host: "2001:db8::1".into(),
                ..server
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn only_a_known_language_and_a_plain_version_count_as_built_with() {
        for text in [
            "Go 1.27.1",
            "Go 1.27",
            "Go 1.28rc1",
            "Rust 1.100.1",
            "Rust 1.95.0-nightly",
            "Rust 1.95.0-beta.3",
            "PHP 8.5.14",
            "PHP 8.6.0RC1",
        ] {
            assert_eq!(parse_built_with(text), Some(text));
        }
        for text in [
            "",
            "Go",
            "Go ",
            "Go 1",
            "Go 1.",
            "Go .1",
            "Go 1..2",
            "Go 1.2.3.4",
            "Go 12345.1",
            "Go  1.27.1",
            " Go 1.27.1",
            "Go 1.27.1 ",
            "Go 1.27.1\n",
            "go 1.27.1",
            "Zig 0.15.1",
            "Go 1.27.1-",
            "Go 1.27.1--x",
            "Go 1.27.1-rc.",
            "Go 1.27.1$(id)",
            "Go 1.27.1;id",
            "Go 1.27.1<b>",
            "Go \u{661}.\u{662}",
            "Go 1.27.1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert_eq!(parse_built_with(text), None, "{text:?} passed");
        }
    }

    #[test]
    fn redacts_signed_urls() {
        let shown = redact_url("https://user:pw@example.com/a.zip?sig=secret");
        assert_eq!(shown, "https://example.com/a.zip?…");
        let release = Release {
            sha: "abcdef1".into(),
            artifact_url: Some("https://x.test/a?sig=secret".into()),
            build_id: None,
            artifact_sha256: None,
        };
        assert!(!format!("{release:?}").contains("secret"));
    }
}
