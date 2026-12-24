//! What waits to be updated, and what still runs files that an update replaced.
//!
//! Every 3 hours `look` reads each package source by itself, so that a broken one cannot hide
//! behind the others. `refresh` runs after each change of packages: a PHP site keeps the old files
//! until it is reloaded. Neither of them installs anything; unattended-upgrades does that.
//! After `refresh`, [`crate::changes`] asks the sites whether they still answer.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::known::Known;
use sokmo_engine::updates::{
    OldFiles, OldFilesKind, SourceKind, SourceProblem, UpdateSource, UpdatesStatus, WaitingUpdate,
};

use crate::SYSTEMCTL;
use crate::changes::Changes;
use crate::host::{self, Host, System};
use crate::php::{self, Php};
use crate::registry::{self, Record};
use crate::system::change;

mod waiting;

const STATE: &str = "/var/lib/sokmo/updates.json";
pub const LOOK_LOCK: &str = "/run/sokmo-updates.lock";
/// Older agents refresh under this lock too.
const REFRESH_LOCK: &str = "/run/sokmo-php.lock";
pub const DPKG_LOCK: &str = "/var/lib/dpkg/lock-frontend";
/// apt's own daily work holds this lock while it reads the lists and while unattended-upgrades
/// installs. See `apt.systemd.daily`.
pub const DAILY_LOCK: &str = "/var/lib/apt/daily_lock";

const SERVICE_PATH: &str = "/etc/systemd/system/sokmo-updates.service";
const SERVICE: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Look for package updates
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=/usr/sbin/sokmo-agent updates look
StandardInput=null
Nice=10
IOSchedulingClass=idle
TimeoutStartSec=1h
";

/// The delay is random between servers and the same each time on one server.
const TIMER_PATH: &str = "/etc/systemd/system/sokmo-updates.timer";
const TIMER: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Look for package updates every 3 hours

[Timer]
OnCalendar=00/3:00
RandomizedDelaySec=179min
FixedRandomDelay=true
AccuracySec=1min
Persistent=true

[Install]
WantedBy=timers.target
";

/// The hook starts a unit and does not wait for it, so no failure or delay reaches apt or dpkg.
const HOOK_PATH: &str = "/etc/apt/apt.conf.d/55sokmo-updates";
const HOOK: &str = r#"// Managed by the sokmo-agent package.
DPkg::Post-Invoke { "if [ -x /usr/sbin/sokmo-agent ]; then /usr/bin/systemd-run --quiet --no-block --collect /usr/sbin/sokmo-agent updates refresh </dev/null >/dev/null 2>&1 || true; fi"; };
"#;

/// needrestart leaves these alone too: a restart would cut off logins, the network or containers,
/// or leave an install halfway.
const ONLY_WITH_THE_SERVER: [&str; 21] = [
    "init.scope",
    "dbus",
    "systemd-logind",
    "getty@",
    "serial-getty@",
    "network",
    "NetworkManager",
    "ModemManager",
    "wpa_supplicant",
    "openvpn",
    "wg-quick",
    "strongswan",
    "bird",
    "frr",
    "docker",
    "containerd",
    "libvirt",
    "virtlogd",
    "virtlockd",
    "lxcfs",
    "unattended-upgrades.service",
];

pub fn execute(args: &[&str], data: &[u8]) -> Result<()> {
    ensure!(data.is_empty(), "Unexpected input");
    let updates = Updates::new(&System);
    match args {
        ["status"] => {
            println!("{}", serde_json::to_string(&answer(&updates)?)?);
            Ok(())
        }
        ["look"] => updates.look(),
        ["refresh"] => {
            let changes = Changes::new(&System);
            // Now, because apt's daily work can end while this waits.
            let mut automatic = changes.daily_work()?;
            let refreshed = (|| {
                let _lock = host::lock(REFRESH_LOCK)?;
                automatic = changes.wait(automatic)?;
                let reloaded = updates.reload_sites();
                updates.recount(true)?;
                reloaded
            })();
            refreshed.and(changes.check(automatic))
        }
        ["check"] => {
            let changes = Changes::new(&System);
            changes.check(changes.daily_work()?)
        }
        ["restart"] => {
            let _lock = host::lock(REFRESH_LOCK)?;
            let restarted = updates.reload_sites().and(updates.restart_services());
            let records = records()?;
            // A site answers its open requests first, and a worker finishes its job.
            let give_up = Instant::now() + Duration::from_secs(15);
            while Instant::now() < give_up
                && updates
                    .old_files(&records)?
                    .iter()
                    .any(|old| old.kind == OldFilesKind::PhpSite)
            {
                std::thread::sleep(Duration::from_secs(1));
            }
            println!("{}", serde_json::to_string(&answer(&updates)?)?);
            restarted
        }
        _ => bail!("Unknown operation"),
    }
}

fn answer(updates: &Updates<'_, System>) -> Result<UpdatesStatus> {
    let mut status = updates.status(&records()?)?;
    status.changes = Changes::new(&System)
        .status()
        .inspect_err(|error| eprintln!("Cannot tell what changed: {error:#}"))
        .ok();
    Ok(status)
}

/// On every server, whatever its role. The package's postinst comes here while dpkg runs, so this
/// never calls apt.
pub fn configure(host: &impl Host) -> Result<()> {
    change(
        host,
        [
            (SERVICE_PATH, Some(SERVICE)),
            (TIMER_PATH, Some(TIMER)),
            (HOOK_PATH, Some(HOOK)),
        ],
        || {
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
            // A timer that already waits would keep its old times.
            host.exec(SYSTEMCTL, &["reenable", "sokmo-updates.timer"])?;
            host.exec(SYSTEMCTL, &["restart", "sokmo-updates.timer"])?;
            Ok(())
        },
    )?;
    if host.config(STATE)?.is_none() {
        host.exec(SYSTEMCTL, &["--no-block", "start", "sokmo-updates.service"])?;
    }
    Ok(())
}

/// Whether a database program still runs files that an update replaced, so a restart has a purpose.
pub fn database_is_old(host: &impl Host, kind: DatabaseKind) -> Result<bool> {
    let wanted = match kind {
        DatabaseKind::Postgresql => OldFilesKind::Postgresql,
        DatabaseKind::Mysql | DatabaseKind::Mariadb => OldFilesKind::Mysql,
    };
    let units = Updates::new(host).old_units()?;
    Ok(units.keys().any(|unit| service_kind(unit) == wanted))
}

fn records() -> Result<Vec<Record>> {
    if System.exists(registry::DIR)? {
        registry::load()
    } else {
        Ok(Vec::new())
    }
}

/// What the last look found.
#[derive(Default, Serialize, Deserialize)]
struct State {
    sources: Vec<Read>,
    /// `None` when apt could not say.
    waiting: Option<Vec<WaitingUpdate>>,
    /// The package lists and the installed packages that `waiting` was counted from.
    #[serde(default)]
    basis: String,
}

/// One file with package sources.
#[derive(Clone, Serialize, Deserialize)]
struct Read {
    file: String,
    #[serde(flatten)]
    source: UpdateSource,
}

/// What a file with sources points to.
struct Target {
    kind: SourceKind,
    name: String,
    /// The start of the names of its lists, one for each suite.
    lists: Vec<String>,
}

struct Updates<'a, H> {
    host: &'a H,
    proc: PathBuf,
    /// `/etc/apt`
    etc: PathBuf,
    /// `/var/lib/apt/lists`
    lists: PathBuf,
    dpkg: PathBuf,
    daily_lock: PathBuf,
    look_lock: PathBuf,
    patience: Duration,
}

impl<'a, H: Host> Updates<'a, H> {
    fn new(host: &'a H) -> Self {
        Self {
            host,
            proc: "/proc".into(),
            etc: "/etc/apt".into(),
            lists: "/var/lib/apt/lists".into(),
            dpkg: "/var/lib/dpkg/status".into(),
            daily_lock: DAILY_LOCK.into(),
            look_lock: LOOK_LOCK.into(),
            patience: Duration::from_secs(10 * 60),
        }
    }

    fn state(&self) -> Result<Option<State>> {
        // An unreadable file, such as one from a newer agent, is like no file: the next look writes it.
        Ok(self
            .host
            .config(STATE)?
            .and_then(|text| serde_json::from_str(&text).ok()))
    }

    fn save(&self, state: &State) -> Result<()> {
        self.host.save(STATE, &serde_json::to_vec(state)?)
    }

    /// Reads every source, then counts what waits.
    fn look(&self) -> Result<()> {
        let _lock = host::lock(&self.look_lock)?;
        let before = self.state()?.map(|state| state.sources).unwrap_or_default();
        // Held to the end, so apt's own daily work waits for this look, as this one waits for it.
        let daily = self.daily()?;
        let mut sources = Vec::new();
        for file in self.source_files()? {
            let target = match self.target(&file) {
                Ok(Some(target)) => target,
                // Only comments, or switched off.
                Ok(None) => continue,
                Err(_) => Target {
                    kind: SourceKind::Other,
                    name: file.rsplit('/').next().unwrap_or(&file).into(),
                    lists: Vec::new(),
                },
            };
            let problem = if daily.is_none() {
                Some(SourceProblem::Busy)
            } else if target.lists.is_empty() {
                Some(SourceProblem::Unreadable)
            } else {
                self.read(&file, &target)?
            };
            let read_at = if problem.is_none() {
                Some(now()?)
            } else {
                before
                    .iter()
                    .find(|read| read.file == file)
                    .and_then(|read| read.source.read_at)
            };
            sources.push(Read {
                file,
                source: UpdateSource {
                    kind: target.kind,
                    name: target.name,
                    read_at,
                    problem,
                },
            });
        }
        for (kind, name) in self.expected()? {
            if !sources.iter().any(|read| read.source.kind == kind) {
                sources.push(Read {
                    file: String::new(),
                    source: UpdateSource {
                        kind,
                        name: name.into(),
                        read_at: None,
                        problem: Some(SourceProblem::Missing),
                    },
                });
            }
        }
        let basis = self.basis();
        self.save(&State {
            sources,
            waiting: self.count(),
            basis,
        })
    }

    /// Counts again if packages or lists changed since. Keeps the old answer if a look is at work,
    /// which ends with its own count.
    fn recount(&self, force: bool) -> Result<Option<State>> {
        let Some(_lock) = host::try_lock(&self.look_lock)? else {
            return self.state();
        };
        let Some(mut state) = self.state()? else {
            return Ok(None);
        };
        let basis = self.basis();
        if force || state.basis != basis || basis.is_empty() {
            state.waiting = self.count();
            state.basis = basis;
            self.save(&state)?;
        }
        Ok(Some(state))
    }

    fn status(&self, records: &[Record]) -> Result<UpdatesStatus> {
        let state = self.recount(false)?.unwrap_or_default();
        let mut sources: Vec<UpdateSource> = state.sources.into_iter().map(|read| read.source).collect();
        // Someone can empty the folder between two looks. Then nothing waits, as far as apt knows.
        if !self.has_lists("", "_Packages") {
            for source in &mut sources {
                source.read_at = None;
                source.problem.get_or_insert(SourceProblem::Unreadable);
            }
        }
        Ok(UpdatesStatus {
            now: now()?,
            sources: sources.into(),
            waiting: state.waiting.map(Known::from),
            old_files: self.old_files(records)?.into(),
            changes: None,
        })
    }

    /// `None` when apt could not say, or said something this version does not understand.
    fn count(&self) -> Option<Vec<WaitingUpdate>> {
        waiting::count(self.host)
            .inspect_err(|error| eprintln!("Cannot tell what waits: {error:#}"))
            .ok()
    }

    /// Changes with each install and each new list.
    fn basis(&self) -> String {
        [&self.dpkg, &self.lists]
            .map(|file| {
                let time = fs::metadata(file).and_then(|m| m.modified()).ok()?;
                Some(time.duration_since(UNIX_EPOCH).ok()?.as_nanos().to_string())
            })
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .map(|times| times.join(" "))
            .unwrap_or_default()
    }

    /// `None` when apt's own daily work goes on for too long.
    fn daily(&self) -> Result<Option<host::Lock>> {
        let give_up = Instant::now() + self.patience;
        loop {
            if let Some(lock) = host::try_lock(&self.daily_lock)? {
                return Ok(Some(lock));
            }
            if Instant::now() >= give_up {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_secs(5).min(self.patience));
        }
    }

    /// The files apt reads its sources from, by its own rules for names.
    fn source_files(&self) -> Result<Vec<String>> {
        let main = self.etc.join("sources.list");
        let mut files = Vec::new();
        if main.is_file() {
            files.push(main);
        }
        match fs::read_dir(self.etc.join("sources.list.d")) {
            Ok(entries) => {
                for entry in entries {
                    let path = entry?.path();
                    if matches!(path.extension().and_then(|e| e.to_str()), Some("list" | "sources")) && path.is_file() {
                        files.push(path);
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        files.sort();
        files
            .into_iter()
            .map(|file| Ok(file.to_str().context("Invalid file name")?.to_owned()))
            .collect()
    }

    /// What a file points to. `None` when it has no active source.
    fn target(&self, file: &str) -> Result<Option<Target>> {
        let list = format!("Dir::Etc::sourcelist={file}");
        let output = self.host.exec(
            php::APT_GET,
            &[
                "-q",
                "-o",
                &list,
                "-o",
                "Dir::Etc::sourceparts=-",
                "--print-uris",
                "update",
            ],
        )?;
        target(&output)
    }

    /// Reads one source and nothing else. Its own problem is the answer, not an error.
    fn read(&self, file: &str, target: &Target) -> Result<Option<SourceProblem>> {
        let list = format!("Dir::Etc::sourcelist={file}");
        let args = [
            "-o",
            &list,
            "-o",
            "Dir::Etc::sourceparts=-",
            "-o",
            "APT::Get::List-Cleanup=0",
            "-o",
            "APT::Update::Error-Mode=any",
            "-o",
            "Acquire::Retries=2",
            "-o",
            "Acquire::http::Timeout=30",
            "-o",
            "Acquire::https::Timeout=30",
            "update",
        ];
        // apt itself waits for only one of its locks.
        let Ok((succeeded, errors)) = Php::new(self.host, self.patience).apt_errors(&args) else {
            return Ok(Some(SourceProblem::Busy));
        };
        if let Some(problem) = problem(succeeded, &errors) {
            return Ok(Some(problem));
        }
        let read = target.lists.iter().all(|start| self.has_lists(start, "Release"))
            && target.lists.iter().any(|start| self.has_lists(start, "_Packages"));
        Ok((!read).then_some(SourceProblem::Unreadable))
    }

    fn has_lists(&self, start: &str, part: &str) -> bool {
        fs::read_dir(&self.lists).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with(start)
                    && name.contains(part)
                    && entry.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
            })
        })
    }

    /// The sources this server must have, because it has packages from them.
    fn expected(&self) -> Result<Vec<(SourceKind, &'static str)>> {
        let installed = self.host.run(
            "/usr/bin/dpkg-query",
            &[
                "-W",
                "-f",
                "${db:Status-Status} ${Version} ${Package}\n",
                "php*",
                "postgresql*",
                "mysql-community-server",
            ],
            &[],
            // 1: one of them was never installed.
            &[0, 1],
        )?;
        let has = |mark: &str| {
            installed
                .lines()
                .any(|line| line.starts_with("installed ") && line.contains(mark))
        };
        let mut expected = vec![(SourceKind::Ubuntu, "security.ubuntu.com")];
        if has(waiting::PHP_MARK) {
            expected.push((SourceKind::Php, PHP_HOST));
        }
        if has(".pgdg") {
            expected.push((SourceKind::Postgresql, POSTGRESQL_HOST));
        }
        if has("mysql-community-server") {
            expected.push((SourceKind::Mysql, MYSQL_HOST));
        }
        Ok(expected)
    }

    /// The main processes that use replaced files, by unit. Old children of a reloaded service
    /// finish their requests and end.
    fn old_units(&self) -> Result<BTreeMap<String, OldUnit>> {
        let mut found: BTreeMap<String, Vec<(u32, bool)>> = BTreeMap::new();
        let mut units = BTreeMap::new();
        for entry in fs::read_dir(&self.proc)? {
            let entry = entry?;
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            // It can end at any moment, and a kernel thread has no files.
            let (Ok(maps), Ok(group)) = (
                fs::read(entry.path().join("maps")),
                fs::read_to_string(entry.path().join("cgroup")),
            ) else {
                continue;
            };
            let Some(php) = replaced(&String::from_utf8_lossy(&maps)) else {
                continue;
            };
            let Some((unit, site)) = unit(&group) else { continue };
            if unit == "init.scope" {
                if pid == 1 {
                    units.insert(unit.to_owned(), OldUnit { site, php });
                }
                continue;
            }
            found.entry(unit.to_owned()).or_default().push((pid, php));
            units.insert(unit.to_owned(), OldUnit { site, php });
        }
        if found.is_empty() {
            return Ok(units);
        }
        let mut args = vec!["show", "--property=Id,MainPID", "--"];
        args.extend(found.keys().map(String::as_str));
        let shown = self.host.exec(SYSTEMCTL, &args)?;
        let mains = main_pids(&shown);
        for (name, processes) in &found {
            let main = mains.get(name.as_str()).copied().unwrap_or(0);
            match processes.iter().find(|(pid, _)| *pid == main) {
                Some((_, php)) => {
                    if let Some(unit) = units.get_mut(name) {
                        unit.php = *php;
                    }
                }
                None => {
                    units.remove(name);
                }
            }
        }
        Ok(units)
    }

    fn old_files(&self, records: &[Record]) -> Result<Vec<OldFiles>> {
        let mut sites = BTreeMap::new();
        for record in records {
            let site = record.site.target()?;
            for unit in [site.web_unit(), site.worker_template_unit()] {
                sites.insert(unit, (site.id, site.php.is_some()));
            }
        }
        let mut old: Vec<OldFiles> = Vec::new();
        for (name, unit) in self.old_units()? {
            let entry = if unit.site {
                let Some((id, is_php)) = sites.get(&template(&name)).copied() else {
                    continue;
                };
                OldFiles {
                    kind: if is_php {
                        OldFilesKind::PhpSite
                    } else {
                        OldFilesKind::Site
                    },
                    site: Some(id),
                    unit: None,
                    php: is_php && unit.php,
                }
            } else {
                OldFiles {
                    kind: service_kind(&name),
                    site: None,
                    unit: Some(name),
                    php: false,
                }
            };
            match old
                .iter_mut()
                .find(|other| other.site.is_some() && other.site == entry.site)
            {
                Some(other) => other.php |= entry.php,
                None => old.push(entry),
            }
        }
        old.sort();
        Ok(old)
    }

    /// Reloads the PHP sites and restarts the PHP workers that still use replaced files.
    fn reload_sites(&self) -> Result<()> {
        let mut failed = Vec::new();
        for (name, _) in self.old_units()?.into_iter().filter(|(_, unit)| unit.site) {
            let result = match self.php_site_unit(&name)? {
                Some(PhpUnit::Web) => self.host.exec(SYSTEMCTL, &["reload", &name]),
                // It first finishes its job, which can take minutes.
                Some(PhpUnit::Worker) => self.host.exec(SYSTEMCTL, &["--no-block", "restart", &name]),
                None => continue,
            };
            match result {
                Ok(_) => eprintln!("{name}: uses the new files"),
                Err(error) => failed.push(format!("{name}: {error:#}")),
            }
        }
        ensure!(
            failed.is_empty(),
            "These did not restart and still run the version from before the update: {}",
            failed.join("; ")
        );
        Ok(())
    }

    /// `None` for a unit of a site in another language: its restart leaves a gap.
    fn php_site_unit(&self, name: &str) -> Result<Option<PhpUnit>> {
        let part = if name.ends_with("-web.service") {
            PhpUnit::Web
        } else if name.contains("-worker@") {
            PhpUnit::Worker
        } else {
            // The scheduler's next run is a new process.
            return Ok(None);
        };
        let file = self.host.config(&format!("/etc/systemd/system/{}", template(name)))?;
        let runs_php = file.is_some_and(|text| {
            text.lines()
                .filter_map(|line| line.strip_prefix("ExecStart="))
                .any(|line| line.contains("/usr/sbin/php-fpm") || line.contains("/usr/bin/php"))
        });
        Ok(runs_php.then_some(part))
    }

    fn restart_services(&self) -> Result<()> {
        let mut failed = Vec::new();
        let (own, others): (Vec<_>, Vec<_>) = self
            .old_units()?
            .into_iter()
            .filter(|(name, unit)| !unit.site && service_kind(name) == OldFilesKind::Service)
            .map(|(name, _)| name)
            .partition(|name| name.starts_with("sokmo-"));
        for name in others {
            if let Err(error) = self.host.exec(SYSTEMCTL, &["restart", &name]) {
                failed.push(format!("{name}: {error:#}"));
            }
        }
        // The panel can be on this server and ask for this. Its programs first finish their work.
        for name in own {
            if let Err(error) = self.host.exec(SYSTEMCTL, &["--no-block", "restart", &name]) {
                failed.push(format!("{name}: {error:#}"));
            }
        }
        ensure!(failed.is_empty(), "Could not restart: {}", failed.join("; "));
        Ok(())
    }
}

enum PhpUnit {
    Web,
    Worker,
}

struct OldUnit {
    site: bool,
    /// The replaced files are PHP's own.
    php: bool,
}

const PHP_HOST: &str = "packages.sury.org";
const POSTGRESQL_HOST: &str = "apt.postgresql.org";
const MYSQL_HOST: &str = "repo.mysql.com";

pub fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

/// `shop-worker@2.service` comes from the file `shop-worker@.service`.
pub fn template(unit: &str) -> String {
    match (unit.split_once('@'), unit.rsplit_once('.')) {
        (Some((name, _)), Some((_, kind))) => format!("{name}@.{kind}"),
        _ => unit.into(),
    }
}

fn service_kind(unit: &str) -> OldFilesKind {
    if unit.starts_with("postgresql") {
        OldFilesKind::Postgresql
    } else if unit.starts_with("mysql") {
        OldFilesKind::Mysql
    } else if ONLY_WITH_THE_SERVER.iter().any(|start| unit.starts_with(start)) {
        OldFilesKind::Server
    } else {
        OldFilesKind::Service
    }
}

/// The unit of a process, from `/proc/<pid>/cgroup`, and whether it is a site. `None` for what no
/// restart of a service renews: sessions, containers, and work that ends by itself.
fn unit(group: &str) -> Option<(&str, bool)> {
    let path = group.lines().find_map(|line| line.strip_prefix("0::/"))?;
    if path == "init.scope" {
        return Some((path, false));
    }
    if let Some((_, unit)) = path.rsplit_once("sokmo-sites.slice/") {
        // Only root can place a process in this slice.
        return (unit.ends_with(".service") && !unit.contains('/')).then_some((unit, true));
    }
    let unit = path
        .strip_prefix("system.slice/")?
        .split('/')
        .find(|part| !part.ends_with(".slice"))?;
    let short = unit.starts_with("sokmo-job-") || unit.starts_with("run-") || unit == "sokmo-updates.service";
    (unit.ends_with(".service") && !short).then_some((unit, false))
}

/// Whether a process runs code from a file under `/usr` that is gone, and if so, whether it was
/// one of PHP's own. Reads `/proc/<pid>/maps`.
fn replaced(maps: &str) -> Option<bool> {
    let mut found = None;
    for line in maps.lines() {
        // OPcache's shared memory and other data are also "(deleted)", but not under /usr.
        let Some(file) = line
            .find('/')
            .map(|at| &line[at..])
            .and_then(|file| file.strip_suffix(" (deleted)"))
            .filter(|file| file.starts_with("/usr/"))
        else {
            continue;
        };
        if !line
            .split_ascii_whitespace()
            .nth(1)
            .is_some_and(|mode| mode.contains('x'))
        {
            continue;
        }
        let php = ["/usr/bin/php", "/usr/sbin/php-fpm", "/usr/lib/php/"]
            .iter()
            .any(|start| file.starts_with(start))
            || (file.starts_with("/usr/lib/") && file.contains("/libpcre2-"));
        found = Some(found.unwrap_or(false) || php);
    }
    found
}

/// Reads blocks of `Id=` and `MainPID=` lines.
fn main_pids(output: &str) -> BTreeMap<&str, u32> {
    output
        .split("\n\n")
        .filter_map(|block| {
            let field = |name: &str| {
                block
                    .lines()
                    .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            };
            Some((field("Id")?, field("MainPID")?.parse().ok()?))
        })
        .collect()
}

/// Reads lines such as `'https://host/ubuntu/dists/noble/InRelease' host_ubuntu_dists_noble_InRelease 0`.
/// apt also names every index it could want, such as `Packages` for each architecture. Only the
/// signed file is there for certain, once for each suite.
fn target(output: &str) -> Result<Option<Target>> {
    let mut hosts = Vec::new();
    let mut lists = Vec::new();
    for line in output.lines().filter(|line| line.starts_with('\'')) {
        let (uri, rest) = line[1..].split_once("' ").context("Unexpected output of apt")?;
        let name = rest.split(' ').next().unwrap_or_default();
        if !matches!(uri.rsplit('/').next(), Some("InRelease" | "Release")) {
            continue;
        }
        let (_, address) = uri.split_once(':').context("Unexpected output of apt")?;
        // A URL can hold a user and a password.
        let (host, folder) = match address.strip_prefix("//") {
            Some(address) => address.split_once('/').unwrap_or((address, "")),
            // A folder on the server itself.
            None => (
                address.split_once("/dists/").map_or(address, |(folder, _)| folder),
                address,
            ),
        };
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        let host = host.split(':').next().unwrap_or(host);
        hosts.push((host.to_owned(), is_ubuntu_security(folder)));
        lists.push(
            name.trim_end_matches("InRelease")
                .trim_end_matches("Release")
                .to_owned(),
        );
    }
    let Some((first, _)) = hosts.first() else {
        return Ok(None);
    };
    ensure!(lists.iter().all(|start| !start.is_empty()), "Unexpected output of apt");
    let (kind, name) = if let Some((host, _)) = hosts.iter().find(|(_, security)| *security) {
        (SourceKind::Ubuntu, host)
    } else {
        let kind = match first.as_str() {
            PHP_HOST => SourceKind::Php,
            POSTGRESQL_HOST => SourceKind::Postgresql,
            MYSQL_HOST => SourceKind::Mysql,
            "apt.sokmo.io" => SourceKind::Sokmo,
            _ => SourceKind::Other,
        };
        (kind, first)
    };
    Ok(Some(Target {
        kind,
        name: name.clone(),
        lists,
    }))
}

/// Whether the folder of a list is `…/dists/<codename>-security/…`, on any mirror.
fn is_ubuntu_security(folder: &str) -> bool {
    folder
        .split_once("dists/")
        .and_then(|(_, rest)| rest.split('/').next()?.strip_suffix("-security"))
        .is_some_and(|codename| !codename.is_empty() && !codename.contains('-'))
}

/// What went wrong, from apt's own words. A warning about old lists is a failure too: with it apt
/// keeps the old ones and can still end well.
fn problem(succeeded: bool, errors: &str) -> Option<SourceProblem> {
    let has = |words: &[&str]| words.iter().any(|word| errors.contains(word));
    let kept_old = has(&[
        "previous index files will be used",
        "old ones used instead",
        "Failed to fetch",
        "GPG error",
    ]);
    if succeeded && !kept_old {
        return None;
    }
    Some(
        if errors.contains("Release file") && has(&["is expired", "not valid yet"]) {
            SourceProblem::Expired
        } else if has(&[
            "GPG error",
            "signature",
            "is not signed",
            "NO_PUBKEY",
            "EXPKEYSIG",
            "REVKEYSIG",
            "BADSIG",
        ]) {
            SourceProblem::Signature
        } else if has(&[
            "Failed to fetch",
            "Could not resolve",
            "Could not connect",
            // What apt says when there is no answer at all, and when the server has no such folder.
            "does not have a Release file",
            "no longer has a Release file",
        ]) {
            SourceProblem::Unreachable
        } else {
            SourceProblem::Unreadable
        },
    )
}

#[cfg(test)]
mod tests;
