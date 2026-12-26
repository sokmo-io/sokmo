//! Protection of a site: the web server refuses pages that only scanners ask for, and visitors who send too
//! many requests. The panel says what a site has, and the agent writes it into the site's file. See
//! `docs/decisions/0033-protection.md`.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::HELPER;
use crate::arrival::Network;
use crate::known::{self, Known};
use crate::runner::RemoteCommand;

/// The first agent that knows this.
pub const PROTECTION_AGENT: (u64, u64, u64) = (0, 16, 0);
/// What the limit for sign-ins can be, in requests a minute. Nginx needs shared memory for each number, so
/// it cannot be any.
pub const SIGN_IN_STEPS: [u32; 8] = [3, 5, 10, 15, 20, 30, 45, 60];
/// The same for the whole site.
pub const SITE_STEPS: [u32; 8] = [60, 120, 300, 600, 1200, 2000, 3000, 6000];
/// The most addresses and paths that a site can allow, together.
pub const MAX_ALLOWED: usize = 50;
/// For how many days a server keeps what it refused.
pub const SEEN_DAYS: u64 = 14;
/// The most rows that a server keeps for a site.
pub const MOST_ROWS: usize = 1_000;
/// Several times what 20 sites with every row full answer.
pub const ANSWER_LIMIT: usize = 4 * 1024 * 1024;

/// In the last line of what the agent says when it refuses a change of a site, because the settings that it
/// had are damaged or gone. The panel then sends them again.
pub const SETTINGS_LOST: &str = "protection settings of site";

const LONGEST_PATH: usize = 100;
const LONGEST_SHOWN: usize = 120;

/// What a protected site does with a request that it would refuse.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Nothing is checked.
    #[default]
    Off,
    /// It is counted, and goes on.
    Watch,
    /// It is refused.
    On,
}

/// Why a request is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// A page of WordPress.
    Wordpress,
    /// A file such as `.env`.
    SecretFiles,
    /// A program to look into databases.
    DatabaseTools,
    /// Too many sign-ins from one visitor.
    SignIn,
    /// Too many requests from one visitor.
    Site,
    /// A file that is something else than it says.
    Uploads,
}

impl Check {
    /// The pages that only scanners ask for.
    pub const PAGES: [Self; 3] = [Self::Wordpress, Self::SecretFiles, Self::DatabaseTools];
    /// Every check.
    pub const ALL: [Self; 6] = [
        Self::Wordpress,
        Self::SecretFiles,
        Self::DatabaseTools,
        Self::SignIn,
        Self::Site,
        Self::Uploads,
    ];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wordpress => "wordpress",
            Self::SecretFiles => "secret_files",
            Self::DatabaseTools => "database_tools",
            Self::SignIn => "sign_in",
            Self::Site => "site",
            Self::Uploads => "uploads",
        }
    }

    /// The paths of a kind of page, without a difference between large and small letters. Both web servers
    /// read it, and [`page`] says the same.
    pub(crate) fn pattern(self) -> Option<&'static str> {
        match self {
            Self::Wordpress => Some(r"^/(wp-login\.php|xmlrpc\.php|wp-admin|wp-includes)(/|$)"),
            Self::SecretFiles => Some(r"/\.(env([._-][^/]*)?|git|svn|ssh|aws)(/|$)"),
            Self::DatabaseTools => Some(r"^/(phpmyadmin|adminer|adminer\.php)(/|$)"),
            Self::SignIn | Self::Site | Self::Uploads => None,
        }
    }
}

/// Which kind of page a path is. A path that is none is no page of a scanner.
pub fn page(path: &str) -> Option<Check> {
    let path = path.to_ascii_lowercase();
    let mut parts = path.split('/').skip(1);
    let first = parts.next()?;
    if ["wp-login.php", "xmlrpc.php", "wp-admin", "wp-includes"].contains(&first) {
        return Some(Check::Wordpress);
    }
    if ["phpmyadmin", "adminer", "adminer.php"].contains(&first) {
        return Some(Check::DatabaseTools);
    }
    let secret = |part: &str| {
        [".git", ".svn", ".ssh", ".aws"].contains(&part)
            || part
                .strip_prefix(".env")
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '_', '-']))
    };
    std::iter::once(first)
        .chain(parts)
        .any(secret)
        .then_some(Check::SecretFiles)
}

/// Whether the web server refuses this path of a PHP site also without protection.
pub fn always_refused(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let script = |part: &str| {
        let Some((_, ending)) = part.rsplit_once('.') else {
            return false;
        };
        let digit = ending
            .strip_prefix("php")
            .is_some_and(|rest| rest.len() <= 1 && rest.bytes().all(|b| b.is_ascii_digit()));
        digit || ["phps", "pht", "phtml", "phar"].contains(&ending)
    };
    path.split('/').any(|part| part.starts_with('.') || script(part)) && !path.starts_with("/.well-known/")
}

/// Everything that a server has to know about the protection of one site.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protection {
    /// What happens to a request that a check finds.
    pub mode: Mode,
    /// The kinds of pages that are checked. A kind that the app has itself is not in here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Check>,
    /// Where the site's health is checked, when that is not `/up`. It never uses up a visitor's limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_path: Option<String>,
    /// The limit for sign-ins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignInLimit>,
    /// The limit for everything that reaches the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<SiteLimit>,
    /// The check of files that visitors send, and of those that visitors open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploads: Option<Uploads>,
}

/// What is checked about the files of visitors.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Uploads {
    /// PHP looks at a file before the app gets it. Only a PHP site can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arrive: bool,
    /// The web server lets a browser run no scripts in a file below `/storage`. Only with [`Mode::On`]: there is
    /// nothing to count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Pages that take scripts. With `/*` at the end, everything below them too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

/// How often one visitor may try to sign in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInLimit {
    /// Where the form goes to. Only `POST` counts.
    pub path: String,
    /// One of [`SIGN_IN_STEPS`].
    pub per_minute: u32,
    /// It only counts, also when everything else refuses.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_watches: bool,
    /// Who has no limit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<Network>,
}

/// How many requests of one visitor reach the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteLimit {
    /// One of [`SITE_STEPS`].
    pub per_minute: u32,
    /// Who has no limit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<Network>,
    /// Pages without a limit. With `/*` at the end, everything below them too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

/// Why the settings cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtectionError {
    /// Not one of the steps.
    #[error("{0} a minute is not one of the limits")]
    Step(u32),
    /// A limit where a kind of page belongs, or the same one twice.
    #[error("The kinds of pages are wrong")]
    Pages,
    /// The sign-in is at another kind of path.
    #[error("{0:?} is not a path such as /login")]
    SignInPath(String),
    /// The page is another kind of path.
    #[error("{0:?} is not a path such as /invoices/*")]
    Path(String),
    /// The health check is at another kind of path.
    #[error("{0:?} is not a path such as /up")]
    HealthPath(String),
    /// More than [`MAX_ALLOWED`].
    #[error("At most 50 can be allowed")]
    TooMany,
}

impl Protection {
    /// Checks every value. They go into a file of the web server.
    pub fn validate(&self) -> Result<(), ProtectionError> {
        for (index, kind) in self.pages.iter().enumerate() {
            if kind.pattern().is_none() || self.pages[..index].contains(kind) {
                return Err(ProtectionError::Pages);
            }
        }
        if let Some(path) = &self.health_path
            && crate::target::validate_health_path(path).is_err()
        {
            return Err(ProtectionError::HealthPath(path.chars().take(60).collect()));
        }
        let mut allowed = 0;
        if let Some(limit) = &self.sign_in {
            if !SIGN_IN_STEPS.contains(&limit.per_minute) {
                return Err(ProtectionError::Step(limit.per_minute));
            }
            if !is_sign_in_path(&limit.path) {
                return Err(ProtectionError::SignInPath(limit.path.chars().take(60).collect()));
            }
            allowed += limit.allowed.len();
        }
        if let Some(limit) = &self.site {
            if !SITE_STEPS.contains(&limit.per_minute) {
                return Err(ProtectionError::Step(limit.per_minute));
            }
            if let Some(path) = limit.paths.iter().find(|path| !is_allowed_path(path)) {
                return Err(ProtectionError::Path(path.chars().take(60).collect()));
            }
            allowed += limit.allowed.len() + limit.paths.len();
        }
        if let Some(uploads) = &self.uploads {
            if let Some(path) = uploads.paths.iter().find(|path| !is_allowed_path(path)) {
                return Err(ProtectionError::Path(path.chars().take(60).collect()));
            }
            allowed += uploads.paths.len();
        }
        if allowed > MAX_ALLOWED {
            return Err(ProtectionError::TooMany);
        }
        Ok(())
    }

    /// Whether anything is checked. Without, a site's files are the same as before there was protection.
    pub fn is_active(&self) -> bool {
        self.for_web_server() || self.checks_uploads()
    }

    /// Whether the web server has anything to do for it.
    pub fn for_web_server(&self) -> bool {
        let refuses = !self.pages.is_empty() || self.sign_in.is_some() || self.site.is_some();
        (self.mode != Mode::Off && refuses) || self.opens_without_scripts()
    }

    /// Whether PHP looks at files that arrive.
    pub fn checks_uploads(&self) -> bool {
        self.mode != Mode::Off && self.uploads.as_ref().is_some_and(|uploads| uploads.arrive)
    }

    /// Whether a file of a visitor opens without scripts.
    pub fn opens_without_scripts(&self) -> bool {
        self.mode == Mode::On && self.uploads.as_ref().is_some_and(|uploads| uploads.open)
    }
}

/// Whether a sign-in form can go here. On a PHP site such a path reaches the app.
pub fn is_sign_in_path(path: &str) -> bool {
    path.len() > 1 && is_plain_path(path) && !path.ends_with('/') && !always_refused(path)
}

/// Whether this can be a page without a limit: `/invoices`, or `/invoices/*` with everything below.
pub fn is_allowed_path(path: &str) -> bool {
    let page = path.strip_suffix("/*").unwrap_or(path);
    is_plain_path(page) && !page.ends_with('/')
}

/// Only characters that mean the same in a path, in a pattern once `.` is escaped, and in the files of
/// both web servers.
fn is_plain_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= LONGEST_PATH
        && !path.contains("//")
        && !path.split('/').any(|part| part == "." || part == "..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~'))
}

/// Who counts as one visitor: an IPv4 address, or the /64 that an IPv6 address is in. Everybody at home
/// has a whole /64.
pub fn visitor(address: IpAddr) -> Option<Network> {
    match address.to_canonical() {
        IpAddr::V4(v4) => Network::parse(&v4.to_string()).ok(),
        IpAddr::V6(v6) => Network::parse(&format!("{v6}/64")).ok(),
    }
}

/// A path as people may see it. It comes from a stranger, so it can hold anything: what stands behind `?`
/// is left out, a long random part becomes `…`, and nothing in it can break a line or turn the text round.
pub fn shown_path(raw: &[u8]) -> String {
    let end = raw.iter().position(|b| matches!(b, b'?' | b'#')).unwrap_or(raw.len());
    let decoded = decoded(&raw[..end.min(8 * 1024)]);
    let text: String = String::from_utf8_lossy(&decoded)
        .chars()
        .filter(|c| !unseen(*c))
        .collect();
    let mut shown = String::new();
    for part in text.split('/').filter(|part| !part.is_empty()) {
        shown.push('/');
        shown.push_str(if is_random(part) { "…" } else { part });
    }
    if shown.is_empty() {
        return "/".into();
    }
    if text.ends_with('/') {
        shown.push('/');
    }
    if shown.chars().count() > LONGEST_SHOWN {
        shown = shown.chars().take(LONGEST_SHOWN - 1).collect();
        shown.push('…');
    }
    shown
}

fn decoded(raw: &[u8]) -> Vec<u8> {
    let digit = |at: usize| raw.get(at).and_then(|b| char::from(*b).to_digit(16));
    let mut out = Vec::with_capacity(raw.len());
    let mut at = 0;
    while let Some(byte) = raw.get(at) {
        if *byte == b'%'
            && let (Some(high), Some(low)) = (digit(at + 1), digit(at + 2))
            && let Ok(byte) = u8::try_from(high * 16 + low)
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(*byte);
            at += 1;
        }
    }
    out
}

/// Characters that nobody sees, or that change the direction of the text after them.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// A key, such as the one in a link to a new password. It must not stand in a list that others read.
fn is_random(part: &str) -> bool {
    let long = |least: usize, digits: bool| {
        part.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|run| run.len() >= least && (!digits || run.bytes().any(|b| b.is_ascii_digit())))
    };
    let uuid = part.len() == 36 && part.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    uuid || long(16, true) || long(24, false) || part.chars().count() > 60
}

/// Gives a site its protection. The agent puts back what was there when the web server refuses it. All
/// commands here need [`PROTECTION_AGENT`].
pub fn apply(site: u64, protection: &Protection) -> Result<RemoteCommand, ProtectionError> {
    protection.validate()?;
    Ok(RemoteCommand {
        key: "protection.apply".into(),
        script: format!("{HELPER} protection apply {site}"),
        display: format!("Set the protection of site {site}"),
        stdin: Some(serde_json::to_vec(protection).unwrap_or_default()),
        timeout: Duration::from_secs(180),
    })
}

/// Asks for the numbers of every site since then, in seconds since 1970.
pub fn sums(since: u64) -> RemoteCommand {
    RemoteCommand {
        key: "protection.sums".into(),
        script: format!("{HELPER} protection sums {since}"),
        display: "Read how much was refused".into(),
        stdin: None,
        timeout: Duration::from_secs(60),
    }
}

/// Asks who was refused at this site.
pub fn seen(site: u64) -> RemoteCommand {
    RemoteCommand {
        key: "protection.seen".into(),
        script: format!("{HELPER} protection seen {site}"),
        display: format!("Read what site {site} refused"),
        stdin: None,
        timeout: Duration::from_secs(20),
    }
}

/// What `protection sums` answers: numbers for each hour, and never an address.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sums {
    /// When the server counted, in seconds since 1970.
    pub read_at: u64,
    /// Every site that is protected, also one with nothing to tell.
    pub sites: Vec<SiteSums>,
}

/// One site in [`Sums`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteSums {
    /// The site's id.
    pub site: u64,
    /// By the start of the hour, in seconds since 1970. Only hours with something in them.
    pub hours: BTreeMap<u64, Hour>,
    /// The app has a file of its own that PHP loads before each request, so nobody looks at what arrives.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_prepend: bool,
    /// The server cannot keep the file that looks at what arrives, so PHP goes without it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_file: bool,
}

/// One hour of a site.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "HeardHour")]
pub struct Hour {
    /// Requests that reached PHP. `None` when nobody counts them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub through: Option<u64>,
    /// Requests that were refused, or would be.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<Check, u64>,
    /// From how many visitors those came. At least so many, when the list was full.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub visitors: BTreeMap<Check, u64>,
    /// The files that the app got. Those that it did not get, or would not, are in `refused`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Files>,
    /// A newer agent counted something that the reader did not know. It is in none of these numbers.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unknown: bool,
}

/// An [`Hour`] as it arrives.
#[derive(Default, Deserialize)]
#[serde(default)]
struct HeardHour {
    through: Option<u64>,
    refused: BTreeMap<String, serde_json::Value>,
    visitors: BTreeMap<String, serde_json::Value>,
    files: Option<Files>,
    unknown: bool,
}

impl From<HeardHour> for Hour {
    fn from(heard: HeardHour) -> Self {
        let (refused, more) = known::map(heard.refused);
        let (visitors, others) = known::map(heard.visitors);
        Self {
            through: heard.through,
            refused,
            visitors,
            files: heard.files,
            unknown: heard.unknown || more || others,
        }
    }
}

/// Files that visitors sent and the app got. No file is in two of these.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    /// Nothing was wrong with them.
    pub reached: u64,
    /// SVG, HTML and XML: a browser can run scripts in them.
    pub scripts: u64,
    /// The check itself failed.
    pub unchecked: u64,
    /// Some lines were lost, so all numbers are at least these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_least: bool,
}

/// Why a file was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Its name ends like a script.
    Script,
    /// A picture with PHP code in it.
    CodeInPicture,
    /// It says that it is a picture, and is none.
    NoPicture,
    /// `.htaccess` and others that change how a server works. It is never allowed.
    ServerFile,
}

/// One refused file. Its name and what is in it stay unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedFile {
    /// In seconds since 1970.
    pub at: u64,
    /// Why.
    pub why: Refusal,
    /// The ending of its name: empty without one, and `other` for one that Sokmo does not know.
    pub says: String,
    /// In bytes.
    pub size: u64,
    /// Where it was sent to. See [`shown_path`].
    pub path: String,
    /// See [`visitor`].
    pub address: Network,
    /// Whether it was refused, or only would have been. `None` from before the agent noted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<bool>,
    /// The visitor wrote the address in another way than `path` shows it, such as `%2F` for `/`. No allowed page is
    /// this one then. An older agent does not say it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub never: bool,
}

/// How many refused files a server keeps one by one. All of them are in the rows.
pub const MOST_FILES: usize = 20;

/// What `protection seen` answers for one site. The panel shows it and never saves it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// When the server counted, in seconds since 1970.
    pub read_at: u64,
    /// Rows or lines were lost, so the numbers are at least these.
    pub cut: bool,
    /// The oldest first.
    pub rows: Known<Row>,
    /// The newest [`MOST_FILES`] refused files, the oldest first.
    #[serde(default, skip_serializing_if = "known::is_empty")]
    pub files: Known<RefusedFile>,
}

/// The same request from the same visitor within five minutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// The start of the five minutes, in seconds since 1970.
    pub at: u64,
    /// Why it was refused.
    pub check: Check,
    /// See [`shown_path`].
    pub path: String,
    /// See [`visitor`].
    pub address: Network,
    /// How many.
    pub count: u64,
    /// How many in the busiest minute.
    pub most: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Protection {
        Protection {
            mode: Mode::On,
            pages: Check::PAGES.into(),
            health_path: None,
            sign_in: Some(SignInLimit {
                path: "/login".into(),
                per_minute: 5,
                only_watches: false,
                allowed: vec!["203.0.113.80/32".parse().unwrap()],
            }),
            site: Some(SiteLimit {
                per_minute: 300,
                allowed: Vec::new(),
                paths: vec!["/invoices/*".into()],
            }),
            uploads: None,
        }
    }

    #[test]
    fn a_page_of_a_scanner_is_known_by_its_kind() {
        for (path, kind) in [
            ("/wp-login.php", Some(Check::Wordpress)),
            ("/WP-Admin/setup.php", Some(Check::Wordpress)),
            ("/xmlrpc.php", Some(Check::Wordpress)),
            ("/.env", Some(Check::SecretFiles)),
            ("/api/.env.production", Some(Check::SecretFiles)),
            ("/.git/config", Some(Check::SecretFiles)),
            ("/phpMyAdmin/index.php", Some(Check::DatabaseTools)),
            ("/adminer.php", Some(Check::DatabaseTools)),
            ("/", None),
            ("/login", None),
            ("/up", None),
            ("/.well-known/acme-challenge/token", None),
            ("/wp-login", None),
            ("/wp-administration", None),
            ("/blog/wp-login.php-explained", None),
            ("/.environment", None),
            ("/.github", None),
            ("/wp-content/uploads/logo.png", None),
        ] {
            assert_eq!(page(path), kind, "{path}");
        }
    }

    #[test]
    fn a_php_site_never_had_these() {
        for path in ["/wp-login.php", "/.env", "/shell.PHP7/x", "/a.phtml"] {
            assert!(always_refused(path), "{path}");
        }
        for path in [
            "/wp-admin",
            "/phpmyadmin",
            "/.well-known/security.txt",
            "/php",
            "/a.php55x",
        ] {
            assert!(!always_refused(path), "{path}");
        }
    }

    #[test]
    fn only_values_that_a_web_server_can_read_pass() {
        assert_eq!(limits().validate(), Ok(()));
        for path in [
            "", "/", "login", "/login/", "/a b", "/a;", "/a{", "/a\"", "/a$b", "/../a", "/a//b", "/x.php", "/.env",
            "/ä", "/a\n",
        ] {
            let mut bad = limits();
            bad.sign_in.as_mut().unwrap().path = path.into();
            assert!(
                matches!(bad.validate(), Err(ProtectionError::SignInPath(_))),
                "{path:?}"
            );
        }
        for path in [
            "",
            "/",
            "/*",
            "invoices/*",
            "/a*",
            "/*/a",
            "/a/**",
            "/a|b",
            "/(a)",
            "/a/;/*",
        ] {
            let mut bad = limits();
            bad.site.as_mut().unwrap().paths = vec![path.into()];
            assert!(matches!(bad.validate(), Err(ProtectionError::Path(_))), "{path:?}");
        }
        for per_minute in [0, 4, 61, 300] {
            let mut bad = limits();
            bad.sign_in.as_mut().unwrap().per_minute = per_minute;
            assert_eq!(bad.validate(), Err(ProtectionError::Step(per_minute)));
        }
        for pages in [vec![Check::Site], vec![Check::Wordpress, Check::Wordpress]] {
            assert_eq!(Protection { pages, ..limits() }.validate(), Err(ProtectionError::Pages));
        }
        let mut many = limits();
        many.site.as_mut().unwrap().paths = vec!["/a".into(); MAX_ALLOWED];
        assert_eq!(many.validate(), Err(ProtectionError::TooMany));
    }

    #[test]
    fn an_address_on_the_wire_is_in_its_normal_form() {
        let with = |address: &str| serde_json::json!({ "mode": "on", "sign_in": { "path": "/login", "per_minute": 5, "allowed": [address] } });
        assert!(serde_json::from_value::<Protection>(with("203.0.113.80/32")).is_ok());
        for address in ["203.0.113.80", "203.0.113.80/24", "2001:DB8::/64", "1;} 2", ""] {
            assert!(
                serde_json::from_value::<Protection>(with(address)).is_err(),
                "{address:?}"
            );
        }
    }

    #[test]
    fn nothing_to_check_is_the_same_as_off() {
        assert!(limits().is_active());
        let nothing = Protection {
            mode: Mode::On,
            ..Protection::default()
        };
        assert!(!nothing.is_active());
        assert!(
            !Protection {
                mode: Mode::Off,
                ..limits()
            }
            .is_active()
        );
    }

    #[test]
    fn files_are_checked_without_the_web_server_and_open_safely_only_when_it_is_on() {
        let with = |mode, arrive, open| Protection {
            mode,
            uploads: Some(Uploads {
                arrive,
                open,
                paths: Vec::new(),
            }),
            ..Protection::default()
        };
        for (mode, arrive, open, active, web_server, checks) in [
            (Mode::Off, true, true, false, false, false),
            (Mode::Watch, true, true, true, false, true),
            (Mode::Watch, false, true, false, false, false),
            (Mode::On, true, false, true, false, true),
            (Mode::On, false, true, true, true, false),
            (Mode::On, false, false, false, false, false),
        ] {
            let found = with(mode, arrive, open);
            assert_eq!(
                (found.is_active(), found.for_web_server(), found.checks_uploads()),
                (active, web_server, checks),
                "{found:?}"
            );
        }
        let mut bad = with(Mode::On, true, true);
        bad.uploads.as_mut().unwrap().paths = vec!["/a'b".into()];
        assert!(matches!(bad.validate(), Err(ProtectionError::Path(_))));
        bad.uploads.as_mut().unwrap().paths = vec!["/a".into(); MAX_ALLOWED + 1];
        assert_eq!(bad.validate(), Err(ProtectionError::TooMany));
    }

    #[test]
    fn a_visitor_with_ipv6_is_a_whole_network() {
        let of = |address: &str| visitor(address.parse().unwrap()).unwrap().short();
        assert_eq!(of("203.0.113.24"), "203.0.113.24");
        assert_eq!(of("::ffff:203.0.113.24"), "203.0.113.24");
        assert_eq!(of("2001:db8:4f::9:1"), "2001:db8:4f::/64");
    }

    #[test]
    fn a_path_of_a_stranger_is_safe_to_show() {
        for (raw, shown) in [
            (&b"/login?email=a@example.com"[..], "/login"),
            (b"/", "/"),
            (b"", "/"),
            (b"//a//b/", "/a/b/"),
            (b"/%77p-login.php", "/wp-login.php"),
            (b"/a%0d%0aSet-Cookie:x", "/aSet-Cookie:x"),
            (b"/a\nb\x1b[31m", "/ab[31m"),
            (b"/a%e2%80%aeb", "/ab"),
            (b"/\xff\xfe", "/\u{fffd}\u{fffd}"),
            (b"/%zz%4", "/%zz%4"),
            (b"/reset-password/8f3kd92mslq0vnxz71", "/reset-password/…"),
            (b"/orders/0b8c0c1e-7f0a-4c55-9d6e-0d2f6f0a1b2c", "/orders/…"),
            (
                b"/blog/10-ways-to-write-a-good-letter",
                "/blog/10-ways-to-write-a-good-letter",
            ),
        ] {
            assert_eq!(shown_path(raw), shown, "{:?}", String::from_utf8_lossy(raw));
        }
        let long = "/ab.".repeat(20_000);
        let shown = shown_path(long.as_bytes());
        assert_eq!(shown.chars().count(), LONGEST_SHOWN);
        assert!(shown.ends_with('…'));
    }
}
