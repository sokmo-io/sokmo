//! Protection of a site: the web server refuses pages that only scanners ask for, and visitors who send too
//! many requests. The panel says what a site has, and the agent writes it into the site's file. See
//! `docs/decisions/0033-protection.md`.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::HELPER;
use crate::arrival::Network;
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
}

impl Check {
    /// The pages that only scanners ask for.
    pub const PAGES: [Self; 3] = [Self::Wordpress, Self::SecretFiles, Self::DatabaseTools];
    /// Every check.
    pub const ALL: [Self; 5] = [
        Self::Wordpress,
        Self::SecretFiles,
        Self::DatabaseTools,
        Self::SignIn,
        Self::Site,
    ];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wordpress => "wordpress",
            Self::SecretFiles => "secret_files",
            Self::DatabaseTools => "database_tools",
            Self::SignIn => "sign_in",
            Self::Site => "site",
        }
    }

    /// The paths of a kind of page, without a difference between large and small letters. Both web servers
    /// read it, and [`page`] says the same.
    pub(crate) fn pattern(self) -> Option<&'static str> {
        match self {
            Self::Wordpress => Some(r"^/(wp-login\.php|xmlrpc\.php|wp-admin|wp-includes)(/|$)"),
            Self::SecretFiles => Some(r"/\.(env([._-][^/]*)?|git|svn|ssh|aws)(/|$)"),
            Self::DatabaseTools => Some(r"^/(phpmyadmin|adminer|adminer\.php)(/|$)"),
            Self::SignIn | Self::Site => None,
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
        if allowed > MAX_ALLOWED {
            return Err(ProtectionError::TooMany);
        }
        Ok(())
    }

    /// Whether the web server has anything to do for it. Without, a site's file is the same as before
    /// there was protection.
    pub fn is_active(&self) -> bool {
        self.mode != Mode::Off && (!self.pages.is_empty() || self.sign_in.is_some() || self.site.is_some())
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
}

/// One hour of a site.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hour {
    /// Requests that reached PHP. `None` when nobody counts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<u64>,
    /// Requests that were refused, or would be.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<Check, u64>,
    /// From how many visitors those came. At least so many, when the list was full.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub visitors: BTreeMap<Check, u64>,
}

/// What `protection seen` answers for one site. The panel shows it and never saves it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// When the server counted, in seconds since 1970.
    pub read_at: u64,
    /// Rows or lines were lost, so the numbers are at least these.
    pub cut: bool,
    /// The oldest first.
    pub rows: Vec<Row>,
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
