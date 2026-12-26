//! The rules: what a server says, compared with what it needs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::network::{self, Place, Reach};
use super::{Check, Firewall, KeyFact, Listener, PathFact, SecurityFacts, SiteFacts, Through, UserSignIn};
use crate::php::Day;
use crate::shell::quote;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// Installing goes by night, and the night after when a server was busy.
const UPDATE_MAY_WAIT: i64 = 2 * DAY;
/// Small updates ask for a restart too, and a fresh server often starts with one.
const RESTART_MAY_WAIT: i64 = 7 * DAY;
const KEY_UNUSED: i64 = 180 * DAY;

/// What the panel knows about the server, for the rules.
#[derive(Clone, Debug, Default)]
pub struct Needs {
    /// By the server's clock, in Unix seconds.
    pub now: i64,
    /// The day of `now`.
    pub today: Day,
    /// It serves sites, so visitors need ports 80 and 443.
    pub web: bool,
    /// The port that Sokmo signs in on.
    pub ssh_port: u16,
    /// Whose each known key is, by fingerprint.
    pub keys: BTreeMap<String, String>,
    /// The fingerprint of Sokmo's own key.
    pub own_key: Option<String>,
    /// What earlier looks said about each key, by fingerprint.
    pub key_memory: BTreeMap<String, KeyMemory>,
    /// Its sites that are set up.
    pub sites: Vec<SiteNeeds>,
    /// What waits and what was installed.
    pub updates: UpdateNeeds,
    /// When it started.
    pub started_at: Option<i64>,
    /// What runs there, and how long each gets fixes.
    pub versions: Vec<Version>,
    /// Its sites that have a database.
    pub backups: Vec<SiteBackup>,
}

/// What was seen of a key over time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyMemory {
    /// The first look that saw it.
    pub first_seen: i64,
    /// Its newest sign-in.
    pub last_used: Option<i64>,
}

/// A site on the server.
#[derive(Clone, Debug, Default)]
pub struct SiteNeeds {
    /// Its ID.
    pub id: u64,
    /// Its name for a person.
    pub name: String,
    /// It is a Laravel app, which has a debug mode.
    pub laravel: bool,
}

/// What the panel remembers about updates.
#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateNeeds {
    /// Since when a security update waits.
    pub waiting_since: Option<i64>,
    /// When the server last installed something by itself.
    pub last: Option<i64>,
}

/// A program and the last day of its fixes.
#[derive(Clone, Debug)]
pub struct Version {
    /// Such as `PHP 8.4`.
    pub name: String,
    /// The last day.
    pub until: Day,
    /// Where another version is chosen.
    pub page: Page,
    /// The site that runs it, when a page of a site changes it.
    pub site: Option<u64>,
}

/// How the backups of a site are doing.
#[derive(Clone, Debug)]
pub struct SiteBackup {
    /// The site's ID.
    pub site: u64,
    /// The site's name.
    pub name: String,
    /// Its schedule.
    pub state: BackupState,
    /// The last good one.
    pub last: Option<i64>,
    /// The last time one was put back and had every table.
    pub tested: Option<i64>,
    /// None was put back for 3 weeks, or since the schedule is on.
    pub test_overdue: bool,
    /// Why the last test failed, when none worked since.
    pub test_failed: Option<String>,
}

/// See [`SiteBackup::state`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupState {
    /// There is no schedule.
    Unplanned,
    /// There is none that worked for 2 days.
    Late,
    /// The app uses another database than the one in the backups.
    Elsewhere,
    /// The first one is still to come.
    Pending,
    /// The last one worked.
    Good,
}

/// How a check came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// As it should be.
    Fine,
    /// Somebody should look at it.
    Look,
    /// The server could not say.
    NotRead,
    /// There is nothing to check, so it does not count.
    DoesNotApply,
}

/// One check of a server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// Which one.
    pub check: Check,
    /// How it came out.
    pub state: State,
    /// What was seen, in a few words. Only while it is fine.
    pub fact: Option<Seen>,
    /// What to look at.
    pub findings: Vec<Finding>,
}

/// Something that was seen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// In a few words.
    pub text: String,
    /// The time that belongs after the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// It is a setting or a program, as the server writes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code: bool,
}

/// One thing to look at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// What kind of thing. Several of one kind can stand together.
    pub kind: Kind,
    /// Which one of its kind, such as `8080/tcp`. It stays the same from look to look.
    pub subject: String,
    /// Its name in a list with others of its kind.
    pub label: String,
    /// What is wrong.
    pub title: String,
    /// What it means here, when the check's own reason does not say it.
    pub note: Option<String>,
    /// What was seen.
    pub seen: Vec<Seen>,
    /// Since when, where the server knows it.
    pub since: Option<i64>,
    /// What to do.
    pub step: Step,
}

/// What a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum Kind {
    PasswordSignIn,
    KeyWithoutName,
    KeyNotUsed,
    FullRights,
    FirewallOff,
    OpenPort,
    DatabaseOpen,
    DatabaseListens,
    NoBlocking,
    NoAutomaticUpdates,
    UpdateWaits,
    RestartWaits,
    VersionEnded,
    FolderOpen,
    EnvironmentOpen,
    SiteInGroup,
    DebugMode,
    NoCertificate,
    BadCertificate,
    CertificateEnds,
    NoSchedule,
    BackupLate,
    OtherDatabase,
    NotTested,
    TestFailed,
}

/// What a person can do about a finding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// A page of the panel changes it.
    Open {
        /// Which one.
        page: Page,
        /// Of this site.
        site: Option<u64>,
    },
    /// A command on the server.
    Run {
        /// What it does, and what to mind.
        say: String,
        /// Ready to copy.
        command: String,
    },
}

/// A page of the panel. Without a site it belongs to the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum Page {
    Updates,
    Backups,
    Databases,
    SiteEnvironment,
    SiteDomains,
    SitePhp,
    /// A new server is the only way.
    NewServer,
}

impl Kind {
    /// The title of several of them.
    pub fn many(self, count: usize) -> String {
        let what = match self {
            Self::PasswordSignIn => "accounts can sign in with a password",
            Self::KeyWithoutName => "keys have no name",
            Self::KeyNotUsed => "keys are not used",
            Self::FullRights => "more users have full rights",
            Self::FirewallOff => "firewalls are off",
            Self::OpenPort => "ports are open to everyone",
            Self::DatabaseOpen => "databases answer the internet",
            Self::DatabaseListens => "databases listen on all addresses",
            Self::NoBlocking => "servers do not block wrong sign-ins",
            Self::NoAutomaticUpdates => "servers do not install security updates",
            Self::UpdateWaits => "security updates wait",
            Self::RestartWaits => "restarts wait",
            Self::VersionEnded => "versions get no more fixes",
            Self::FolderOpen => "sites have an open folder",
            Self::EnvironmentOpen => "sites have an open .env",
            Self::SiteInGroup => "sites are in a group of others",
            Self::DebugMode => "sites have debug mode on",
            Self::NoCertificate => "names have no HTTPS",
            Self::BadCertificate => "certificates are not accepted",
            Self::CertificateEnds => "certificates end soon",
            Self::NoSchedule => "sites have no backup schedule",
            Self::BackupLate => "sites have no new backup",
            Self::OtherDatabase => "sites use a database without a backup",
            Self::NotTested => "sites have no tested backup",
            Self::TestFailed => "sites have a backup that could not be restored",
        };
        format!("{count} {what}")
    }
}

impl Seen {
    fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    fn at(text: impl Into<String>, at: i64) -> Self {
        Self {
            at: Some(at),
            ..Self::text(text)
        }
    }

    fn code(text: impl Into<String>) -> Self {
        Self {
            code: true,
            ..Self::text(text)
        }
    }
}

impl Step {
    fn run(say: impl Into<String>, command: impl Into<String>) -> Self {
        Self::Run {
            say: say.into(),
            command: command.into(),
        }
    }

    fn open(page: Page) -> Self {
        Self::Open { page, site: None }
    }

    fn site(page: Page, site: u64) -> Self {
        Self::Open { page, site: Some(site) }
    }
}

impl Finding {
    fn new(kind: Kind, subject: impl Into<String>, title: impl Into<String>, step: Step) -> Self {
        let subject = subject.into();
        Self {
            kind,
            label: subject.clone(),
            subject,
            title: title.into(),
            note: None,
            seen: Vec::new(),
            since: None,
            step,
        }
    }

    fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    fn seen(mut self, seen: impl IntoIterator<Item = Seen>) -> Self {
        self.seen.extend(seen);
        self
    }

    fn since(mut self, since: Option<i64>) -> Self {
        self.since = since;
        self
    }
}

/// What a rule says. [`judge`] adds which check it is.
enum Said {
    Fine(Option<Seen>),
    Look(Vec<Finding>),
    NotRead,
    DoesNotApply,
}

impl Said {
    fn of(findings: Vec<Finding>, fact: impl FnOnce() -> Option<Seen>) -> Self {
        if findings.is_empty() {
            Self::Fine(fact())
        } else {
            Self::Look(findings)
        }
    }
}

/// All 14 checks, in the order of [`Check::ALL`].
pub fn judge(facts: &SecurityFacts, needs: &Needs) -> Vec<Checked> {
    Check::ALL
        .into_iter()
        .map(|check| {
            let said = match check {
                Check::KeysOnly => keys_only(facts),
                Check::Keys => keys(facts, needs),
                Check::FullRights => full_rights(facts),
                Check::Ports => ports(facts, needs),
                Check::Databases => databases(facts),
                Check::WrongSignIns => wrong_sign_ins(facts),
                Check::SecurityUpdates => security_updates(facts, needs),
                Check::Restart => restart(facts, needs),
                Check::Versions => versions(needs),
                Check::SiteFiles => site_files(facts, needs),
                Check::ErrorPages => error_pages(facts, needs),
                Check::Certificates => certificates(facts, needs),
                Check::Backups => backups(needs),
                Check::RestoreTests => restore_tests(needs),
            };
            let (state, fact, findings) = match said {
                Said::Fine(fact) => (State::Fine, fact, Vec::new()),
                Said::Look(findings) => (State::Look, None, findings),
                Said::NotRead => (State::NotRead, None, Vec::new()),
                Said::DoesNotApply => (State::DoesNotApply, None, Vec::new()),
            };
            Checked {
                check,
                state,
                fact,
                findings,
            }
        })
        .collect()
}

/// A name from the server, for a command that somebody copies. Plain names stay as they are.
fn word(text: &str) -> Cow<'_, str> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-');
    if !text.is_empty() && !text.starts_with('-') && text.chars().all(plain) {
        text.into()
    } else {
        quote(text).into()
    }
}

/// `1 key`, `4 keys`.
fn count(number: usize, one: &str) -> String {
    let s = if number == 1 { "" } else { "s" };
    format!("{number} {one}{s}")
}

/// `a`, `a and b`, `a, b and c`.
fn list(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn days(seconds: i64) -> String {
    count(usize::try_from(seconds / DAY).unwrap_or(0), "day")
}

impl UserSignIn {
    /// A password alone is enough.
    fn by_password(&self) -> bool {
        let root = self.root.as_deref().is_none_or(|root| root.eq_ignore_ascii_case("yes"));
        let needs_key = self.methods.as_deref().is_some_and(|methods| {
            methods
                .split_whitespace()
                .all(|one| one.split(',').any(|method| method.starts_with("publickey")))
        });
        (self.password || self.keyboard) && root && !needs_key
    }
}

fn keys_only(facts: &SecurityFacts) -> Said {
    let Some(sign_in) = &facts.sign_in else {
        return Said::NotRead;
    };
    if sign_in.users.is_empty() {
        return Said::NotRead;
    }
    // sshd keeps the first value it reads, and this name sorts before Sokmo's own file.
    let step = || {
        Step::run(
            "First make sure that you can sign in with a key. Keep this window open, and try it in a second one.",
            "printf 'PasswordAuthentication no\\nKbdInteractiveAuthentication no\\n' | sudo tee \
             /etc/ssh/sshd_config.d/00-keys-only.conf && sudo sshd -t && sudo systemctl reload ssh",
        )
    };
    let setting = |user: &UserSignIn| {
        Seen::code(if user.password {
            "PasswordAuthentication yes"
        } else {
            "KbdInteractiveAuthentication yes"
        })
    };
    let (root, others): (Vec<_>, Vec<_>) = sign_in
        .users
        .iter()
        .filter(|user| user.by_password())
        .partition(|user| user.root.is_some());
    let mut findings = Vec::new();
    if let Some(root) = root.first() {
        findings.push(
            Finding::new(Kind::PasswordSignIn, "root", "root can sign in with a password", step())
                .seen([Seen::code("PermitRootLogin yes"), setting(root)]),
        );
    }
    if let Some(first) = others.first() {
        let names: Vec<_> = others.iter().map(|user| user.user.clone()).collect();
        findings.push(
            Finding::new(Kind::PasswordSignIn, "users", "Password sign-in is on", step())
                .label(list(&names))
                .seen([setting(first), Seen::text(format!("For {}", list(&names)))]),
        );
    }
    Said::of(findings, || {
        let root = sign_in.users.iter().any(|user| user.root.is_some());
        Some(Seen::text(if root {
            "Passwords are off, also for root"
        } else {
            "Passwords are off"
        }))
    })
}

fn keys(facts: &SecurityFacts, needs: &Needs) -> Said {
    let Some(keys) = &facts.keys else {
        return Said::NotRead;
    };
    let mut by_key: BTreeMap<&str, Vec<&KeyFact>> = BTreeMap::new();
    for key in keys {
        if needs.own_key.as_deref() != Some(&*key.fingerprint) {
            by_key.entry(&key.fingerprint).or_default().push(key);
        }
    }
    let mut findings = Vec::new();
    for (fingerprint, places) in &by_key {
        let Some(key) = places.first() else { continue };
        let known = needs.keys.get(*fingerprint);
        let name = known
            .cloned()
            .or_else(|| Some(key.comment.clone()).filter(|c| !c.is_empty()));
        let users: BTreeSet<String> = places.iter().map(|key| key.user.clone()).collect();
        let opens = Seen::text(format!("Opens {}", list(&users.into_iter().collect::<Vec<_>>())));
        let step = || {
            Step::run(
                "This lists the keys in the file, in its order. Take the line of this key out of it.",
                format!("sudo ssh-keygen -lf {}", word(&key.file)),
            )
        };
        let seen = [Seen::code(format!("{} {fingerprint}", key.kind)), opens];
        let Some(name) = name else {
            let title = format!("A key of {} has no name", key.user);
            findings.push(
                Finding::new(Kind::KeyWithoutName, *fingerprint, title, step())
                    .note("Nobody can tell whose it is.")
                    .seen(seen),
            );
            continue;
        };
        let Some(memory) = needs.key_memory.get(*fingerprint) else {
            continue;
        };
        let quiet_since = memory.last_used.unwrap_or(memory.first_seen);
        if needs.now - quiet_since < KEY_UNUSED {
            continue;
        }
        let used = match memory.last_used {
            Some(at) => Seen::at("Last used", at),
            None => Seen::at("Not used since Sokmo first saw it", memory.first_seen),
        };
        findings.push(
            Finding::new(
                Kind::KeyNotUsed,
                *fingerprint,
                format!("The key {name} is not used"),
                step(),
            )
            .label(name)
            .seen(seen)
            .seen([used]),
        );
    }
    Said::of(findings, || {
        let people: BTreeSet<_> = by_key.keys().filter_map(|key| needs.keys.get(*key)).collect();
        Some(Seen::text(match (by_key.len(), people.len()) {
            (0, _) => "Only the key of Sokmo".to_owned(),
            (keys, 0) => count(keys, "key"),
            (keys, 1) => format!("{} of 1 person", count(keys, "key")),
            (keys, people) => format!("{} of {people} people", count(keys, "key")),
        }))
    })
}

fn full_rights(facts: &SecurityFacts) -> Said {
    let Some(users) = &facts.full_rights else {
        return Said::NotRead;
    };
    let findings = users
        .iter()
        .filter(|user| user.user != "root")
        .map(|user| {
            let name = &user.user;
            let group = user.through.iter().find_map(|through| match through {
                Through::Group(group) => Some(group),
                _ => None,
            });
            let file = user.through.iter().find_map(|through| match through {
                Through::File(file) => Some(file),
                _ => None,
            });
            let step = match (group, file) {
                (Some(group), _) => Step::run(
                    format!("Takes {name} out of the group. It counts from the next sign-in on."),
                    format!("sudo gpasswd --delete {} {}", word(name), word(group)),
                ),
                (None, Some(file)) => Step::run(
                    "Opens the file, and checks it before it is saved.",
                    format!("sudo visudo -f {}", word(file)),
                ),
                (None, None) => Step::run("Shows the account.", format!("getent passwd {}", word(name))),
            };
            let title = if name == "ALL" {
                "Every user has full rights".to_owned()
            } else {
                format!("{name} has full rights")
            };
            Finding::new(Kind::FullRights, name, title, step).seen(user.through.iter().map(|through| match through {
                Through::UserId => Seen::text("Has the user ID 0, as root"),
                Through::Group(group) => Seen::text(format!("In the group {group}")),
                Through::File(file) => Seen::code(file),
                Through::Unknown(_) => Seen::text("In a way that this Sokmo does not know. Update Sokmo to see it"),
            }))
        })
        .collect();
    Said::of(findings, || Some(Seen::text("root and the Sokmo agent")))
}

/// The command that closes a port, by the rule that opened it.
fn close(firewall: &Firewall, listener: &Listener) -> Step {
    let (port, protocol) = (listener.port, if listener.udp { "udp" } else { "tcp" });
    if listener.program.as_deref() == Some("docker-proxy") {
        return Step::run(
            format!(
                "Docker opens ports past the firewall. Find the container, and publish the port as 127.0.0.1:{port}."
            ),
            format!("sudo docker ps --filter publish={port}"),
        );
    }
    let rule = firewall.rules.iter().find(|rule| {
        rule.allow
            && rule.from.is_none()
            && rule.only_on.is_none()
            && rule.protocol.as_deref().is_none_or(|only| only == protocol)
            && rule.ports == Some((port, port))
    });
    let command = match rule {
        Some(rule) if rule.protocol.is_some() => format!("sudo ufw delete allow {port}/{protocol}"),
        Some(_) => format!("sudo ufw delete allow {port}"),
        // A range or a rule for everything opened it. The first rule that fits decides.
        None => format!("sudo ufw prepend deny {port}/{protocol}"),
    };
    Step::run(
        "Closes the port in the firewall. The program goes on, but nobody outside reaches it.",
        command,
    )
}

fn ports(facts: &SecurityFacts, needs: &Needs) -> Said {
    let (Some(listeners), Some(firewall)) = (&facts.listeners, &facts.firewall) else {
        return Said::NotRead;
    };
    let mut ssh: BTreeSet<u16> = facts.sign_in.iter().flat_map(|sign_in| sign_in.ports.clone()).collect();
    ssh.insert(needs.ssh_port);
    let needed = |listener: &Listener| match (listener.udp, listener.port) {
        (false, port) if ssh.contains(&port) || listener.program.as_deref() == Some("sshd") => true,
        (false, 80 | 443) | (true, 443) => needs.web,
        _ => network::asks_for_an_address(listener),
    };
    let open: Vec<_> = listeners
        .iter()
        .filter(|listener| firewall.reach(listener) == Reach::Everyone)
        .collect();
    let mut more: BTreeMap<(u16, bool), &Listener> = BTreeMap::new();
    for listener in &open {
        // The check of the databases names those.
        if !needed(listener) && network::database(listener).is_none() {
            more.entry((listener.port, listener.udp)).or_insert(listener);
        }
    }
    let program = |listener: &Listener| match &listener.program {
        Some(program) => Seen::code(format!("{} {program}", listener.port)),
        None => Seen::code(listener.port.to_string()),
    };
    if !firewall.active || !firewall.closed {
        let first = ssh
            .iter()
            .map(|port| format!("sudo ufw allow {port}/tcp && "))
            .collect::<String>();
        let web = if needs.web {
            "sudo ufw allow 80,443/tcp && sudo ufw allow 443/udp && "
        } else {
            ""
        };
        let (title, last) = if firewall.active {
            ("The firewall lets everything in", "sudo ufw default deny incoming")
        } else {
            (
                "The firewall is off",
                "sudo ufw default deny incoming && sudo ufw enable",
            )
        };
        return Said::Look(vec![
            Finding::new(
                Kind::FirewallOff,
                "firewall",
                title,
                Step::run(
                    "Keeps open what the server needs, and closes everything else.",
                    format!("{first}{web}{last}"),
                ),
            )
            .note("Every program that listens can be reached.")
            .seen(if more.is_empty() {
                vec![Seen::text("Nothing more than needed listens now")]
            } else {
                more.values().map(|listener| program(listener)).collect()
            }),
        ]);
    }
    let findings = more
        .values()
        .map(|listener| {
            let protocol = if listener.udp { "udp" } else { "tcp" };
            let site = facts
                .sites
                .iter()
                .flatten()
                .find(|site| Some(&site.user) == listener.user.as_ref())
                .and_then(|site| needs.sites.iter().find(|known| known.id == site.id));
            let by = match (&listener.user, site) {
                (_, Some(site)) => Some(Seen::text(format!("Started by the site {}", site.name))),
                (Some(user), None) if needs.web => Some(Seen::text(format!("Started by {user}, not by a site"))),
                (Some(user), None) => Some(Seen::text(format!("Started by {user}"))),
                (None, None) => None,
            };
            Finding::new(
                Kind::OpenPort,
                format!("{}/{protocol}", listener.port),
                format!("Port {} is open to everyone", listener.port),
                close(firewall, listener),
            )
            .label(listener.port.to_string())
            .note(if needs.web && site.is_none() {
                "None of your sites needs it."
            } else {
                "Visitors use only 80 and 443."
            })
            .seen([program(listener)])
            .seen(by)
        })
        .collect();
    Said::of(findings, || {
        let ports: BTreeSet<u16> = open
            .iter()
            .filter(|listener| !network::asks_for_an_address(listener))
            .map(|listener| listener.port)
            .collect();
        let ports: Vec<_> = ports.iter().map(ToString::to_string).collect();
        Some(Seen::text(if ports.is_empty() {
            "Everything is closed".to_owned()
        } else {
            list(&ports)
        }))
    })
}

fn databases(facts: &SecurityFacts) -> Said {
    let (Some(listeners), Some(firewall)) = (&facts.listeners, &facts.firewall) else {
        return Said::NotRead;
    };
    let mut programs: BTreeMap<&str, Vec<&Listener>> = BTreeMap::new();
    for listener in listeners {
        if let Some(name) = network::database(listener) {
            programs.entry(name).or_default().push(listener);
        }
    }
    if programs.is_empty() {
        return Said::DoesNotApply;
    }
    let mut findings = Vec::new();
    for (name, places) in &programs {
        let address = |listener: &&Listener| {
            let colon = if listener.address.contains(':') {
                format!("[{}]", listener.address)
            } else {
                listener.address.clone()
            };
            Seen::code(format!("{colon}:{}", listener.port))
        };
        let subject = name.to_lowercase();
        let open: Vec<_> = places
            .iter()
            .copied()
            .filter(|listener| firewall.reach(listener) == Reach::Everyone)
            .collect();
        let everywhere: Vec<_> = places
            .iter()
            .copied()
            .filter(|listener| network::place(&listener.address) == Place::All)
            .collect();
        if let Some(first) = open.first() {
            let step = if firewall.active {
                close(firewall, first)
            } else {
                listens_where(name, first.port)
            };
            findings.push(
                Finding::new(
                    Kind::DatabaseOpen,
                    subject,
                    format!("{name} answers the internet"),
                    step,
                )
                .label(*name)
                .seen(open.iter().map(address)),
            );
        } else if let Some(first) = everywhere.first() {
            findings.push(
                Finding::new(
                    Kind::DatabaseListens,
                    subject,
                    format!("{name} listens on all addresses"),
                    listens_where(name, first.port),
                )
                .label(*name)
                .note("Only the firewall still stands between it and the internet.")
                .seen(everywhere.iter().map(address)),
            );
        }
    }
    Said::of(findings, || {
        let names: Vec<_> = programs.keys().map(|name| (*name).to_owned()).collect();
        let place = programs
            .values()
            .flatten()
            .map(|listener| network::place(&listener.address));
        let verb = if names.len() == 1 { "listens" } else { "listen" };
        let here = place.fold("on this server only", |here, place| match place {
            Place::Local => here,
            _ if here == "for chosen servers only" => here,
            Place::Private => "in the private network only",
            _ => "for chosen servers only",
        });
        Some(Seen::text(format!("{} {verb} {here}", list(&names))))
    })
}

/// Shows which file says where a database listens. It changes nothing, because a wrong address cuts off
/// every site that uses it.
fn listens_where(name: &str, port: u16) -> Step {
    let command = match name {
        "PostgreSQL" => {
            "sudo -u postgres psql -c \"SELECT setting, sourcefile FROM pg_settings WHERE name = 'listen_addresses'\""
                .to_owned()
        }
        "MySQL" | "MariaDB" => "sudo grep -rn bind-address /etc/mysql".to_owned(),
        "Redis" => "sudo grep -n '^bind' /etc/redis/redis.conf".to_owned(),
        "Valkey" => "sudo grep -n '^bind' /etc/valkey/valkey.conf".to_owned(),
        "MongoDB" => "sudo grep -n bindIp /etc/mongod.conf".to_owned(),
        _ => format!("sudo ss -ltnp 'sport = :{port}'"),
    };
    Step::run(
        format!(
            "Shows where it is set. Leave only the addresses that your sites use, and restart {name}. \
             Its connections break for a moment."
        ),
        command,
    )
}

fn wrong_sign_ins(facts: &SecurityFacts) -> Said {
    let penalties = facts.sign_in.as_ref().map(|sign_in| sign_in.penalties);
    if let Some(blocking) = facts.blocking.filter(|blocking| blocking.running) {
        let hold = blocking.seconds.map(|seconds| match i64::from(seconds) {
            HOUR => "an hour".to_owned(),
            DAY => "a day".to_owned(),
            long if long % HOUR == 0 => count(usize::try_from(long / HOUR).unwrap_or(0), "hour"),
            short => count(usize::try_from(short / MINUTE).unwrap_or(0), "minute"),
        });
        return Said::Fine(Some(Seen::text(match (hold, blocking.tries) {
            (Some(hold), Some(tries)) => format!("For {hold} after {tries} tries"),
            _ => "By fail2ban".to_owned(),
        })));
    }
    match (facts.blocking, penalties) {
        (_, Some(true)) => Said::Fine(Some(Seen::text("SSH itself holds them back"))),
        (Some(_), Some(false)) => Said::Look(vec![
            Finding::new(
                Kind::NoBlocking,
                "fail2ban",
                "Wrong sign-ins are not blocked",
                Step::run(
                    "Starts fail2ban, now and after every restart.",
                    "sudo systemctl enable --now fail2ban && sudo fail2ban-client status sshd",
                ),
            )
            .seen([Seen::text("fail2ban does not watch SSH")]),
        ]),
        _ => Said::NotRead,
    }
}

fn security_updates(facts: &SecurityFacts, needs: &Needs) -> Said {
    let mut findings = Vec::new();
    if facts.automatic_updates == Some(false) {
        findings.push(
            Finding::new(
                Kind::NoAutomaticUpdates,
                "automatic",
                "Security updates do not install by themselves",
                Step::run(
                    "Turns them on for every day.",
                    "printf 'APT::Periodic::Update-Package-Lists \"1\";\\nAPT::Periodic::Unattended-Upgrade \"1\";\\n' \
                     | sudo tee /etc/apt/apt.conf.d/20auto-upgrades && sudo systemctl enable --now apt-daily.timer \
                     apt-daily-upgrade.timer",
                ),
            )
            .seen([Seen::text("Turned off on the server")]),
        );
    }
    if let Some(since) = needs
        .updates
        .waiting_since
        .filter(|since| needs.now - since > UPDATE_MAY_WAIT)
    {
        findings.push(
            Finding::new(
                Kind::UpdateWaits,
                "waiting",
                format!("A security update has waited for {}", days(needs.now - since)),
                Step::open(Page::Updates),
            )
            .seen([Seen::at("Waits since", since)])
            .since(Some(since)),
        );
    }
    if findings.is_empty() && facts.automatic_updates.is_none() {
        return Said::NotRead;
    }
    Said::of(findings, || {
        Some(match needs.updates.last {
            Some(at) => Seen::at("Last one", at),
            None => Seen::text("Every day"),
        })
    })
}

fn restart(facts: &SecurityFacts, needs: &Needs) -> Said {
    let Some(restart) = facts.restart else {
        return Said::NotRead;
    };
    let since = restart.since.filter(|_| restart.waits);
    if let Some(since) = since.filter(|since| needs.now - since > RESTART_MAY_WAIT) {
        return Said::Look(vec![
            Finding::new(
                Kind::RestartWaits,
                "restart",
                format!("A restart has waited for {}", days(needs.now - since)),
                Step::open(Page::Updates),
            )
            .seen([Seen::at("Updates ask for it since", since)])
            .since(Some(since)),
        ]);
    }
    Said::Fine(if restart.waits {
        Some(match since {
            Some(at) => Seen::at("One is due, since", at),
            None => Seen::text("One is due"),
        })
    } else {
        needs.started_at.map(|at| Seen::at("Runs since", at))
    })
}

fn month((year, month, _): Day) -> String {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let name = NAMES
        .get(usize::from(month).saturating_sub(1))
        .copied()
        .unwrap_or_default();
    format!("{name} {year}")
}

fn versions(needs: &Needs) -> Said {
    let mut versions: Vec<_> = needs.versions.iter().collect();
    versions.sort_by_key(|version| version.until);
    let Some(first) = versions.first() else {
        return Said::NotRead;
    };
    let mut ended = BTreeMap::new();
    for version in versions.iter().filter(|version| version.until < needs.today) {
        ended.entry(&version.name).or_insert(version);
    }
    let findings = ended
        .values()
        .map(|version| {
            let step = match version.site {
                Some(site) => Step::site(version.page, site),
                None => Step::open(version.page),
            };
            Finding::new(
                Kind::VersionEnded,
                &version.name,
                format!("{} gets no more fixes", version.name),
                step,
            )
            .seen([Seen::text(format!("The last ones came in {}", month(version.until)))])
        })
        .collect();
    let (year, this_month, day) = needs.today;
    let in_half_a_year = match this_month + 6 {
        later @ 13.. => (year + 1, later - 12, day),
        later => (year, later, day),
    };
    Said::of(findings, || {
        Some(Seen::text(if first.until < in_half_a_year {
            format!("{} only until {}", first.name, month(first.until))
        } else {
            format!("{} until {}", first.name, month(first.until))
        }))
    })
}

/// The registered sites that the panel knows as set up, with their names.
fn known<'a>(facts: &'a [SiteFacts], needs: &'a Needs) -> impl Iterator<Item = (&'a SiteFacts, &'a SiteNeeds)> {
    facts
        .iter()
        .filter_map(|facts| Some((facts, needs.sites.iter().find(|site| site.id == facts.id)?)))
}

fn open_to_others(path: &PathFact) -> bool {
    path.mode & 0o007 != 0
}

/// The folder belongs to the site, so it can put a link in the place of the file or of a folder on the way. Root
/// stays in the folder that it opened, and only when that is the real one, and changes the link instead of what
/// is behind it. The rest needs no more than the rights of the site.
fn close_file(user: &str, path: &str) -> String {
    let (folder, file) = path.rsplit_once('/').unwrap_or((".", path));
    format!(
        "sudo sh -c 'cd -P \"$1\" && [ \"$(pwd -P)\" = \"$1\" ] && chown -h \"$2:$2\" \"./$3\"' sh {folder} {user} {file} \
         && sudo -u {user} chmod 600 {path}",
        folder = word(folder),
        user = word(user),
        file = word(file),
        path = word(path),
    )
}

fn site_files(facts: &SecurityFacts, needs: &Needs) -> Said {
    if needs.sites.is_empty() {
        return Said::DoesNotApply;
    }
    let Some(sites) = &facts.sites else {
        return Said::NotRead;
    };
    let mode = |path: &PathFact| Seen::code(format!("{:o} {}:{} {}", path.mode, path.user, path.group, path.path));
    let users: BTreeSet<&str> = sites.iter().map(|site| &*site.user).collect();
    let mut findings = Vec::new();
    let mut unread = needs.sites.len();
    for (site, known) in known(sites, needs) {
        let name = &known.name;
        let subject = |what: &str| format!("{}:{what}", site.id);
        if let (Some(home), Some(folder)) = (&site.home, &site.folder) {
            unread -= 1;
            // One closed door is enough: the folder is inside the home.
            if (open_to_others(home) && open_to_others(folder)) || home.user != site.user {
                findings.push(
                    Finding::new(
                        Kind::FolderOpen,
                        subject("folder"),
                        format!("Others can open the files of {name}"),
                        Step::run(
                            "Gives the folder back to the site, and closes it for everybody else.",
                            format!(
                                "sudo chown {user}:{user} {path} && sudo chmod 750 {path}",
                                user = word(&site.user),
                                path = word(&home.path)
                            ),
                        ),
                    )
                    .label(name)
                    .seen([mode(home)]),
                );
            }
        }
        if let Some(env) = &site.env {
            let group = env.mode & 0o070 != 0 && env.group != site.user;
            if open_to_others(env) || group || env.user != site.user {
                findings.push(
                    Finding::new(
                        Kind::EnvironmentOpen,
                        subject("env"),
                        format!("Others can read the .env of {name}"),
                        Step::run(
                            "Gives the file back to the site, and closes it for everybody else.",
                            close_file(&site.user, &env.path),
                        ),
                    )
                    .label(name)
                    .note("It holds the passwords and keys of the site.")
                    .seen([mode(env)]),
                );
            }
        }
        for group in &site.groups {
            let of_others = users.contains(&**group) && *group != site.user;
            if of_others || matches!(&**group, "root" | "disk" | "shadow") {
                findings.push(
                    Finding::new(
                        Kind::SiteInGroup,
                        subject(group),
                        format!("{name} is in the group {group}"),
                        Step::run(
                            "Takes the site out of the group. It counts from its next start on.",
                            format!("sudo gpasswd --delete {} {}", word(&site.user), word(group)),
                        ),
                    )
                    .label(name)
                    .note("So it can read files that are not its own."),
                );
            }
        }
    }
    if findings.is_empty() && unread > 0 {
        return Said::NotRead;
    }
    Said::of(findings, || {
        let users: BTreeSet<_> = known(sites, needs).map(|(site, _)| &site.user).collect();
        Some(Seen::text(format!(
            "{}, {}",
            count(needs.sites.len(), "site"),
            count(users.len(), "user")
        )))
    })
}

fn error_pages(facts: &SecurityFacts, needs: &Needs) -> Said {
    let laravel = needs.sites.iter().filter(|site| site.laravel).count();
    if laravel == 0 {
        return Said::DoesNotApply;
    }
    let Some(sites) = &facts.sites else {
        return Said::NotRead;
    };
    let mut read = 0;
    let mut findings = Vec::new();
    for (site, known) in known(sites, needs).filter(|(_, known)| known.laravel) {
        read += 1;
        if site.debug != Some(true) && site.cached_debug != Some(true) {
            continue;
        }
        let seen = if site.debug == Some(true) {
            vec![Seen::code("APP_DEBUG=true")]
        } else {
            vec![
                Seen::code("'debug' => true"),
                Seen::text("In the settings of the last deploy. A new deploy reads them again."),
            ]
        };
        findings.push(
            Finding::new(
                Kind::DebugMode,
                site.id.to_string(),
                format!("Debug mode is on for {}", known.name),
                Step::site(Page::SiteEnvironment, site.id),
            )
            .label(&known.name)
            .seen(seen),
        );
    }
    if findings.is_empty() && read < laravel {
        return Said::NotRead;
    }
    Said::of(findings, || {
        Some(Seen::text(format!(
            "Debug mode is off on {}",
            count(laravel, "Laravel site")
        )))
    })
}

fn certificates(facts: &SecurityFacts, needs: &Needs) -> Said {
    if needs.sites.is_empty() {
        return Said::DoesNotApply;
    }
    let Some(certificates) = &facts.certificates else {
        return Said::NotRead;
    };
    let mut findings = Vec::new();
    let mut renews: Option<i64> = None;
    for certificate in certificates {
        if !needs.sites.iter().any(|site| site.id == certificate.site) {
            continue;
        }
        let name = &certificate.name;
        let new =
            |kind, title: String| Finding::new(kind, name, title, Step::site(Page::SiteDomains, certificate.site));
        let issuer = certificate
            .issuer
            .iter()
            .map(|issuer| Seen::text(format!("Signed by {issuer}")));
        let (Some(from), Some(until)) = (certificate.from, certificate.until) else {
            findings.push(
                new(Kind::NoCertificate, format!("{name} has no HTTPS"))
                    .seen([Seen::text("The server answers this name without a certificate")]),
            );
            continue;
        };
        let (whole, left) = (until - from, until - needs.now);
        if left <= 0 {
            findings.push(
                new(Kind::CertificateEnds, format!("The certificate of {name} has ended"))
                    .seen([Seen::at("Ended", until)])
                    .seen(issuer),
            );
        } else if !certificate.trusted {
            findings.push(
                new(
                    Kind::BadCertificate,
                    format!("Browsers do not accept the certificate of {name}"),
                )
                .seen(issuer),
            );
        } else if left * 5 < whole {
            findings.push(
                new(Kind::CertificateEnds, format!("The certificate of {name} ends soon"))
                    .note("A new one should be there by now, so renewing it has failed.")
                    .seen([Seen::at("Ends", until)])
                    .seen(issuer),
            );
        } else {
            let next = until - whole / 3;
            renews = Some(renews.map_or(next, |first| first.min(next)));
        }
    }
    let unread = needs
        .sites
        .iter()
        .any(|site| !certificates.iter().any(|certificate| certificate.site == site.id));
    if findings.is_empty() && unread {
        return Said::NotRead;
    }
    Said::of(findings, || {
        renews.map(|at| {
            if at > needs.now {
                Seen::at("The next one renews on", at)
            } else {
                Seen::text("The next one renews now")
            }
        })
    })
}

fn backups(needs: &Needs) -> Said {
    if needs.backups.is_empty() {
        return Said::DoesNotApply;
    }
    let findings = needs
        .backups
        .iter()
        .filter_map(|site| {
            let name = &site.name;
            let (kind, title) = match site.state {
                BackupState::Unplanned => (Kind::NoSchedule, format!("{name} has no backup schedule")),
                BackupState::Late => (Kind::BackupLate, format!("{name} has no new backup")),
                BackupState::Elsewhere => (
                    Kind::OtherDatabase,
                    format!("{name} uses a database that Sokmo does not back up"),
                ),
                BackupState::Pending | BackupState::Good => return None,
            };
            let finding = Finding::new(kind, site.site.to_string(), title, Step::open(Page::Backups))
                .label(name)
                .seen([match site.last {
                    Some(at) => Seen::at("The last good one", at),
                    None => Seen::text("There is none yet"),
                }]);
            Some(match kind {
                Kind::OtherDatabase => finding.note("Its backups hold only the database that Sokmo made for it."),
                _ => finding,
            })
        })
        .collect();
    Said::of(findings, || {
        Some(match needs.backups.iter().filter_map(|site| site.last).max() {
            Some(at) => Seen::at("Last one", at),
            None => Seen::text("The first one is still to come"),
        })
    })
}

fn restore_tests(needs: &Needs) -> Said {
    let mut planned = needs
        .backups
        .iter()
        .filter(|site| !matches!(site.state, BackupState::Unplanned | BackupState::Elsewhere))
        .peekable();
    if planned.peek().is_none() {
        return Said::DoesNotApply;
    }
    let findings = planned
        .filter(|site| site.test_overdue || site.test_failed.is_some())
        .map(|site| {
            // A backup that does not work is worse than one that nobody tried.
            let (kind, title) = match site.test_failed {
                Some(_) => (
                    Kind::TestFailed,
                    format!("The last backup of {} could not be restored", site.name),
                ),
                None => (
                    Kind::NotTested,
                    format!("No backup of {} was tested for 3 weeks", site.name),
                ),
            };
            let reason = site.test_failed.iter().map(Seen::text);
            let last = match site.tested {
                Some(at) => Seen::at("The last good test", at),
                None => Seen::text("No test has worked yet"),
            };
            let finding = Finding::new(kind, site.site.to_string(), title, Step::open(Page::Backups))
                .label(&site.name)
                .seen(reason.chain([last]));
            match kind {
                Kind::TestFailed => {
                    finding.note("It would not bring the data back. Sokmo keeps the older backups until a test works.")
                }
                _ => finding,
            }
        })
        .collect();
    Said::of(findings, || {
        Some(match needs.backups.iter().filter_map(|site| site.tested).max() {
            Some(at) => Seen::at("Last one", at),
            None => Seen::text("The first test comes within a week"),
        })
    })
}
