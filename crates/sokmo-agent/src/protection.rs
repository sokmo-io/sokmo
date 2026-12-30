//! Protection of the sites: which requests the web server refuses, and what it refused. See
//! `docs/decisions/0033-protection.md`.
//!
//! The settings of a site are in a file beside its record. An older agent does not know them, and one record
//! that it refuses would stop its work on every site.
//!
//! The web server writes one short line for each request that it refuses. Every five minutes the lines
//! become rows, and once those are saved the lines go away. Nginx writes into a small file system in memory, so
//! whoever sends many requests cannot fill the disk.

pub mod files;

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read};
use std::net::IpAddr;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::protection::{
    Check, Hour, MOST_ROWS, Mode, Protection, RefusedFile, Row, SEEN_DAYS, SETTINGS_LOST, SIGN_IN_STEPS, SITE_STEPS,
    Seen, SignInLimit, SiteLimit, SiteSums, Sums, Uploads, page, shown_path, visitor,
};
use sokmo_engine::{SiteTarget, WebServer};

use crate::host::{self, Host};
use crate::registry::{self, DIR, Record};
use crate::{SYSTEMCTL, system};

const MINUTE: u64 = 60;
const SLOT: u64 = 5 * MINUTE;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// It is there while Caddy has a site to protect, and so writes its log.
const LOGGED: &str = "/var/lib/sokmo/refused-log";
/// The folder of Nginx's log. On the disk it has only a link that leads nowhere. The file system in memory
/// covers it.
const FOLDER: &str = "/var/lib/sokmo/refused";
const MEGABYTES: u64 = 16;
/// More than this is never in a file. Caddy has 2 of 1 MB.
const MOST_READ: u64 = MEGABYTES * 1024 * 1024;

/// Stands in the web server's file of every site that is protected.
const MARK: &str = "# Protection";

const RUNUSER: &str = "/usr/sbin/runuser";

const MOUNT_NAME: &str = "var-lib-sokmo-refused.mount";
const MOUNT_PATH: &str = "/etc/systemd/system/var-lib-sokmo-refused.mount";
/// Wanted and not required: without it Nginx starts all the same, and writes into the link.
const MOUNT: &str = "# Managed by the sokmo-agent package. It is here only while a site is protected.
[Unit]
Description=Refused requests of protected sites, in memory
Before=nginx.service

[Mount]
What=tmpfs
Where=/var/lib/sokmo/refused
Type=tmpfs
Options=size=16m,nr_inodes=64,mode=0700,nosuid,nodev,noexec
# An old process of Nginx has its log open for up to 2 minutes after a reload.
LazyUnmount=yes

[Install]
WantedBy=nginx.service
";

fn path(id: u64) -> String {
    format!("{DIR}/{id}.protection")
}

fn rows_path(id: u64) -> String {
    format!("{DIR}/{id}.refused")
}

/// What a site has of which nobody can read the settings, as far as PHP goes. Its files on the disk stay.
pub fn unread(host: &impl Host, id: u64, slug: &str) -> Result<Protection> {
    Ok(match files::belongs(host, id, slug)? {
        true => Protection {
            mode: Mode::Watch,
            uploads: Some(Uploads {
                arrive: true,
                ..Uploads::default()
            }),
            ..Protection::default()
        },
        false => Protection::default(),
    })
}

/// What this site has. A file that is damaged, or missing while the files of the site still have the checks,
/// is an error and never "off": what works stays, until the panel sends the settings again.
pub fn saved(host: &impl Host, web_server: WebServer, id: u64, slug: &str) -> Result<Result<Protection>> {
    let Some(text) = host.config_lossy(&path(id))? else {
        let file = host.config(&web_server.site_path(slug))?.unwrap_or_default();
        // Without a readable record we cannot rule out a check in the pool. Keep the shared rules.
        let belongs = if file.contains(MARK) {
            Ok(true)
        } else {
            files::belongs(host, id, slug)
        };
        return Ok(belongs.and_then(|present| {
            anyhow::ensure!(!present, "The {SETTINGS_LOST} {id} are missing");
            Ok(Protection::default())
        }));
    };
    let read = match text.contains(char::REPLACEMENT_CHARACTER) {
        true => Err(anyhow!("it has bytes that are no text")),
        false => serde_json::from_str::<Protection>(&text).map_err(anyhow::Error::from),
    };
    Ok(read
        .and_then(|protection| {
            // As strict as with a new one.
            protection.validate()?;
            Ok(protection)
        })
        // In one line, because the panel reads only the last one.
        .map_err(|error| anyhow!("Cannot read the {SETTINGS_LOST} {id}: {error:#}")))
}

/// Before a change that writes the web server's file of a site anew.
pub fn check(host: &impl Host, site: &SiteTarget) -> Result<()> {
    saved(host, system::web_server(host)?, site.id, site.slug())?.map(drop)
}

type Sites = BTreeMap<u64, Result<Protection>>;

fn all(host: &impl Host, records: &[Record]) -> Result<Sites> {
    let web_server = system::web_server(host)?;
    records
        .iter()
        .map(|record| {
            let site = &record.site;
            Ok((site.id, saved(host, web_server, site.id, &site.slug)?))
        })
        .collect()
}

/// Nobody knows what a site with unreadable settings uses of the shared file, so all of it stays there.
fn anything() -> impl Iterator<Item = Protection> {
    SIGN_IN_STEPS
        .into_iter()
        .zip(SITE_STEPS)
        .map(|(sign_in, site)| Protection {
            mode: Mode::On,
            sign_in: Some(SignInLimit {
                path: "/login".into(),
                per_minute: sign_in,
                only_watches: false,
                allowed: Vec::new(),
            }),
            site: Some(SiteLimit {
                per_minute: site,
                allowed: Vec::new(),
                paths: Vec::new(),
            }),
            uploads: Some(Uploads {
                open: true,
                ..Uploads::default()
            }),
            ..Protection::default()
        })
}

fn needed(sites: &Sites) -> bool {
    sites
        .values()
        .any(|site| site.as_ref().map_or(true, Protection::for_web_server))
}

/// `protection apply`. When anything fails, the site has what it had before.
pub fn apply(host: &impl Host, id: u64, next: &Protection, records: &[Record], panel: Option<u16>) -> Result<()> {
    next.validate()?;
    let record = records
        .iter()
        .find(|record| record.site.id == id)
        .context("Unregistered site")?;
    // Nothing would load the settings any more.
    ensure!(!host.exists(&registry::removing(id))?, "Site removal in progress");
    let web_server = system::web_server(host)?;
    let mut sites = all(host, records)?;
    if next.for_web_server() {
        ready(host, web_server);
        // What the site has now stays until its file is another one: Nginx loads both in between.
        share(host, web_server, &sites, Some(next))?;
    }
    let before = host.config_lossy(&path(id))?;
    // Off stands there as a word until the web server has it too. Then the file goes.
    let saved = host.save(&path(id), &serde_json::to_vec(next)?);
    if let Err(error) = saved.and_then(|()| system::reconcile(host, record, records, panel)) {
        match &before {
            Some(text) => host.save(&path(id), text.as_bytes()),
            None => host.install(&path(id), None),
        }
        .with_context(|| format!("Could not put the settings back after {error:#}"))?;
        finish(host, web_server, &sites);
        return Err(error);
    }
    if *next == Protection::default() {
        host.install(&path(id), None)?;
    }
    // Before the shared file: what strangers get can be a copy of the site's file.
    crate::visitors::follow(host, id);
    sites.insert(id, Ok(next.clone()));
    finish(host, web_server, &sites);
    Ok(())
}

/// Before the files of the sites, after an update of the agent.
pub fn configure(host: &impl Host, records: &[Record]) -> Result<()> {
    let web_server = system::web_server(host)?;
    let sites = all(host, records)?;
    if needed(&sites) {
        let mounted = place(host, web_server);
        share(host, web_server, &sites, None)?;
        mounted?;
    }
    for site in sites.into_values() {
        site?;
    }
    Ok(())
}

/// After the files of the sites, and after a new list of Cloudflare.
pub fn refresh(host: &impl Host, records: &[Record]) -> Result<()> {
    let web_server = system::web_server(host)?;
    finish(host, web_server, &all(host, records)?);
    Ok(())
}

/// After the web server's file of a removed site is gone, and before its record: without that nobody would find
/// these again.
pub fn forget(host: &impl Host, id: u64) -> Result<()> {
    // A count that has begun would write the rows back.
    let _lock = lock(host)?;
    for path in [path(id), rows_path(id)] {
        if host.exists(&path)? {
            host.install(&path, None)?;
        }
    }
    Ok(())
}

/// Held by whoever counts, or takes away what is counted.
const LOCK: &str = "sokmo-refused.lock";

fn lock(host: &impl Host) -> Result<host::Lock> {
    host::lock(host.lock_dir().join(LOCK))
}

fn share(host: &impl Host, web_server: WebServer, sites: &Sites, next: Option<&Protection>) -> Result<()> {
    let Some(path) = web_server.protection_path() else {
        return Ok(());
    };
    let unread: Vec<_> = match sites.values().any(Result::is_err) {
        true => anything().collect(),
        false => Vec::new(),
    };
    let read = sites.values().filter_map(|site| site.as_ref().ok());
    // When nobody knows which list the web server has, the one of this agent stands in until the panel sends
    // its own. Never none: a limit would then count Cloudflare as one visitor.
    let cloudflare = crate::cloudflare::current(host, web_server).unwrap_or_default();
    let text = web_server.protection(read.chain(&unread).chain(next), &cloudflare);
    system::change_web_server(host, web_server, [(path, text.as_deref())], || Ok(()))
}

/// Takes away what no site needs any more. The sites are right without it, so nothing here fails a command.
fn finish(host: &impl Host, web_server: WebServer, sites: &Sites) {
    let done = share(host, web_server, sites, None).and_then(|()| {
        if needed(sites) {
            return Ok(());
        }
        if host.exists(LOGGED)? {
            // They have addresses in them. The file itself stays: Caddy keeps it open, also for the next site.
            let _lock = lock(host)?;
            host.forget_refused(&host.refused(web_server)?)?;
            host.install(LOGGED, None)?;
        }
        let installed = host.exists(MOUNT_PATH)?;
        let Some(pending) = system::loading::begin(host, "/var/lib/sokmo/refused-mount-removing", installed)? else {
            return Ok(());
        };
        if installed {
            host.exec(SYSTEMCTL, &["disable", "--now", MOUNT_NAME])?;
            host.install(MOUNT_PATH, None)?;
        }
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        host.link(FOLDER, &BTreeMap::new())?;
        pending.finish(host)
    });
    if let Err(error) = done {
        eprintln!("Cannot renew what the protected sites share: {error:#}");
    }
}

/// A site is protected also when nobody can count what was refused.
fn ready(host: &impl Host, web_server: WebServer) {
    if let Err(error) = place(host, web_server) {
        eprintln!("Refused requests are not counted: {error:#}");
    }
}

/// Makes room for the log. For Nginx its folder comes first: when the mount fails, Nginx finds the link there.
fn place(host: &impl Host, web_server: WebServer) -> Result<()> {
    if web_server != WebServer::Nginx {
        if !host.exists(LOGGED)? {
            host.save(LOGGED, b"")?;
        }
        return Ok(());
    }
    let active = host.run(SYSTEMCTL, &["is-active", MOUNT_NAME], &[], &[0, 3, 4])?.trim() == "active";
    if !active {
        let nowhere = [("requests.log".to_owned(), "/dev/null".to_owned())];
        host.link(FOLDER, &nowhere.into())?;
    }
    system::change_unit(host, MOUNT_PATH, MOUNT)?;
    system::turn_on(host, MOUNT_NAME)?;
    if !active && host.exists(web_server.protection_path().unwrap_or_default())? {
        // Nginx still writes to where the link leads.
        crate::reload_web_server(host, web_server)?;
    }
    Ok(())
}

/// Caddy's check of its files opens the log too, as root. If it made the file, Caddy itself could not write
/// there and would refuse to load.
pub fn before_check(host: &impl Host, web_server: WebServer) -> Result<()> {
    if web_server != WebServer::Caddy || !host.exists(LOGGED)? {
        return Ok(());
    }
    let log = web_server.refused_path();
    if host
        .exec(RUNUSER, &["-u", "caddy", "--", "/usr/bin/touch", log])
        .is_err()
    {
        host.exec("/usr/bin/chown", &["--no-dereference", "caddy:caddy", log])?;
    }
    Ok(())
}

/// What the web server wrote and nobody has counted yet.
#[derive(Debug, Default)]
pub struct Lines {
    pub text: Vec<u8>,
    /// Some were lost.
    pub cut: bool,
    parts: Vec<Part>,
}

/// What was read of one file.
#[derive(Debug)]
struct Part {
    file: File,
    from: u64,
    to: u64,
    full: bool,
    then: Then,
}

/// How lines that were counted leave a file.
#[derive(Debug)]
enum Then {
    /// Nginx always writes at the end, so its file can be empty again.
    Empty,
    /// Caddy knows how much it wrote, and after a new file it goes on at that place whatever the length is.
    /// Zeros stand there instead.
    Wipe,
    /// Nobody writes there any more.
    Remove(PathBuf),
    /// Several programs write there, each for a moment with a lock. The file belongs to the site, whose user can
    /// keep the lock for ever, so nobody waits for it: [`Kept::counted`] knows these lines the next time.
    Locked,
}

impl Part {
    fn empty(&self) -> Result<()> {
        if self.full || self.file.metadata()?.len() == self.to {
            return Ok(self.file.set_len(0)?);
        }
        self.wipe()
    }

    fn wipe(&self) -> Result<()> {
        let zeros = vec![0; usize::try_from(self.to - self.from)?];
        Ok(self.file.write_all_at(&zeros, self.from)?)
    }
}

impl Lines {
    fn read(&mut self, file: File, then: Then) -> Result<()> {
        let mut text = Vec::new();
        (&file).take(MOST_READ).read_to_end(&mut text)?;
        let from = text.iter().position(|b| *b != 0).unwrap_or(text.len());
        // The last line may not be whole yet.
        let to = text[from..]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(from, |at| from + at + 1);
        // Nginx loses lines when there is no room for them. When Caddy began two files, it removed the first.
        let full = text.len() as u64 + 64 * 1024 >= MOST_READ;
        self.cut |= full || (matches!(then, Then::Remove(_)) && from == 0);
        self.text.extend(&text[from..to]);
        self.parts.push(Part {
            file,
            from: from as u64,
            to: to as u64,
            full,
            then,
        });
        Ok(())
    }

    /// Takes them out of the files. Lines that came since they were read stay. Gives whether all of these are gone.
    pub fn forget(&self) -> Result<bool> {
        let mut gone = true;
        for part in &self.parts {
            match &part.then {
                Then::Remove(path) => match fs::remove_file(path) {
                    // Caddy keeps only so many of them and was faster.
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    removed => removed?,
                },
                Then::Empty => part.empty()?,
                Then::Wipe => part.wipe()?,
                Then::Locked => match part.file.try_lock() {
                    Ok(()) => {
                        let done = part.empty();
                        part.file.unlock()?;
                        done?;
                    }
                    Err(TryLockError::WouldBlock) => gone = false,
                    Err(TryLockError::Error(error)) => return Err(error.into()),
                },
            }
        }
        Ok(gone)
    }
}

fn open(path: &Path) -> Result<Option<File>> {
    // Without the memory it is a link that leads nowhere.
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound || error.raw_os_error() == Some(libc::ELOOP) => {
            return Ok(None);
        }
        Err(error) => return Err(error).with_context(|| path.display().to_string()),
    };
    Ok(file.metadata()?.is_file().then_some(file))
}

fn nginx_lines(path: &Path) -> Result<Lines> {
    let mut lines = Lines::default();
    if let Some(file) = open(path)? {
        lines.read(file, Then::Empty)?;
    }
    Ok(lines)
}

/// `held`: files that Caddy still writes to, although they have no name any more.
fn caddy_lines(path: &Path, held: Vec<File>) -> Result<Lines> {
    let mut files: Vec<_> = open(path)?.into_iter().map(|file| (file, Then::Wipe)).collect();
    for old in rolled(path)? {
        if let Some(file) = open(&old)? {
            files.push((file, Then::Remove(old)));
        }
    }
    files.extend(held.into_iter().map(|file| (file, Then::Wipe)));
    let mut lines = Lines::default();
    let mut known = Vec::new();
    for (file, then) in files {
        // Caddy can begin a new file between two of these steps, and then the first one has another name.
        let number = file.metadata()?.ino();
        if !known.contains(&number) {
            known.push(number);
            lines.read(file, then)?;
        }
    }
    Ok(lines)
}

/// The full files. Caddy puts the time after the name.
fn rolled(path: &Path) -> Result<Vec<PathBuf>> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_stem().and_then(|name| name.to_str())) else {
        return Ok(Vec::new());
    };
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let file = entry?.path();
        let of_log = |file: &str| file.starts_with(&format!("{name}-")) && file.ends_with(".log");
        if file.file_name().and_then(|file| file.to_str()).is_some_and(of_log) {
            files.push(file);
        }
    }
    files.sort();
    Ok(files)
}

/// Caddy opens a log once and keeps it, also through a reload and while no site needs it. When somebody deletes
/// the file, Caddy goes on writing to it until 1 MB is full, and only its process still leads there.
fn held(host: &(impl Host + ?Sized), path: &str) -> Result<Vec<File>> {
    let asked = ["show", "--property=MainPID", "--value", WebServer::Caddy.unit()];
    let pid = host.run(SYSTEMCTL, &asked, &[], &[0])?;
    let entries = match fs::read_dir(host.proc().join(pid.trim()).join("fd")) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let gone = PathBuf::from(format!("{path} (deleted)"));
    let mut files = Vec::new();
    for entry in entries {
        let link = entry?.path();
        if fs::read_link(&link).is_ok_and(|to| to == gone)
            // Caddy can close it at any time.
            && let Ok(file) = OpenOptions::new().read(true).write(true).open(&link)
            && file.metadata()?.is_file()
        {
            files.push(file);
        }
    }
    Ok(files)
}

struct Request {
    site: u64,
    at: u64,
    check: Check,
    path: String,
    address: IpAddr,
}

/// A line of the format in the shared file of Nginx.
#[derive(Deserialize)]
struct NginxLine {
    at: f64,
    site: String,
    check: Check,
    path: String,
    address: IpAddr,
}

/// What is needed of a line of Caddy.
#[derive(Deserialize)]
struct CaddyLine {
    ts: f64,
    request: CaddyRequest,
}

#[derive(Deserialize)]
struct CaddyRequest {
    remote_ip: IpAddr,
    client_ip: Option<IpAddr>,
    host: String,
    uri: String,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "`as` stops at both ends"
)]
fn seconds(at: f64) -> u64 {
    at as u64
}

/// A stranger wrote parts of the line, so it can be no UTF-8. One that says nothing is left out.
fn request(line: &[u8], web_server: WebServer, names: &HashMap<String, u64>) -> Option<Request> {
    let line = String::from_utf8_lossy(line);
    match web_server {
        WebServer::Nginx => {
            let line: NginxLine = serde_json::from_str(&line).ok()?;
            Some(Request {
                site: line.site.parse().ok()?,
                at: seconds(line.at),
                check: line.check,
                path: shown_path(line.path.as_bytes()),
                address: line.address,
            })
        }
        WebServer::Caddy => {
            let CaddyLine { ts, request } = serde_json::from_str(&line).ok()?;
            let name = request.host.rsplit_once(':').map_or(&*request.host, |(name, _)| name);
            let path = shown_path(request.uri.as_bytes());
            Some(Request {
                site: *names.get(&name.to_ascii_lowercase())?,
                at: seconds(ts),
                check: page(&path)?,
                path,
                address: request.client_ip.unwrap_or(request.remote_ip),
            })
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// When something was lost.
    cut: Option<u64>,
    hours: BTreeMap<u64, Hour>,
    rows: Vec<Row>,
    files: Vec<RefusedFile>,
    /// How much of the log of files is in here already, and what it was. Only until the log is emptied, which comes
    /// after this is saved and can fail.
    #[serde(skip_serializing_if = "Option::is_none")]
    counted: Option<(usize, u64)>,
}

/// Another clock, or a line of long ago, counts as now.
fn moment(at: u64, now: u64) -> u64 {
    if at > now || at.saturating_add(DAY) < now {
        now
    } else {
        at
    }
}

impl Kept {
    fn load(host: &impl Host, id: u64) -> Result<Self> {
        // A damaged file costs the rows of two weeks, not the counting.
        Ok(host
            .config_lossy(&rows_path(id))?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    }

    fn forget_old(&mut self, now: u64) {
        let first = now.saturating_sub(SEEN_DAYS * DAY);
        self.cut = self.cut.filter(|at| *at >= first);
        self.hours.retain(|at, _| *at + HOUR > first);
        self.rows.retain(|row| row.at + SLOT > first);
        self.files.retain(|file| file.at >= first);
        if self.hours.is_empty() {
            self.counted = None;
        }
    }

    fn add(&mut self, requests: Vec<Request>, now: u64) {
        // In one minute, from one visitor, for one page.
        let mut minutes: BTreeMap<_, u64> = BTreeMap::new();
        for request in requests {
            let Some(address) = visitor(request.address) else {
                continue;
            };
            let at = moment(request.at, now);
            let hour = self.hours.entry(at / HOUR * HOUR).or_default();
            *hour.refused.entry(request.check).or_default() += 1;
            let key = (
                at / SLOT * SLOT,
                request.check,
                request.path,
                address.to_string(),
                at / MINUTE,
            );
            *minutes.entry(key).or_default() += 1;
        }
        let key = |row: &Row| (row.at, row.check, row.path.clone(), row.address.to_string());
        let mut rows: BTreeMap<_, _> = self.rows.drain(..).map(|row| (key(&row), row)).collect();
        for ((slot, check, path, address, _), count) in minutes {
            let Ok(network) = address.parse() else { continue };
            let row = rows.entry((slot, check, path.clone(), address)).or_insert_with(|| Row {
                at: slot,
                check,
                path,
                address: network,
                count: 0,
                most: 0,
            });
            row.count += count;
            row.most = row.most.max(count);
        }
        self.rows = rows.into_values().collect();

        let mut visitors: BTreeMap<_, std::collections::HashSet<_>> = BTreeMap::new();
        for row in &self.rows {
            visitors
                .entry((row.at / HOUR * HOUR, row.check))
                .or_default()
                .insert(row.address);
        }
        for ((hour, check), visitors) in visitors {
            if let Some(hour) = self.hours.get_mut(&hour) {
                let known = hour.visitors.entry(check).or_default();
                *known = (*known).max(visitors.len() as u64);
            }
        }

        if self.rows.len() > MOST_ROWS {
            // A flood from everywhere has rows of 1. They must not push out who comes back every day.
            self.rows.sort_by_key(|row| std::cmp::Reverse((row.count, row.at)));
            self.rows.truncate(MOST_ROWS);
            self.rows.sort_by_key(|row| row.at);
            self.cut = Some(now);
        }
    }
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

/// The timer that counts what PHP uses calls this too.
pub fn count(host: &impl Host) -> Result<()> {
    let records = count_at(host, now()?)?;
    files::look_after(host, &records);
    Ok(())
}

/// Reads what is new, and gives the sites that a record says are here.
fn count_at(host: &impl Host, now: u64) -> Result<Vec<Record>> {
    let _lock = lock(host)?;
    let records: Vec<_> = host
        .entries()?
        .into_iter()
        .filter_map(|(_, record)| record.ok())
        .collect();
    let mut kept = BTreeMap::new();
    for record in &records {
        let id = record.site.id;
        // Each by itself: what a site has in its own folder must not stop the others.
        if let Err(error) = files::keep(host, record, now) {
            eprintln!("The uploaded files of site {id} are not counted: {error:#}");
        }
        if host.exists(&path(id))? || host.exists(&rows_path(id))? {
            kept.insert(id, Kept::load(host, id)?);
        }
    }
    if kept.is_empty() {
        return Ok(records);
    }
    let web_server = system::web_server(host)?;
    let mut names = HashMap::new();
    if web_server == WebServer::Caddy {
        for record in &records {
            let hosts = record.site.target()?.hostnames();
            names.extend(hosts.into_iter().map(|name| (name, record.site.id)));
        }
    }
    let lines = host.refused(web_server)?;
    let mut requests: BTreeMap<u64, Vec<Request>> = BTreeMap::new();
    for request in lines
        .text
        .split(|b| *b == b'\n')
        .filter_map(|line| request(line, web_server, &names))
    {
        requests.entry(request.site).or_default().push(request);
    }
    let save = |id: u64, kept: &Kept| match *kept == Kept::default() {
        true if !host.exists(&rows_path(id))? => Ok(()),
        true => host.install(&rows_path(id), None),
        false => host.save(&rows_path(id), &serde_json::to_vec(kept)?),
    };
    let mut saved: Vec<(u64, Kept)> = Vec::new();
    for (id, kept) in &mut kept {
        let before = kept.clone();
        kept.forget_old(now);
        if lines.cut {
            kept.cut = Some(now);
        }
        kept.add(requests.remove(id).unwrap_or_default(), now);
        if *kept == before && *kept != Kept::default() {
            continue;
        }
        if let Err(error) = save(*id, kept) {
            // The next count reads the same lines, so no site may have them yet. The newest goes first: its
            // rows can have taken the room that the older ones need.
            for (id, before) in saved.iter().rev() {
                let _ = save(*id, before);
            }
            return Err(error);
        }
        saved.push((*id, before));
    }
    // Only now. If the agent stops before this, the next count adds the same lines once more.
    host.forget_refused(&lines)?;
    Ok(records)
}

/// `protection sums`: for the panel, which keeps them. `since` is in seconds since 1970.
pub fn sums(host: &impl Host, since: u64) -> Result<Sums> {
    sums_at(host, since, now()?)
}

fn sums_at(host: &impl Host, since: u64, now: u64) -> Result<Sums> {
    let mut sites = Vec::new();
    let records = count_at(host, now)?;
    let through = crate::usage::hours(host)?;
    // One with unreadable settings is left out, and then the panel sends them again.
    let sites_now = all(host, &records)?;
    for record in &records {
        let id = record.site.id;
        let Some(Ok(protection)) = sites_now.get(&id) else {
            continue;
        };
        let own_prepend = || -> Result<bool> {
            Ok(record.site.php.is_some() && files::has_own(host, record, &record.site.target()?))
        };
        if !protection.is_active() {
            // Nothing is counted. Whether files can be checked is still a question for whoever turns that on.
            if protection.mode != Mode::Off && record.site.php.is_some() {
                sites.push(SiteSums {
                    site: id,
                    own_prepend: own_prepend()?,
                    ..SiteSums::default()
                });
            }
            continue;
        }
        let mut hours = Kept::load(host, id)?.hours;
        if record.site.php.is_some() {
            for hour in hours.values_mut() {
                hour.through = Some(0);
            }
            for (at, count) in through.get(&id).into_iter().flatten() {
                hours.entry(*at).or_default().through = Some(*count);
            }
        }
        hours.retain(|at, _| at + HOUR > since);
        sites.push(SiteSums {
            site: id,
            hours,
            own_prepend: own_prepend()?,
            no_file: record
                .installed
                .contains_key(&sokmo_engine::uploads::file_path(&record.site.slug))
                && !files::is_named(host, &record.site.slug)?,
        });
    }
    Ok(Sums { read_at: now, sites })
}

/// `protection seen`: with addresses, for somebody who looks at the page of this site.
pub fn seen(host: &impl Host, id: u64) -> Result<Seen> {
    crate::registry::one(host, id)?;
    let now = now()?;
    let records = count_at(host, now)?;
    anyhow::ensure!(records.iter().any(|record| record.site.id == id), "Unregistered site");
    let kept = Kept::load(host, id)?;
    Ok(Seen {
        read_at: now,
        cut: kept.cut.is_some(),
        rows: kept.rows.into(),
        files: kept.files.into(),
    })
}

/// See [`Host::refused`].
pub fn refused(host: &(impl Host + ?Sized), web_server: WebServer) -> Result<Lines> {
    let path = web_server.refused_path();
    match web_server {
        WebServer::Nginx => nginx_lines(path.as_ref()),
        WebServer::Caddy => caddy_lines(path.as_ref(), held(host, path)?),
    }
}

#[cfg(test)]
mod tests;
