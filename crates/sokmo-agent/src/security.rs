//! `security look <since> [certificates]`: what somebody needs to know to say whether the server is safe.
//! It gives facts and judges nothing. It only reads, takes no lock, and leaves the processor and the disk
//! to the sites.
//!
//! Every part has a short limit of its own. One that fails is missing from the answer, and the others stay.
//! Never in the answer: a line of `.env`, a key itself, a password hash, or the command line of a program.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use sokmo_engine::security::{
    Blocking, Certificate, Firewall, FirewallRule, FullRights, KeyFact, KeyUse, Listener, PathFact, Restart,
    SecurityFacts, SignIn, SiteFacts, Through, UserSignIn, cached_debug, debug_mode,
};

use crate::host::Host;
use crate::registry::Record;
use crate::system::ssh_setting;
use crate::{JOURNALCTL, SYSTEMCTL};

const TIMEOUT: &str = "/usr/bin/timeout";
/// Users whose sign-in is asked for one by one. More than that is not a server that people look after.
const USERS: usize = 20;
/// Sign-ins that are read. Sokmo itself makes some hundred in a day.
const SIGN_INS: &str = "20000";
const KEY_FILE: u64 = 256 * 1024;
const ENVIRONMENT: u64 = 256 * 1024;
/// The settings that Laravel keeps ready. `app` is near the start of them.
const CACHED: u64 = 512 * 1024;
/// For all certificates together.
const CERTIFICATES: Duration = Duration::from_secs(30);
/// Longer texts of a server are cut.
const TEXT: usize = 200;

pub fn look(host: &impl Host, since: i64, certificates: bool) -> Result<SecurityFacts> {
    ensure!(since >= 0, "Expected a time");
    step_back();
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
    let accounts = Accounts::read(host);
    let records = part("sites", host.records());
    let sshd = accounts
        .as_ref()
        .and_then(|accounts| part("sign-in", sshd(host, accounts, records.as_deref().unwrap_or_default())));
    let with = |name, read: &dyn Fn(&Accounts) -> Result<_>| accounts.as_ref().and_then(|a| part(name, read(a)));

    Ok(SecurityFacts {
        now: i64::try_from(now)?,
        keys: accounts.as_ref().zip(sshd.as_ref()).and_then(|(accounts, sshd)| {
            // Without the sites, their keys would be missing without a word.
            let records = records.as_deref()?;
            part("keys", keys(host, accounts, sshd, records))
        }),
        key_uses: part("key uses", key_uses(host, since)),
        full_rights: with("full rights", &|accounts| full_rights(host, accounts)),
        listeners: accounts
            .as_ref()
            .and_then(|accounts| part("listeners", listeners(host, accounts))),
        firewall: part("firewall", firewall(host)),
        blocking: part("fail2ban", blocking(host)),
        automatic_updates: part("updates", automatic_updates(host)),
        restart: part("restart", restart(host)),
        sites: accounts
            .as_ref()
            .zip(records.as_deref())
            .and_then(|(accounts, records)| part("site files", sites(host, accounts, records))),
        certificates: records
            .as_deref()
            .filter(|_| certificates)
            .and_then(|records| part("certificates", self::certificates(host, records))),
        sign_in: sshd.map(|sshd| sshd.sign_in),
    })
}

/// The part, or `None` with a word for whoever runs the command by hand.
fn part<T>(name: &str, read: Result<T>) -> Option<T> {
    read.inspect_err(|error| eprintln!("Cannot read the {name}: {error:#}"))
        .ok()
}

/// Every program that this one starts gets the same low priority.
fn step_back() {
    #[cfg(target_os = "linux")]
    // SAFETY: both calls take integer arguments only. PID zero selects this process.
    unsafe {
        const IDLE: libc::c_int = 3 << 13;
        libc::setpriority(libc::PRIO_PROCESS, 0, 15);
        libc::syscall(libc::SYS_ioprio_set, 1, 0, IDLE);
    }
}

fn exec(host: &impl Host, seconds: &str, program: &str, args: &[&str], allowed: &[i32]) -> Result<String> {
    host.run(TIMEOUT, &[&[seconds, program], args].concat(), &[], allowed)
}

fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(TEXT).collect()
}

struct Account {
    name: String,
    uid: u32,
    gid: u32,
    home: String,
    shell: bool,
}

struct Group {
    name: String,
    gid: u32,
    members: Vec<String>,
}

/// `/etc/passwd` and `/etc/group`. Neither has a password in it.
struct Accounts {
    users: Vec<Account>,
    groups: Vec<Group>,
}

impl Accounts {
    fn read(host: &impl Host) -> Option<Self> {
        let file = |path| {
            part(
                "accounts",
                host.config(path)
                    .and_then(|text| text.with_context(|| format!("Missing {path}"))),
            )
        };
        let users = file("/etc/passwd")?
            .lines()
            .filter_map(|line| {
                let fields: Vec<_> = line.split(':').collect();
                let [name, _, uid, gid, _, home, shell] = fields[..] else {
                    return None;
                };
                let last = shell.rsplit('/').next().unwrap_or_default();
                Some(Account {
                    name: name.into(),
                    uid: uid.parse().ok()?,
                    gid: gid.parse().ok()?,
                    home: home.into(),
                    // Without a word there it is /bin/sh.
                    shell: !matches!(last, "nologin" | "false" | "sync" | "halt" | "shutdown"),
                })
            })
            .collect();
        let groups = file("/etc/group")?
            .lines()
            .filter_map(|line| {
                let fields: Vec<_> = line.split(':').collect();
                let [name, _, gid, members] = fields[..] else {
                    return None;
                };
                Some(Group {
                    name: name.into(),
                    gid: gid.parse().ok()?,
                    members: members.split(',').filter(|m| !m.is_empty()).map(Into::into).collect(),
                })
            })
            .collect();
        Some(Self { users, groups })
    }

    fn user(&self, name: &str) -> Option<&Account> {
        self.users.iter().find(|user| user.name == name)
    }

    fn user_name(&self, uid: u32) -> String {
        let user = self.users.iter().find(|user| user.uid == uid);
        user.map_or_else(|| uid.to_string(), |user| user.name.clone())
    }

    fn group_name(&self, gid: u32) -> String {
        let group = self.groups.iter().find(|group| group.gid == gid);
        group.map_or_else(|| gid.to_string(), |group| group.name.clone())
    }

    /// Everyone in a group, also those who have it as their own.
    fn members(&self, name: &str) -> Vec<&str> {
        let Some(group) = self.groups.iter().find(|group| group.name == name) else {
            return Vec::new();
        };
        let own = self.users.iter().filter(|user| user.gid == group.gid);
        let mut members: Vec<_> = own.map(|user| &*user.name).collect();
        members.extend(group.members.iter().map(String::as_str));
        members.sort_unstable();
        members.dedup();
        members
    }
}

struct Sshd {
    sign_in: SignIn,
    /// Where sshd reads the keys of each user that was asked for, with its `%` words.
    key_files: BTreeMap<String, String>,
    /// The user that stands for all sites.
    site: Option<String>,
}

/// What really counts for a user, with every `Match` rule. The rules for all sites are the same, so one
/// site stands for them.
fn sshd(host: &impl Host, accounts: &Accounts, records: &[Record]) -> Result<Sshd> {
    let site = records
        .iter()
        .map(|record| &*record.user)
        .find(|user| accounts.user(user).is_some());
    let sites: BTreeSet<_> = records.iter().map(|record| &*record.user).collect();
    let mut users = vec!["root"];
    users.extend(accounts.user(sokmo_engine::agent::USER).map(|user| &*user.name));
    users.extend(site);
    let people = accounts.users.iter().filter(|user| user.shell);
    for user in people.map(|user| &*user.name) {
        if !users.contains(&user) && !sites.contains(user) {
            users.push(user);
        }
    }
    ensure!(users.len() <= USERS, "Too many users with a shell");

    let mut found = Sshd {
        sign_in: SignIn::default(),
        key_files: BTreeMap::new(),
        site: site.map(Into::into),
    };
    for user in users {
        let who = format!("user={user},host=localhost,addr=127.0.0.1");
        let config = exec(host, "3", "/usr/sbin/sshd", &["-T", "-C", &who], &[0])?;
        let on = |key| ssh_setting(&config, key).is_some_and(|value| value.eq_ignore_ascii_case("yes"));
        ensure!(
            ssh_setting(&config, "passwordauthentication").is_some(),
            "Unknown answer of sshd"
        );
        if user == "root" {
            found.sign_in.ports = config
                .lines()
                .filter_map(|line| line.split_once(' '))
                .filter(|(name, _)| name.eq_ignore_ascii_case("port"))
                .filter_map(|(_, port)| port.trim().parse().ok())
                .collect();
            found.sign_in.penalties =
                ssh_setting(&config, "persourcepenalties").is_some_and(|value| value.trim() != "no");
        }
        if let Some(files) = ssh_setting(&config, "authorizedkeysfile") {
            found.key_files.insert(user.into(), files.into());
        }
        found.sign_in.users.push(UserSignIn {
            user: user.into(),
            password: on("passwordauthentication"),
            keyboard: on("kbdinteractiveauthentication") && on("usepam"),
            root: (user == "root").then(|| ssh_setting(&config, "permitrootlogin").unwrap_or("yes").into()),
            methods: ssh_setting(&config, "authenticationmethods")
                .filter(|methods| *methods != "any")
                .map(short),
        });
    }
    Ok(found)
}

fn keys(host: &impl Host, accounts: &Accounts, sshd: &Sshd, records: &[Record]) -> Result<Vec<KeyFact>> {
    let mut found = Vec::new();
    let sites: BTreeSet<_> = records.iter().map(|record| &*record.user).collect();
    let of_sites = sshd.site.as_ref().and_then(|site| sshd.key_files.get(site));
    let others = sshd
        .key_files
        .iter()
        .filter(|(user, _)| !sites.contains(&***user))
        .map(|(user, files)| (&**user, files));
    let all = others.chain(sites.iter().filter_map(|user| Some((*user, of_sites?))));
    for (name, files) in all {
        let Some(user) = accounts.user(name) else { continue };
        let mut seen = BTreeSet::new();
        for file in files.split_whitespace().filter(|file| *file != "none") {
            let file = file
                .replace("%u", name)
                .replace("%h", &user.home)
                .replace("%U", &user.uid.to_string())
                .replace("%%", "%");
            let file = if file.starts_with('/') {
                file
            } else {
                format!("{}/{file}", user.home)
            };
            if !seen.insert(file.clone()) {
                continue;
            }
            let Some(text) = host.read_from_home(&file, user.uid, KEY_FILE)? else {
                continue;
            };
            found.extend(text.lines().filter_map(key).map(|key| KeyFact {
                user: name.into(),
                file: file.clone(),
                ..key
            }));
        }
    }
    Ok(found)
}

/// One line of `authorized_keys`. Options can stand first, with spaces inside quotes.
fn key(line: &str) -> Option<KeyFact> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let is_kind = |word: &str| ["ssh-", "ecdsa-", "sk-"].iter().any(|start| word.starts_with(start));
    let mut rest = line;
    if !is_kind(rest) {
        let (mut quoted, mut escaped) = (false, false);
        let end = rest.find(|c: char| {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = !quoted,
                _ => return c.is_whitespace() && !quoted,
            }
            false
        })?;
        rest = rest[end..].trim_start();
    }
    let mut words = rest.splitn(3, char::is_whitespace);
    let kind = words.next().filter(|word| is_kind(word))?;
    let blob = STANDARD.decode(words.next()?).ok()?;
    Some(KeyFact {
        fingerprint: format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob))),
        kind: short(kind),
        comment: short(words.next().unwrap_or_default().trim()),
        ..KeyFact::default()
    })
}

/// The newest sign-in with each key. Only lines that root wrote: every site can write to the log and call
/// itself sshd.
fn key_uses(host: &impl Host, since: i64) -> Result<Vec<KeyUse>> {
    let since = format!("--since=@{since}");
    let args = [
        "--no-pager",
        "--quiet",
        "-o",
        "short-unix",
        "-n",
        SIGN_INS,
        &since,
        "--case-sensitive=yes",
        "--grep=^Accepted publickey for ",
        "_UID=0",
        "SYSLOG_IDENTIFIER=sshd",
        // The name since OpenSSH 9.8.
        "SYSLOG_IDENTIFIER=sshd-session",
    ];
    // 1: nobody signed in.
    let output = exec(host, "10", JOURNALCTL, &args, &[0, 1])?;
    let mut newest: BTreeMap<&str, i64> = BTreeMap::new();
    for line in output.lines() {
        let used = || {
            let at = line.split(['.', ' ']).next()?.parse().ok()?;
            let word = line.split_whitespace().find(|word| word.starts_with("SHA256:"))?;
            Some((word, at))
        };
        if let Some((fingerprint, at)) = used() {
            let last = newest.entry(fingerprint).or_insert(at);
            *last = at.max(*last);
        }
    }
    Ok(newest
        .into_iter()
        .map(|(fingerprint, at)| KeyUse {
            fingerprint: short(fingerprint),
            at,
        })
        .collect())
}

fn full_rights(host: &impl Host, accounts: &Accounts) -> Result<Vec<FullRights>> {
    let mut found: BTreeMap<String, Vec<Through>> = BTreeMap::new();
    let mut add = |user: &str, through: Through| {
        let ways = found.entry(short(user)).or_default();
        if !ways.contains(&through) {
            ways.push(through);
        }
    };
    for user in accounts.users.iter().filter(|user| user.uid == 0) {
        add(&user.name, Through::UserId);
    }
    // Their members can start a container that has the whole disk.
    for group in ["docker", "lxd"] {
        for member in accounts.members(group) {
            add(member, Through::Group(group.into()));
        }
    }
    let mut files = vec!["/etc/sudoers".to_owned(), "/etc/sudoers-rs".to_owned()];
    // sudo leaves out names with a dot and copies of an editor.
    let more = host.names("/etc/sudoers.d")?;
    let more = more.iter().filter(|name| !name.contains('.') && !name.ends_with('~'));
    files.extend(more.map(|name| format!("/etc/sudoers.d/{name}")));
    for file in files {
        let Some(text) = host.config(&file)? else { continue };
        for who in everything(&text) {
            if let Some(group) = who.strip_prefix('%') {
                let group = match group.strip_prefix('#') {
                    Some(gid) => accounts.group_name(gid.parse()?),
                    None => group.to_owned(),
                };
                for member in accounts.members(&group) {
                    add(member, Through::Group(group.clone()));
                }
            } else if let Some(uid) = who.strip_prefix('#') {
                add(&accounts.user_name(uid.parse()?), Through::File(file.clone()));
            } else {
                add(&who, Through::File(file.clone()));
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|(user, through)| FullRights { user, through })
        .collect())
}

/// Whom a file for sudo lets do everything. Rules that name programs are not in it.
fn everything(text: &str) -> Vec<String> {
    let text = text.replace("\\\n", " ");
    let mut aliases: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut found = Vec::new();
    let lines: Vec<_> = text
        .lines()
        .map(str::trim)
        // `#1000` is a user, and any other `#` begins a comment.
        .filter(|line| !line.starts_with('#') || line[1..].starts_with(|c: char| c.is_ascii_digit()))
        .collect();
    for line in &lines {
        if let Some((name, users)) = line.strip_prefix("User_Alias").and_then(|rest| rest.split_once('=')) {
            aliases.insert(name.trim(), users.split(',').map(str::trim).collect());
        }
    }
    for line in lines {
        if line.starts_with('@') || line.starts_with("Defaults") {
            continue;
        }
        let Some((left, right)) = line.split_once('=') else {
            continue;
        };
        let Some((users, _)) = left.trim().rsplit_once(char::is_whitespace) else {
            continue;
        };
        if ["User_Alias", "Runas_Alias", "Host_Alias", "Cmnd_Alias", "Cmd_Alias"].contains(&users.trim()) {
            continue;
        }
        // `(root) NOPASSWD: SETENV: ALL, /usr/bin/x`
        let all = right.split(',').any(|command| {
            let command = command.rsplit_once(')').map_or(command, |(_, command)| command);
            command
                .rsplit(':')
                .next()
                .is_some_and(|command| command.trim() == "ALL")
        });
        if !all {
            continue;
        }
        for user in users.split(',').map(str::trim).filter(|user| !user.is_empty()) {
            match aliases.get(user) {
                Some(users) => found.extend(users.iter().map(|user| (*user).to_owned())),
                None => found.push(user.to_owned()),
            }
        }
    }
    found
}

fn listeners(host: &impl Host, accounts: &Accounts) -> Result<Vec<Listener>> {
    let output = exec(host, "3", "/usr/bin/ss", &["-Hltnup"], &[0])?;
    let mut found: Vec<Listener> = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let mut words = line.split_whitespace();
        let protocol = words.next().context("Unknown answer of ss")?;
        let place = words.nth(3).context("Unknown answer of ss")?;
        let (address, port) = place.rsplit_once(':').context("Unknown address")?;
        // `[fe80::1]%eth0` and `127.0.0.53%lo`
        let address = address.split('%').next().unwrap_or_default();
        let programs: Vec<_> = line
            .split_once("users:(")
            .map(|(_, users)| users)
            .into_iter()
            .flat_map(|users| users.split("(\"").skip(1))
            .filter_map(|one| {
                let (name, rest) = one.split_once("\",pid=")?;
                Some((name, rest.split(',').next()?))
            })
            .collect();
        // systemd holds the socket of a program that it starts on demand.
        let program = programs
            .iter()
            .find(|(name, _)| *name != "systemd")
            .or(programs.first());
        let listener = Listener {
            udp: protocol == "udp",
            address: address.trim_matches(['[', ']']).into(),
            port: port.parse().context("Unknown port")?,
            program: program.map(|(name, _)| short(name)),
            user: program
                .and_then(|(_, pid)| owner_of(host, pid))
                .map(|uid| accounts.user_name(uid)),
        };
        // Each worker of a program has a line of its own.
        if !found.contains(&listener) {
            found.push(listener);
        }
    }
    Ok(found)
}

fn owner_of(host: &impl Host, pid: &str) -> Option<u32> {
    let pid: u32 = pid.parse().ok()?;
    let status = std::fs::read_to_string(host.proc().join(pid.to_string()).join("status")).ok()?;
    let uids = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    uids.split_whitespace().next()?.parse().ok()
}

fn firewall(host: &impl Host) -> Result<Firewall> {
    if !host.exists("/usr/sbin/ufw")? {
        return Ok(Firewall::default());
    }
    let output = exec(host, "5", "/usr/sbin/ufw", &["status", "verbose"], &[0])?;
    if output.contains("Status: inactive") {
        return Ok(Firewall::default());
    }
    ensure!(output.contains("Status: active"), "Unknown answer of ufw");
    let default = output
        .lines()
        .find_map(|line| line.strip_prefix("Default: "))
        .context("Unknown answer of ufw")?;
    let rules = output
        .lines()
        .skip_while(|line| !line.starts_with("--"))
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| rule(line).with_context(|| format!("Unknown rule {line}")))
        .collect::<Result<Vec<_>>>()?;
    Ok(Firewall {
        active: true,
        closed: default.starts_with("deny (incoming)") || default.starts_with("reject (incoming)"),
        rules: rules.into_iter().flatten().collect(),
    })
}

/// One line of `ufw status verbose`. Empty for traffic that goes out or through.
fn rule(line: &str) -> Option<Vec<FirewallRule>> {
    let line = line.split_once(" #").map_or(line, |(rule, _)| rule);
    let mut words = line.split_whitespace();
    let mut to: Vec<&str> = Vec::new();
    let action = words.by_ref().find(|word| {
        let action = matches!(*word, "ALLOW" | "DENY" | "REJECT" | "LIMIT");
        if !action {
            to.push(word);
        }
        action
    })?;
    if words.next()? != "IN" {
        return Some(Vec::new());
    }
    let from: Vec<_> = words.filter(|word| !word.starts_with("(log")).collect();
    let v6 = to.contains(&"(v6)") || from.contains(&"(v6)") || [&to, &from].iter().any(|side| side[0].contains("::"));
    let card = to.iter().position(|word| *word == "on");
    let card_name = card.and_then(|at| to.get(at + 1)).map(|name| short(name));
    let to: Vec<_> = to[..card.unwrap_or(to.len())]
        .iter()
        // `22/tcp (OpenSSH)`: the name of a profile follows its ports.
        .take_while(|word| !word.starts_with('(') || **word == "(v6)")
        .filter(|word| **word != "(v6)")
        .collect();
    let is_ports =
        |word: &str| word.starts_with(|c: char| c.is_ascii_digit()) && !word.contains(['.']) && !word.contains("::");
    let ports = to.iter().find(|word| is_ports(word));
    let address = to.iter().find(|word| !is_ports(word) && ***word != "Anywhere");
    let base = FirewallRule {
        allow: matches!(action, "ALLOW" | "LIMIT"),
        ports: None,
        protocol: None,
        from: from.first().filter(|from| **from != "Anywhere").map(|from| short(from)),
        only_on: card_name.or_else(|| address.map(|address| short(address))),
        v6,
    };
    let Some(ports) = ports else {
        let protocol = address.and_then(|address| address.split_once('/')).map(|(_, end)| end);
        let protocol = protocol.filter(|end| matches!(*end, "tcp" | "udp")).map(Into::into);
        return Some(vec![FirewallRule { protocol, ..base }]);
    };
    let (ports, protocol) = match ports.split_once('/') {
        Some((ports, protocol)) => (ports, Some(protocol.to_owned())),
        None => (**ports, None),
    };
    ports
        .split(',')
        .map(|port| {
            let (first, last) = port.split_once(':').unwrap_or((port, port));
            Some(FirewallRule {
                ports: Some((first.parse().ok()?, last.parse().ok()?)),
                protocol: protocol.clone(),
                ..base.clone()
            })
        })
        .collect()
}

fn blocking(host: &impl Host) -> Result<Blocking> {
    const CLIENT: &str = "/usr/bin/fail2ban-client";
    if !host.exists(CLIENT)? {
        return Ok(Blocking::default());
    }
    // 255: it does not run, or has no such jail.
    let output = exec(host, "5", CLIENT, &["status", "sshd"], &[0, 255])?;
    if !output.contains("Status for the jail") {
        return Ok(Blocking::default());
    }
    let settings = host.config("/etc/fail2ban/jail.d/sokmo.local").ok().flatten();
    let setting = |key: &str| {
        settings.as_deref()?.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim())
        })
    };
    Ok(Blocking {
        running: true,
        banned: output
            .lines()
            .find_map(|line| line.split_once("Currently banned:"))
            .and_then(|(_, count)| count.trim().parse().ok()),
        tries: setting("maxretry").and_then(|tries| tries.parse().ok()),
        seconds: setting("bantime").and_then(seconds),
    })
}

/// `1h`, `10m` or `3600`.
fn seconds(text: &str) -> Option<u32> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let unit = match unit {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => return None,
    };
    number.parse::<u32>().ok()?.checked_mul(unit)
}

/// Whether apt's nightly work installs anything, by its settings in force.
pub fn automatic_updates(host: &impl Host) -> Result<bool> {
    let dump = exec(host, "3", "/usr/bin/apt-config", &["dump", "APT::Periodic"], &[0])?;
    let setting = |key: &str| {
        dump.lines().find_map(|line| {
            let value = line.strip_prefix(key)?.trim().trim_end_matches(';');
            Some(value.trim_matches('"').to_owned())
        })
    };
    let off = |value: String| matches!(&*value, "" | "0");
    let runs = setting("APT::Periodic::Unattended-Upgrade ").is_some_and(|value| !off(value))
        && !setting("APT::Periodic::Enable ").is_some_and(off)
        && host.exists("/usr/bin/unattended-upgrade")?;
    if !runs {
        return Ok(false);
    }
    let timer = exec(
        host,
        "3",
        SYSTEMCTL,
        &["is-enabled", "apt-daily-upgrade.timer"],
        &[0, 1, 4],
    )?;
    Ok(timer.trim() == "enabled")
}

fn restart(host: &impl Host) -> Result<Restart> {
    let file = host.owner("/run/reboot-required")?;
    Ok(Restart {
        waits: file.is_some(),
        since: file.map(|file| file.changed),
    })
}

fn sites(host: &impl Host, accounts: &Accounts, records: &[Record]) -> Result<Vec<SiteFacts>> {
    let fact = |path: String| -> Result<Option<PathFact>> {
        Ok(host.owner(&path)?.map(|owner| PathFact {
            user: accounts.user_name(owner.uid),
            group: accounts.group_name(owner.gid),
            mode: owner.mode,
            path,
        }))
    };
    records
        .iter()
        .map(|record| {
            let site = record.site.target()?;
            let env = format!("{}/shared/.env", site.base_dir);
            let cached = format!("{}/current/bootstrap/cache/config.php", site.base_dir);
            let read = |path: &str, most| host.read_from_home(path, record.uid, most).ok().flatten();
            let own = accounts.user(&site.user).map(|user| user.gid);
            let groups = accounts.groups.iter().filter(|group| Some(group.gid) != own);
            Ok(SiteFacts {
                id: record.site.id,
                home: fact(format!("/home/{}", site.user))?,
                folder: fact(site.base_dir.clone())?,
                debug: read(&env, ENVIRONMENT)
                    .as_deref()
                    .and_then(|file| debug_mode(file, record.site.runtime)),
                cached_debug: site
                    .php
                    .is_some()
                    .then(|| read(&cached, CACHED))
                    .flatten()
                    .as_deref()
                    .and_then(cached_debug),
                env: fact(env)?,
                groups: groups
                    .filter(|group| group.members.contains(&site.user))
                    .map(|group| short(&group.name))
                    .collect(),
                user: site.user,
            })
        })
        .collect()
}

/// Asks this server for each name as a visitor would. A name without an answer in time is left out.
fn certificates(host: &impl Host, records: &[Record]) -> Result<Vec<Certificate>> {
    let give_up = Instant::now() + CERTIFICATES;
    let mut found = Vec::new();
    for record in records {
        for name in record.site.target()?.hostnames() {
            if Instant::now() > give_up {
                return Ok(found);
            }
            let args = [
                "s_client",
                "-connect",
                "127.0.0.1:443",
                "-servername",
                &name,
                "-verify_hostname",
                &name,
            ];
            // 1: it gave no certificate. The end of its input ends the connection.
            let Ok(said) = exec(host, "3", "/usr/bin/openssl", &args, &[0, 1]) else {
                continue;
            };
            if let Some(certificate) = certificate(&said) {
                found.push(Certificate {
                    site: record.site.id,
                    name,
                    ..certificate
                });
            }
        }
    }
    Ok(found)
}

/// Reads what `openssl s_client` prints. `None` when nothing answered.
fn certificate(said: &str) -> Option<Certificate> {
    if !said.contains("CONNECTED(") {
        return None;
    }
    let first = |start: &str| said.lines().find_map(|line| line.trim_start().strip_prefix(start));
    let (from, until) = first("v:NotBefore: ")
        .and_then(|dates| dates.split_once("; NotAfter: "))
        .map_or((None, None), |(from, until)| (unix(from), unix(until)));
    Some(Certificate {
        from,
        until,
        issuer: first("i:").and_then(organisation).map(|name| short(&name)),
        trusted: said.contains("Verification: OK"),
        ..Certificate::default()
    })
}

/// `C = US, O = Let's Encrypt, CN = R10`, and without the spaces since OpenSSL 3.2.
fn organisation(name: &str) -> Option<String> {
    let field = |key: &str| {
        let at = name
            .match_indices(key)
            .find(|(at, _)| *at == 0 || name[..*at].ends_with([',', ' ']))?;
        let value = name[at.0 + key.len()..].trim_start().strip_prefix('=')?.trim_start();
        let value = match value.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next(),
            None => value.split(',').next(),
        };
        value.map(|value| value.trim().to_owned())
    };
    field("O").or_else(|| field("CN"))
}

/// `Nov  4 08:38:19 2026 GMT` in Unix seconds.
pub(crate) fn unix(text: &str) -> Option<i64> {
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let words: Vec<_> = text.split_whitespace().collect();
    let [month, day, time, year, "GMT"] = words[..] else {
        return None;
    };
    let month = i64::try_from(MONTHS.find(month)? / 3 + 1).ok()?;
    let (day, year): (i64, i64) = (day.parse().ok()?, year.parse().ok()?);
    let time: Vec<i64> = time.split(':').map(str::parse).collect::<Result<_, _>>().ok()?;
    let [hours, minutes, seconds] = time[..] else {
        return None;
    };
    // Days since 1970, with a year that starts in March so that a leap day is its last one.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hours * 3600 + minutes * 60 + seconds)
}

#[cfg(test)]
mod tests;
