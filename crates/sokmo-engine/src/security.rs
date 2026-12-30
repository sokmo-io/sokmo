//! What a server says about its own safety, and the rules that compare it with what the server needs.
//!
//! The agent gives facts and no judgement, so a rule can change without a new agent. Every part of the
//! facts can be missing on its own: then the server could not read it, and no rule may call it fine.

mod checks;
mod network;
mod rules;

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::RemoteCommand;
use crate::agent::HELPER;
use crate::php::Day;

pub use checks::{Check, Group, Source};
pub use network::Reach;
pub use rules::{
    BackupState, Checked, Finding, KeyMemory, Kind, Needs, Page, Seen, SiteBackup, SiteNeeds, State, Step, UpdateNeeds,
    Version, judge,
};

/// The first agent that knows [`look`].
pub const SECURITY_AGENT: (u64, u64, u64) = (0, 15, 0);

/// The last day of Ubuntu's own fixes, from <https://ubuntu.com/about/release-cycle>.
pub fn ubuntu_until(version: &str) -> Option<Day> {
    match version {
        "24.04" => Some((2029, 5, 31)),
        "26.04" => Some((2031, 5, 31)),
        _ => None,
    }
}

/// Asks for all facts. Key uses are read from the log since then. The certificates cost a connection for
/// each name, so they are asked for less often.
pub fn look(since: i64, certificates: bool) -> RemoteCommand {
    let more = if certificates { " certificates" } else { "" };
    RemoteCommand {
        key: "server.security".into(),
        script: format!("{HELPER} security look {since}{more}"),
        display: "look at the security of the server".into(),
        stdin: None,
        timeout: Duration::from_secs(90),
    }
}

/// The answer of `security look`. `None` is a part that could not be read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityFacts {
    /// The server's clock, in Unix seconds. All other times are by the same clock.
    pub now: i64,
    /// What sshd accepts.
    pub sign_in: Option<SignIn>,
    /// Every key that opens an account.
    pub keys: Option<Vec<KeyFact>>,
    /// The last sign-in with each key since the asked time.
    pub key_uses: Option<Vec<KeyUse>>,
    /// Who may do everything.
    pub full_rights: Option<Vec<FullRights>>,
    /// What listens for connections.
    pub listeners: Option<Vec<Listener>>,
    /// The server's own firewall.
    pub firewall: Option<Firewall>,
    /// fail2ban.
    pub blocking: Option<Blocking>,
    /// Whether Ubuntu installs security updates by itself.
    pub automatic_updates: Option<bool>,
    /// Whether a restart waits.
    pub restart: Option<Restart>,
    /// Who can read the files of each site.
    pub sites: Option<Vec<SiteFacts>>,
    /// What each name answers with. Only when it was asked for.
    pub certificates: Option<Vec<Certificate>>,
}

/// What sshd accepts, from `sshd -T`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignIn {
    /// The ports it is told to use.
    pub ports: Vec<u16>,
    /// It holds back an address after wrong sign-ins by itself, as OpenSSH 9.8 and later can.
    pub penalties: bool,
    /// Users that stand for all: root, the agent's, one site's and each other user with a shell.
    pub users: Vec<UserSignIn>,
}

/// The settings that count for one user, with every `Match` rule.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSignIn {
    /// The account.
    pub user: String,
    /// `PasswordAuthentication`.
    pub password: bool,
    /// `KbdInteractiveAuthentication` together with `UsePAM`, which also asks for the password.
    pub keyboard: bool,
    /// `PermitRootLogin`, only for root.
    pub root: Option<String>,
    /// `AuthenticationMethods`, when it is not `any`.
    pub methods: Option<String>,
}

/// A key in one of the files that sshd reads. Never the key itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyFact {
    /// Whom it signs in.
    pub user: String,
    /// `SHA256:...`, as `ssh-keygen -l` prints it.
    pub fingerprint: String,
    /// Such as `ssh-ed25519`.
    pub kind: String,
    /// What the line says after the key.
    pub comment: String,
    /// The file.
    pub file: String,
}

/// The newest sign-in with a key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyUse {
    /// See [`KeyFact::fingerprint`].
    pub fingerprint: String,
    /// In Unix seconds.
    pub at: i64,
}

/// A user who may do everything.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FullRights {
    /// The account. `ALL` when a rule names everyone.
    pub user: String,
    /// Why.
    pub through: Vec<Through>,
}

/// What gives full rights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Through {
    /// It has the user ID 0, as root.
    UserId,
    /// A group such as `sudo`, or `docker`, whose members can start anything as root.
    Group(String),
    /// A rule for sudo in this file.
    File(String),
    /// Something that only a newer agent knows, as it says it.
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

/// A program that waits for connections, or for packets on UDP.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listener {
    /// UDP, not TCP.
    pub udp: bool,
    /// Without brackets. `*` for every address.
    pub address: String,
    /// The port.
    pub port: u16,
    /// Its short name, never its command line, which can hold a secret.
    pub program: Option<String>,
    /// Who runs it.
    pub user: Option<String>,
}

/// ufw.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Firewall {
    /// It is on.
    pub active: bool,
    /// What no rule names stays closed.
    pub closed: bool,
    /// In their order: the first one that fits decides.
    pub rules: Vec<FirewallRule>,
}

/// One rule for incoming traffic.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FirewallRule {
    /// It lets in, and does not refuse.
    pub allow: bool,
    /// The first and the last port. `None` for all.
    pub ports: Option<(u16, u16)>,
    /// `tcp` or `udp`. `None` for both.
    pub protocol: Option<String>,
    /// From where. `None` for everywhere.
    pub from: Option<String>,
    /// Only on this address or network card of the server.
    pub only_on: Option<String>,
    /// For IPv6.
    pub v6: bool,
}

/// fail2ban's jail for sshd.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blocking {
    /// It works.
    pub running: bool,
    /// Addresses that are blocked now.
    pub banned: Option<u32>,
    /// Wrong sign-ins until an address is blocked, from Sokmo's own file.
    pub tries: Option<u32>,
    /// For how long, in seconds, from the same file.
    pub seconds: Option<u32>,
}

/// A restart that updates ask for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Restart {
    /// It waits.
    pub waits: bool,
    /// Since when.
    pub since: Option<i64>,
}

/// Who can read the files of a site. Never what is in them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteFacts {
    /// The site's ID.
    pub id: u64,
    /// Its account on the server.
    pub user: String,
    /// The home of the account.
    pub home: Option<PathFact>,
    /// The site's folder in it.
    pub folder: Option<PathFact>,
    /// `shared/.env`, when there is one.
    pub env: Option<PathFact>,
    /// The groups of the account besides its own.
    pub groups: Vec<String>,
    /// Whether `.env` turns debug mode on. `None` when it does not say.
    pub debug: Option<bool>,
    /// The same in the settings that Laravel keeps ready, which count when they are there.
    pub cached_debug: Option<bool>,
}

/// Whose a file is and who may read it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathFact {
    /// Where it is.
    pub path: String,
    /// Its owner.
    pub user: String,
    /// Its group.
    pub group: String,
    /// The permission bits, such as `0o750`.
    pub mode: u32,
}

/// What one name of a site answers with on the server itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Certificate {
    /// The site's ID.
    pub site: u64,
    /// The name.
    pub name: String,
    /// Valid from, in Unix seconds. `None` when it answered without a certificate.
    pub from: Option<i64>,
    /// Valid until.
    pub until: Option<i64>,
    /// Who signed it.
    pub issuer: Option<String>,
    /// Browsers accept it for this name.
    pub trusted: bool,
}

/// Whether a site's `.env` turns debug mode on. `None` when the setting is missing or unreadable.
pub fn debug_mode(environment: &str, runtime: Option<crate::Runtime>) -> Option<bool> {
    let value = crate::look::value(environment, "APP_DEBUG", runtime)?;
    let value = value.to_ascii_lowercase();
    if runtime == Some(crate::Runtime::Rust) && matches!(value.as_str(), "off" | "no") {
        return Some(false);
    }
    // What `env()` of Laravel makes of the word, and PHP of what is left.
    Some(!matches!(
        value.trim_matches(['(', ')']),
        "false" | "empty" | "null" | "0" | ""
    ))
}

/// The same from `bootstrap/cache/config.php`, where `php artisan config:cache` writes all settings.
pub fn cached_debug(config: &str) -> Option<bool> {
    let (_, app) = config.split_once("\n  'app' => ")?;
    // A line with less space begins the next part of the settings.
    let line = app
        .lines()
        .skip(1)
        .take_while(|line| *line != "  ),")
        .find_map(|line| line.strip_prefix("    'debug' => "))?;
    match line.trim_end_matches(',') {
        "false" | "NULL" | "0" | "''" => Some(false),
        _ => Some(true),
    }
}

impl SecurityFacts {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }
}

#[cfg(test)]
mod tests;
