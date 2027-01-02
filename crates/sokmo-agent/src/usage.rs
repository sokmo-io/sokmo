//! Counts what the PHP of each site uses. PHP-FPM writes one short line for each request to a file
//! in memory: time, processor, memory and size, never an address or a name. Every five minutes the
//! lines become a few numbers for the day, and the file is empty again.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::php::usage::{DAYS, Peak, PhpUsage, SiteUsage, Times};

use crate::host::{self, Host};
use crate::registry::Record;
use crate::system::timer;

const STATE: &str = "/var/lib/sokmo/php-usage.json";
const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
/// The panel asks every five minutes.
const HOURS_KEPT: u64 = 3 * DAY;
/// One line is about 30 bytes. More than this is not counted, and goes away too.
const MOST_READ: u64 = 256 * 1024 * 1024;
/// What may stay of a site that nobody can count.
const MOST_LEFT: u64 = 4 * 1024 * 1024;

const SERVICE_PATH: &str = "/etc/systemd/system/sokmo-php-usage.service";
const SERVICE: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Count what PHP uses
# One of these is enough.
ConditionPathExistsGlob=|/etc/systemd/system/*-web.conf
ConditionPathExistsGlob=|/var/lib/sokmo/sites/*.protection
ConditionPathExistsGlob=|/var/lib/sokmo/sites/*.refused

[Service]
Type=oneshot
ExecStart=/usr/sbin/sokmo-agent php count
StandardInput=null
Nice=10
TimeoutStartSec=4min
";
const TIMER_NAME: &str = "sokmo-php-usage.timer";
const TIMER_PATH: &str = "/etc/systemd/system/sokmo-php-usage.timer";
const TIMER: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Count what PHP uses every 5 minutes

[Timer]
OnBootSec=3min
OnUnitActiveSec=5min
AccuracySec=30s

[Install]
WantedBy=timers.target
";

/// The lines of one site since the last time.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Requests {
    count: u64,
    memory: u64,
    upload: u64,
    work: u64,
    slowest: u64,
}

/// What PHP-FPM says about itself. The highest number is since its start.
#[derive(Debug, Deserialize)]
pub struct Fpm {
    #[serde(rename = "process manager")]
    manager: String,
    #[serde(rename = "start time")]
    pub start: u64,
    #[serde(rename = "active processes")]
    pub active: u64,
    #[serde(rename = "total processes")]
    total: u64,
    #[serde(rename = "max active processes")]
    most: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    read_at: u64,
    sites: BTreeMap<u64, Kept>,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// The PHP-FPM that runs, and its highest number of busy processes. The time is 0 when that was
    /// before the first count.
    #[serde(default)]
    run: Option<(u64, Peak)>,
    /// The values that the failures ran into, and since when the site has them.
    #[serde(default)]
    values: Option<(PhpSettings, u64)>,
    /// By days since 1970.
    days: BTreeMap<u64, PhpUsage>,
    /// How many requests, by the start of the hour. For the last days only.
    #[serde(default)]
    hours: BTreeMap<u64, u64>,
}

pub fn configure(host: &impl Host) -> Result<()> {
    let files = [(SERVICE_PATH, Some(SERVICE)), (TIMER_PATH, Some(TIMER))];
    timer(host, TIMER_NAME, files, None)
}

/// Counts what is new, and gives the last days of every site.
pub fn read(host: &impl Host) -> Result<Vec<SiteUsage>> {
    count(host, SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

/// The requests of each PHP site by hour, as they were counted last.
pub fn hours(host: &impl Host) -> Result<BTreeMap<u64, BTreeMap<u64, u64>>> {
    let state: Option<State> = host.config(STATE)?.and_then(|text| serde_json::from_str(&text).ok());
    let sites = state.unwrap_or_default().sites;
    Ok(sites.into_iter().map(|(id, kept)| (id, kept.hours)).collect())
}

fn count(host: &impl Host, now: u64) -> Result<Vec<SiteUsage>> {
    let _lock = host::lock(host.lock_dir().join("sokmo-php-usage.lock"))?;
    let (mut records, mut unread) = (Vec::new(), Vec::new());
    for (name, record) in host.entries()? {
        match record {
            Ok(record) => records.push(record),
            Err(error) => {
                eprintln!("Cannot count for {name}: {error:#}");
                unread.push(name);
            }
        }
    }
    let mut sites = Vec::new();
    for record in records.iter().filter(|record| record.site.php.is_some()) {
        sites.push((record, record.site.target()?.slug().to_owned()));
    }
    if let Err(error) = empty_others(host, &sites) {
        eprintln!("Cannot empty the files of other sites: {error:#}");
    }
    // A damaged file costs the numbers of a week, not the counting.
    let mut state: State = host
        .config(STATE)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    state.sites.retain(|id, _| {
        sites.iter().any(|(record, _)| record.site.id == *id)
            || unread.iter().any(|name| name.ends_with(&format!("/{id}.json")))
    });
    if sites.is_empty() {
        return Ok(Vec::new());
    }

    // The first time, what the journal has from before says nothing about these days.
    let since = match state.read_at {
        0 => now,
        read_at => read_at.max(now.saturating_sub(DAY)).min(now),
    };
    let hits = limits(host, &sites, since, now);
    if hits.is_ok() && state.read_at != 0 {
        // Nobody read the time in between, so the failures count from where this question starts. It does
        // not ask about a site whose record cannot be read, so for that one they count from now.
        for (id, kept) in &mut state.sites {
            let since = match sites.iter().any(|(record, _)| record.site.id == *id) {
                true if since <= state.read_at => continue,
                true => since,
                false => now,
            };
            for day in kept.days.values_mut() {
                *day = day.without_failures();
            }
            if let Some((_, counted_since)) = &mut kept.values {
                *counted_since = since.max(*counted_since);
            }
        }
    }

    let today = now / DAY;
    let mut answer = Vec::new();
    for (record, slug) in &sites {
        let kept = state.sites.entry(record.site.id).or_default();
        kept.days.retain(|day, _| *day <= today && day + DAYS > today);
        kept.hours.retain(|at, _| *at <= now && at + HOURS_KEPT > now);
        // Nobody answers before the first deploy.
        let fpm = fpm(host, slug, record, STATUS);
        let values = record.site.php_settings.for_pages();
        if kept.values.is_none_or(|(before, _)| before != values) {
            if kept.values.is_some() {
                for day in kept.days.values_mut() {
                    *day = day.without_failures();
                }
            }
            // PHP-FPM starts again with new values. Before the first count, nothing is known.
            let since = match (&kept.values, &fpm) {
                (None, _) => 0,
                (Some(_), Some(fpm)) if fpm.start >= state.read_at => fpm.start.min(now),
                _ => now,
            };
            kept.values = Some((values, since));
        }
        let day = kept.days.entry(today).or_insert(PhpUsage {
            since: now,
            ..PhpUsage::default()
        });
        match host.requests(&format!("/run/{slug}-web/requests.log"), record.uid) {
            Ok(requests) => {
                if requests.count > 0 {
                    *kept.hours.entry(now / HOUR * HOUR).or_default() += requests.count;
                }
                add(day, requests, now);
            }
            Err(error) => eprintln!("Cannot count the requests of {slug}: {error:#}"),
        }
        if let Some(fpm) = &fpm {
            let mut seen = fpm.active;
            if kept.run.is_none() && (state.read_at == 0 || fpm.start < state.read_at) {
                // It can have run for weeks. Its highest number is only where the count starts.
                let most = Peak { most: fpm.most, at: 0 };
                kept.run = Some((fpm.start, most));
            } else if kept
                .run
                .is_none_or(|(start, peak)| start != fpm.start || fpm.most > peak.most)
            {
                kept.run = Some((
                    fpm.start,
                    Peak {
                        most: fpm.most,
                        at: now,
                    },
                ));
                seen = fpm.most;
            }
            day.busy = Peak::higher(day.busy, Some(Peak { most: seen, at: now }));
            // PHP-FPM writes to its log when it cannot start one more, but processes that always run
            // are never more. A single one is busy with every request, which says nothing.
            if fpm.manager == "static" && fpm.total > 1 && seen >= fpm.total {
                Times::add(&mut day.full, now);
            }
        }
        answer.push(SiteUsage {
            site: record.site.id,
            read_at: now,
            running: fpm.as_ref().map(|fpm| fpm.total),
            log_read_at: None,
            failures_since: None,
            log_file: host.file_size(&log_file(record)?, record.uid),
            usage: PhpUsage::default(),
        });
    }

    match hits {
        Ok(hits) => {
            for (id, at, limit) in hits {
                let Some(kept) = state.sites.get_mut(&id) else {
                    continue;
                };
                // An earlier site can have had the same name.
                if kept.days.values().next().is_none_or(|first| at < first.since)
                    || kept.values.is_some_and(|(_, since)| at < since)
                {
                    continue;
                }
                let day = kept.days.entry(at / DAY).or_insert(PhpUsage {
                    since: at,
                    ..PhpUsage::default()
                });
                Times::add(limit(day), at);
            }
            state.read_at = now;
        }
        Err(error) => eprintln!("Cannot read what PHP stopped: {error:#}"),
    }
    host.save(STATE, serde_json::to_string(&state)?.as_bytes())?;

    for site in &mut answer {
        if let Some(kept) = state.sites.get(&site.site) {
            site.usage = kept.days.values().copied().fold(PhpUsage::default(), PhpUsage::and);
            // It can be from before the days that are kept, and still be the most that is known.
            let most = kept.run.map(|(_, peak)| peak).filter(|peak| peak.at > 0);
            site.usage.busy = Peak::higher(site.usage.busy, most);
            site.log_read_at = Some(match state.read_at {
                0 => site.usage.since,
                read_at => read_at,
            });
            site.failures_since = kept.values.map(|(_, since)| since.max(site.usage.since));
        }
    }
    Ok(answer)
}

fn add(day: &mut PhpUsage, new: Requests, at: u64) {
    day.requests = day.requests.saturating_add(new.count);
    for (peak, most) in [
        (&mut day.memory, new.memory),
        (&mut day.upload, new.upload),
        (&mut day.work, new.work),
        (&mut day.slowest, new.slowest),
    ] {
        if most > 0 {
            *peak = Peak::higher(*peak, Some(Peak { most, at }));
        }
    }
}

/// How long PHP-FPM has to say how busy it is.
pub const STATUS: Duration = Duration::from_secs(1);

/// `None` when PHP-FPM does not run or does not answer.
pub fn fpm(host: &impl Host, slug: &str, record: &Record, limit: Duration) -> Option<Fpm> {
    let socket = format!("/run/{slug}-web/status.sock");
    let text = host.fpm_status(&socket, record.uid, limit).ok()?;
    serde_json::from_str(&text).ok()
}

type Limit = fn(&mut PhpUsage) -> &mut Option<Times>;

/// PHP's own words for a limit that a request ran into. An app that writes its errors to the same
/// log leaves out the first words, so nothing counts twice.
const LIMITS: [(&str, Limit); 4] = [
    ("PHP Fatal error:  Allowed memory size of ", |day| {
        &mut day.out_of_memory
    }),
    ("PHP Fatal error:  Maximum execution time of ", |day| {
        &mut day.out_of_time
    }),
    ("Input variables exceeded ", |day| &mut day.too_many_fields),
    ("server reached max_children setting ", |day| &mut day.full),
];

fn limits(host: &impl Host, sites: &[(&Record, String)], since: u64, now: u64) -> Result<Vec<(u64, u64, Limit)>> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "_SYSTEMD_UNIT")]
        unit: String,
        #[serde(rename = "__REALTIME_TIMESTAMP")]
        at: String,
        #[serde(rename = "MESSAGE")]
        message: String,
    }

    let mut args: Vec<String> = [
        "--quiet",
        "--no-pager",
        "--output=json",
        "--output-fields=_SYSTEMD_UNIT,MESSAGE",
        "--lines=20000",
    ]
    .map(String::from)
    .to_vec();
    args.push(format!("--since=@{since}"));
    args.push(format!("--until=@{now}"));
    args.push(format!("--grep={}", LIMITS.map(|(words, _)| words).join("|")));
    args.extend(sites.iter().map(|(_, slug)| format!("--unit={slug}-web.service")));
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    // Exit 1: nothing found.
    let found = host.run("/usr/bin/journalctl", &args, &[], &[0, 1])?;
    Ok(found
        .lines()
        .filter_map(|line| serde_json::from_str::<Line>(line).ok())
        .filter_map(|line| {
            let slug = line.unit.strip_suffix("-web.service")?;
            let (record, _) = sites.iter().find(|(_, site)| site == slug)?;
            let (_, limit) = LIMITS.iter().find(|(words, _)| line.message.contains(words))?;
            Some((record.site.id, line.at.parse::<u64>().ok()? / 1_000_000, *limit))
        })
        .collect())
}

/// The files are in memory, so those of a site without a good record must not grow either. A pool
/// file of Sokmo says that PHP-FPM writes there.
fn empty_others(host: &impl Host, sites: &[(&Record, String)]) -> Result<()> {
    for entry in fs::read_dir(host.lock_dir())? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(slug) = name.to_str().and_then(|name| name.strip_suffix("-web")) else {
            continue;
        };
        if sites.iter().any(|(_, known)| known == slug) {
            continue;
        }
        let log = format!("access.log = /run/{slug}-web/requests.log");
        let pool = host.config(&format!("/etc/systemd/system/{slug}-web.conf"));
        let ours = |text: &str| text.starts_with("; Managed by Sokmo: ") && text.lines().any(|line| line == log);
        if !matches!(pool, Ok(Some(text)) if ours(&text)) {
            continue;
        }
        let emptied = (|| {
            let file = open_requests(&entry.path().join("requests.log"), entry.metadata()?.uid())?;
            if let Some(file) = file
                && file.metadata()?.len() > MOST_LEFT
            {
                file.set_len(0)?;
            }
            anyhow::Ok(())
        })();
        if let Err(error) = emptied {
            eprintln!("Cannot empty the requests of {slug}: {error:#}");
        }
    }
    Ok(())
}

/// The pool file as `debian/postrm` leaves it when the package is purged. Nobody counts from then on.
pub fn uncounted(pool: &str) -> String {
    pool.split_inclusive('\n')
        .filter(|line| !line.starts_with("access.log = "))
        .collect()
}

/// Reads the lines and empties the file.
pub fn take_requests(path: &str, owner: u32) -> Result<Requests> {
    let Some(file) = open_requests(path.as_ref(), owner)? else {
        return Ok(Requests::default());
    };
    let found = add_up(BufReader::with_capacity(64 * 1024, (&file).take(MOST_READ)));
    file.set_len(0)?;
    found
}

/// Where Laravel writes when its log goes to one file. Every release has the same folder.
fn log_file(record: &Record) -> Result<String> {
    Ok(format!(
        "{}/shared/storage/logs/laravel.log",
        record.site.target()?.base_dir
    ))
}

/// `None` when there is no such file, or one that the site did not write: its folder can hold a link to anything.
pub fn file_size(path: &Path, owner: u32) -> Option<u64> {
    let about = fs::symlink_metadata(path).ok()?;
    (about.is_file() && about.uid() == owner).then_some(about.len())
}

/// The folder belongs to the site, so anything can be there.
fn open_requests(path: &Path, owner: u32) -> Result<Option<File>> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let about = file.metadata()?;
    ensure!(
        about.is_file() && about.uid() == owner,
        "Unsafe file {}",
        path.display()
    );
    Ok(Some(file))
}

/// Each line is `%d %C %M %l`: seconds, percent of one processor, bytes of memory, bytes received.
fn add_up(mut lines: impl BufRead) -> Result<Requests> {
    let mut all = Requests::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        if lines.by_ref().take(200).read_until(b'\n', &mut line)? == 0 {
            return Ok(all);
        }
        let Some((seconds, processor, memory, upload)) = parts(&line) else {
            continue;
        };
        all.count += 1;
        all.memory = all.memory.max(memory);
        all.upload = all.upload.max(upload);
        all.slowest = all.slowest.max(milliseconds(seconds));
        all.work = all.work.max(milliseconds(seconds * processor / 100.0));
    }
}

fn parts(line: &[u8]) -> Option<(f64, f64, u64, u64)> {
    let mut parts = std::str::from_utf8(line).ok()?.strip_suffix('\n')?.split(' ');
    let whole = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(whole)
}

/// A request without a measured time divides by zero. That and a negative number become 0.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "`as` stops at both ends"
)]
fn milliseconds(seconds: f64) -> u64 {
    if seconds.is_finite() {
        (seconds * 1000.0).round() as u64
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    use anyhow::Context;
    use serde_json::json;
    use sokmo_engine::{Runtime, agent::SiteSpec, php::PhpVersion};

    use super::*;

    const MONDAY: u64 = 20_445 * DAY + 10 * 60 * 60;

    #[test]
    fn lines_become_the_highest_numbers_and_the_rest_is_skipped() {
        let lines = b"0.120 50.00 2097152 0\n\
            4.200 25.00 65011712 310\n\
            0.000 nan 2097152 39845888\n\
            0.000 -inf 2097152 0\n\
            free text of the site\n\
            1.0 1.0 1 1 1\n\
            cut off";
        assert_eq!(
            add_up(&lines[..]).unwrap(),
            Requests {
                count: 4,
                memory: 65_011_712,
                upload: 39_845_888,
                work: 1050,
                slowest: 4200,
            }
        );
        let long = [vec![b'9'; 10_000], b"\n0.1 100 5 6\n".to_vec()].concat();
        assert_eq!(add_up(&long[..]).unwrap().memory, 5);
    }

    #[test]
    fn the_file_is_empty_afterwards_and_nothing_else_is_touched() {
        let dir = tempfile::tempdir().unwrap();
        let uid = fs::metadata(dir.path()).unwrap().uid();
        let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
        assert_eq!(take_requests(&path("none"), uid).unwrap(), Requests::default());

        fs::write(path("requests.log"), "0.5 100.00 2097152 7\n").unwrap();
        assert_eq!(take_requests(&path("requests.log"), uid).unwrap().upload, 7);
        assert_eq!(fs::read(path("requests.log")).unwrap(), b"");

        fs::write(path("other"), "keep").unwrap();
        std::os::unix::fs::symlink(path("other"), path("link")).unwrap();
        fs::create_dir(path("folder")).unwrap();
        for (name, owner) in [("link", uid), ("folder", uid), ("other", uid + 1)] {
            take_requests(&path(name), owner).unwrap_err();
        }
        assert_eq!(fs::read(path("other")).unwrap(), b"keep");
    }

    /// Two PHP sites. The first one is live.
    #[derive(Default)]
    struct Server {
        locks: Option<tempfile::TempDir>,
        state: RefCell<Option<String>>,
        requests: Cell<Requests>,
        /// Start, busy now, and the most since the start.
        fpm: Cell<Option<(u64, u64, u64)>>,
        manager: Cell<&'static str>,
        journal: RefCell<Option<String>>,
        asked: RefCell<Vec<String>>,
        /// The values of the first site.
        settings: Cell<PhpSettings>,
        /// Bytes of the log file of the first site.
        log: Cell<Option<u64>>,
    }

    impl Host for Server {
        fn run(&self, program: &str, args: &[&str], _: &[u8], allowed: &[i32]) -> Result<String> {
            assert_eq!((program, allowed), ("/usr/bin/journalctl", &[0, 1][..]));
            *self.asked.borrow_mut() = args.iter().map(ToString::to_string).collect();
            self.journal.borrow().clone().context("no journal")
        }
        fn lock_dir(&self) -> PathBuf {
            self.locks.as_ref().unwrap().path().into()
        }
        fn entries(&self) -> Result<Vec<(String, Result<Record>)>> {
            let record = |id: u64, slug: &str, php| Record {
                site: SiteSpec {
                    slug: slug.into(),
                    runtime: Some(Runtime::Php),
                    php,
                    ..crate::tests::spec(id)
                },
                user: slug.into(),
                uid: 1000,
                installed: BTreeMap::new(),
                coming: BTreeMap::new(),
                asleep: false,
            };
            let mut shop = record(1, "shop", Some(PhpVersion::V8_5));
            shop.site.php_settings = self.settings.get();
            let records = [
                shop,
                record(2, "blog", Some(PhpVersion::V8_4)),
                Record {
                    site: SiteSpec {
                        slug: "api".into(),
                        ..crate::tests::spec(3)
                    },
                    ..record(3, "api", None)
                },
            ];
            let named = |record: Record| (crate::registry::path(record.site.id), Ok(record));
            Ok(records.map(named).into())
        }
        fn config(&self, path: &str) -> Result<Option<String>> {
            assert_eq!(path, STATE);
            Ok(self.state.borrow().clone())
        }
        fn save(&self, path: &str, data: &[u8]) -> Result<()> {
            assert_eq!(path, STATE);
            *self.state.borrow_mut() = Some(String::from_utf8(data.to_vec())?);
            Ok(())
        }
        fn file_size(&self, path: &str, owner: u32) -> Option<u64> {
            assert_eq!(owner, 1000);
            self.log
                .get()
                .filter(|_| path.ends_with("/shop/shared/storage/logs/laravel.log"))
        }
        fn requests(&self, path: &str, _: u32) -> Result<Requests> {
            Ok(if path == "/run/shop-web/requests.log" {
                self.requests.take()
            } else {
                Requests::default()
            })
        }
        fn fpm_status(&self, socket: &str, _: u32, _: Duration) -> Result<String> {
            ensure!(socket == "/run/shop-web/status.sock", "Nobody answers");
            let (start, active, most) = self.fpm.get().context("Nobody answers")?;
            Ok(json!({
                "pool": "shop", "process manager": self.manager.get(), "start time": start, "active processes": active, "idle processes": 1,
                "total processes": active + 1, "max active processes": most,
            })
            .to_string())
        }
    }

    impl Server {
        fn new() -> Self {
            Self {
                locks: Some(tempfile::tempdir().unwrap()),
                journal: RefCell::new(Some(String::new())),
                ..Self::default()
            }
        }

        fn shop(&self, now: u64) -> SiteUsage {
            let sites = count(self, now).unwrap();
            assert_eq!(sites.iter().map(|site| site.site).collect::<Vec<_>>(), [1, 2]);
            assert_eq!((sites[1].running, sites[1].usage.busy), (None, None));
            sites[0]
        }
    }

    #[test]
    fn a_week_is_the_most_of_its_days_and_older_days_go() {
        let server = Server::new();
        server.requests.set(Requests {
            count: 10,
            memory: 60,
            upload: 5,
            work: 7,
            slowest: 9,
        });
        server.log.set(Some(2_048));
        let first = server.shop(MONDAY);
        crate::kept_answers::keep("php-usage", &count(&server, MONDAY).unwrap());
        assert_eq!((first.usage.since, first.usage.requests), (MONDAY, 10));
        assert_eq!(first.usage.memory, Some(Peak { most: 60, at: MONDAY }));

        server.requests.set(Requests {
            count: 5,
            memory: 40,
            ..Requests::default()
        });
        let later = server.shop(MONDAY + 3 * DAY).usage;
        assert_eq!((later.requests, later.memory), (15, first.usage.memory));

        let next = server.shop(MONDAY + 7 * DAY).usage;
        assert_eq!((next.requests, next.since), (5, MONDAY + 3 * DAY));
        assert_eq!((next.memory.unwrap().most, next.slowest), (40, None));
    }

    #[test]
    fn the_size_of_a_log_file_goes_with_the_numbers() {
        let server = Server::new();
        assert_eq!(server.shop(MONDAY).log_file, None);
        server.log.set(Some(1_200_000_000));
        let sites = count(&server, MONDAY + 300).unwrap();
        assert_eq!((sites[0].log_file, sites[1].log_file), (Some(1_200_000_000), None));
    }

    #[test]
    fn only_a_file_that_the_site_wrote_has_a_size() {
        let dir = tempfile::tempdir().unwrap();
        let (file, link) = (dir.path().join("laravel.log"), dir.path().join("link.log"));
        assert_eq!(file_size(&file, 0), None, "no file");
        fs::write(&file, "0123456789").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let owner = fs::metadata(&file).unwrap().uid();
        assert_eq!(file_size(&file, owner), Some(10));
        assert_eq!(file_size(&file, owner + 1), None, "of somebody else");
        assert_eq!(file_size(&link, owner), None, "a link");
        assert_eq!(file_size(dir.path(), owner), None, "a folder");
    }

    #[test]
    fn the_highest_number_of_busy_processes_belongs_to_the_time_it_rose() {
        let server = Server::new();
        server.shop(MONDAY - 300);
        server.fpm.set(Some((MONDAY - 100, 1, 3)));
        assert_eq!(server.shop(MONDAY).running, Some(2));
        let busy = |now| server.shop(now).usage.busy.unwrap();
        assert_eq!(busy(MONDAY + 300), Peak { most: 3, at: MONDAY });
        // The same PHP-FPM still says 3 after a month. Nothing newer is known.
        assert_eq!(busy(MONDAY + 30 * DAY), Peak { most: 3, at: MONDAY });
        // A deploy starts a new one.
        server.fpm.set(Some((MONDAY + 31 * DAY - 9, 0, 2)));
        assert_eq!(busy(MONDAY + 31 * DAY).most, 2);
        server.fpm.set(None);
        assert_eq!(server.shop(MONDAY + 31 * DAY + 300).running, None);
    }

    #[test]
    fn what_a_running_php_fpm_did_before_the_first_count_is_not_news() {
        let server = Server::new();
        server.manager.set("static");
        server.fpm.set(Some((MONDAY - 30 * DAY, 1, 2)));
        for now in [MONDAY, MONDAY + 300] {
            let usage = server.shop(now).usage;
            assert_eq!((usage.busy.unwrap().most, usage.full), (1, None));
        }
        // More than ever before is news.
        server.fpm.set(Some((MONDAY - 30 * DAY, 3, 4)));
        let (at, usage) = (MONDAY + 600, server.shop(MONDAY + 600).usage);
        assert_eq!(usage.busy, Some(Peak { most: 4, at }));
        assert_eq!(usage.full, Some(Times { count: 1, last: at }));
    }

    #[test]
    fn processes_that_always_run_are_all_busy_without_a_word_in_the_log() {
        let server = Server::new();
        server.manager.set("static");
        server.shop(MONDAY - 300);
        // Two run, and both were busy.
        server.fpm.set(Some((MONDAY - 100, 1, 2)));
        let full = |now| server.shop(now).usage.full;
        let once = Some(Times { count: 1, last: MONDAY });
        assert_eq!(full(MONDAY), once);
        assert_eq!(full(MONDAY + 300), once);
        // One of one is busy at every visit.
        server.fpm.set(Some((200, 0, 1)));
        assert_eq!(full(MONDAY + 600), once);
        server.manager.set("ondemand");
        server.fpm.set(Some((300, 1, 2)));
        assert_eq!(full(MONDAY + 900), once);
    }

    #[test]
    fn limits_come_from_the_journal_once() {
        let line = |unit: &str, second: u64, message: &str| {
            json!({ "_SYSTEMD_UNIT": unit, "__REALTIME_TIMESTAMP": (second * 1_000_000 + 7).to_string(), "MESSAGE": message })
                .to_string()
        };
        let server = Server::new();
        *server.journal.borrow_mut() = Some(String::new());
        server.shop(MONDAY - 100);
        let from_now_on = format!("--since=@{}", MONDAY - 100);
        assert!(server.asked.borrow().contains(&from_now_on));
        let memory =
            "[23-Dec-2026 09:42:39 UTC] PHP Fatal error:  Allowed memory size of 67108864 bytes exhausted (tried)";
        *server.journal.borrow_mut() = Some(
            [
                line("shop-web.service", MONDAY - 9, memory),
                line("shop-web.service", MONDAY - 20, memory),
                // From an earlier site with this name.
                line("shop-web.service", MONDAY - 101, memory),
                line(
                    "shop-web.service",
                    MONDAY - 3,
                    "WARNING: [pool shop] server reached max_children setting (6), consider",
                ),
                line(
                    "shop-web.service",
                    MONDAY - 2,
                    "PHP Fatal error:  Maximum execution time of 30 seconds exceeded",
                ),
                line(
                    "blog-web.service",
                    MONDAY - 1,
                    "PHP Warning:  Unknown: Input variables exceeded 1000.",
                ),
                // The app writes the same error once more.
                line(
                    "shop-web.service",
                    MONDAY - 8,
                    "production.ERROR: Allowed memory size of 67108864 bytes exhausted",
                ),
                line("else-web.service", MONDAY - 8, memory),
                json!({ "MESSAGE": [1, 2] }).to_string(),
            ]
            .join("\n"),
        );
        let shop = server.shop(MONDAY).usage;
        assert_eq!(
            shop.out_of_memory,
            Some(Times {
                count: 2,
                last: MONDAY - 9
            })
        );
        assert_eq!(
            shop.out_of_time,
            Some(Times {
                count: 1,
                last: MONDAY - 2
            })
        );
        assert_eq!(
            shop.full,
            Some(Times {
                count: 1,
                last: MONDAY - 3
            })
        );
        assert_eq!(shop.too_many_fields, None);
        assert!(server.asked.borrow().contains(&from_now_on));

        // The next time starts where this one ended, also after a try that failed.
        *server.journal.borrow_mut() = None;
        server.shop(MONDAY + 300);
        *server.journal.borrow_mut() = Some(String::new());
        server.shop(MONDAY + 600);
        let asked = server.asked.borrow().clone();
        for part in [
            format!("--since=@{MONDAY}"),
            format!("--until=@{}", MONDAY + 600),
            "--unit=blog-web.service".into(),
        ] {
            assert!(asked.contains(&part), "{part} is not in {asked:?}");
        }
        assert!(!asked.iter().any(|arg| arg.contains("api")));
    }

    /// Lines about memory from the first site, at these times.
    fn out_of_memory(at: impl IntoIterator<Item = u64>) -> Option<String> {
        let line = |second: u64| {
            json!({
                "_SYSTEMD_UNIT": "shop-web.service",
                "__REALTIME_TIMESTAMP": (second * 1_000_000).to_string(),
                "MESSAGE": "PHP Fatal error:  Allowed memory size of 134217728 bytes exhausted",
            })
            .to_string()
        };
        Some(at.into_iter().map(line).collect::<Vec<_>>().join("\n"))
    }

    #[test]
    fn new_values_start_the_count_of_failures_again() {
        let server = Server::new();
        let seen = |now, at: Vec<u64>| {
            server.journal.replace(out_of_memory(at));
            server.shop(now).usage.out_of_memory
        };
        seen(MONDAY, vec![]);
        server.requests.set(Requests {
            count: 500,
            ..Requests::default()
        });
        let twenty = Times {
            count: 20,
            last: MONDAY + 120,
        };
        assert_eq!(
            seen(MONDAY + 300, (101..=120).map(|i| MONDAY + i).collect()),
            Some(twenty)
        );

        // The limit of background work is not about these requests.
        server.settings.set(PhpSettings {
            job_memory: Some(512),
            ..PhpSettings::default()
        });
        assert_eq!(seen(MONDAY + 600, vec![]), Some(twenty));

        // PHP starts again with the new values. One failure came before that, and one after it.
        server.settings.set(PhpSettings {
            memory: Some(256),
            ..PhpSettings::default()
        });
        server.fpm.set(Some((MONDAY + 700, 0, 1)));
        let one = Some(Times {
            count: 1,
            last: MONDAY + 800,
        });
        assert_eq!(seen(MONDAY + 900, vec![MONDAY + 650, MONDAY + 800]), one);
        let usage = server.shop(MONDAY + 1200).usage;
        assert_eq!((usage.requests, usage.since), (500, MONDAY));
    }

    #[test]
    fn the_answer_says_since_when_the_failures_count() {
        let server = Server::new();
        let since = |now| serde_json::to_value(server.shop(now)).unwrap()["failures_since"].clone();
        let set = |memory| {
            server.settings.set(PhpSettings {
                memory,
                ..PhpSettings::default()
            });
        };
        assert_eq!(since(MONDAY), MONDAY);
        // Changed and changed back between two counts: nothing here knows of it.
        set(Some(256));
        set(None);
        assert_eq!(since(MONDAY + 300), MONDAY);
        set(Some(256));
        server.fpm.set(Some((MONDAY + 400, 0, 1)));
        assert_eq!(since(MONDAY + 600), MONDAY + 400);
        // Nobody says when the new values came, so the failures before this count are lost.
        set(Some(512));
        server.fpm.set(None);
        server.journal.replace(out_of_memory([MONDAY + 700]));
        assert_eq!(since(MONDAY + 900), MONDAY + 900);
    }

    #[test]
    fn a_failure_counts_on_the_day_it_happened() {
        let server = Server::new();
        let evening = MONDAY + 13 * 60 * 60 + 58 * 60;
        server.shop(evening);
        server.journal.replace(out_of_memory([evening + 60]));
        let next_day = evening + 300;
        assert_eq!(server.shop(next_day).usage.out_of_memory.unwrap().count, 1);
        server.journal.replace(out_of_memory([]));
        // Seven days after that evening, but not after the morning it was read.
        assert_eq!(server.shop(evening + 7 * DAY - 300).usage.out_of_memory, None);
    }

    #[test]
    fn a_log_that_cannot_be_read_says_until_when_it_was() {
        let server = Server::new();
        assert_eq!(server.shop(MONDAY).log_read_at, Some(MONDAY));
        server.journal.replace(None);
        assert_eq!(server.shop(MONDAY + 1200).log_read_at, Some(MONDAY));
        server.journal.replace(out_of_memory([MONDAY + 400]));
        let shop = server.shop(MONDAY + 1500);
        assert_eq!(shop.log_read_at, Some(MONDAY + 1500));
        assert_eq!(shop.usage.out_of_memory.unwrap().count, 1);

        // It never could be read.
        let server = Server::new();
        server.journal.replace(None);
        server.shop(MONDAY);
        assert_eq!(server.shop(MONDAY + 1200).log_read_at, Some(MONDAY));
    }

    /// The journal is asked for one day at most.
    #[test]
    fn days_that_nobody_read_are_not_days_without_failures() {
        let server = Server::new();
        server.shop(MONDAY);
        server.journal.replace(out_of_memory([MONDAY + 100]));
        assert_eq!(server.shop(MONDAY + 300).usage.out_of_memory.unwrap().count, 1);

        // A day without an answer can still be read as a whole.
        server.journal.replace(None);
        server.shop(MONDAY + 600);
        server.journal.replace(out_of_memory([]));
        let shop = server.shop(MONDAY + 300 + DAY);
        assert_eq!(shop.failures_since, Some(MONDAY));
        assert_eq!(shop.usage.out_of_memory.unwrap().count, 1);

        // Two days cannot. While the log does not answer, what is known stays.
        server.journal.replace(None);
        let now = MONDAY + 300 + 3 * DAY;
        let shop = server.shop(now - 300);
        assert_eq!(
            (shop.failures_since, shop.log_read_at),
            (Some(MONDAY), Some(MONDAY + 300 + DAY))
        );
        assert_eq!(shop.usage.out_of_memory.unwrap().count, 1);
        server.manager.set("static");
        server.fpm.set(Some((now - 100, 2, 3)));
        server.journal.replace(out_of_memory([now - 200]));
        let shop = server.shop(now);
        assert!(server.asked.borrow().contains(&format!("--since=@{}", now - DAY)));
        assert_eq!((shop.failures_since, shop.log_read_at), (Some(now - DAY), Some(now)));
        let once = |last| Some(Times { count: 1, last });
        assert_eq!(
            (shop.usage.out_of_memory, shop.usage.full),
            (once(now - 200), once(now))
        );
        assert_eq!(shop.usage.since, MONDAY);

        // The next reading has no hole.
        server.journal.replace(out_of_memory([]));
        assert_eq!(server.shop(now + 300).failures_since, Some(now - DAY));
    }

    #[test]
    fn a_damaged_file_starts_again() {
        let server = Server::new();
        *server.state.borrow_mut() = Some("{".into());
        server.requests.set(Requests {
            count: 1,
            ..Requests::default()
        });
        assert_eq!(server.shop(MONDAY).usage.requests, 1);
    }

    /// Real files: the records of the sites, and what their PHP writes.
    struct Files {
        dir: tempfile::TempDir,
        state: RefCell<Option<String>>,
    }

    impl Files {
        fn log(&self, slug: &str) -> PathBuf {
            self.dir.path().join(format!("run/{slug}-web/requests.log"))
        }
    }

    impl Host for Files {
        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            Ok(String::new())
        }
        fn lock_dir(&self) -> PathBuf {
            self.dir.path().join("run")
        }
        fn entries(&self) -> Result<Vec<(String, Result<Record>)>> {
            crate::registry::entries(&self.dir.path().join("sites"), |path| Ok(fs::read_to_string(path).ok()))
        }
        fn config(&self, path: &str) -> Result<Option<String>> {
            if path == STATE {
                return Ok(self.state.borrow().clone());
            }
            let slug = path
                .strip_prefix("/etc/systemd/system/")
                .unwrap()
                .strip_suffix("-web.conf");
            Ok(slug.map(|slug| {
                let whose = if slug == "reports" {
                    "Mine"
                } else {
                    "Managed by Sokmo: x PHP-FPM."
                };
                format!("; {whose}\n[{slug}]\naccess.log = /run/{slug}-web/requests.log\n")
            }))
        }
        fn save(&self, _: &str, data: &[u8]) -> Result<()> {
            *self.state.borrow_mut() = Some(String::from_utf8(data.to_vec())?);
            Ok(())
        }
        fn requests(&self, path: &str, owner: u32) -> Result<Requests> {
            assert_eq!(owner, 1234);
            let path = self.lock_dir().join(path.strip_prefix("/run/").unwrap());
            // Whoever runs the tests has the files, and that can be root.
            let owner = fs::metadata(path.parent().unwrap())?.uid();
            take_requests(path.to_str().unwrap(), owner)
        }
        fn fpm_status(&self, _: &str, _: u32, _: Duration) -> Result<String> {
            anyhow::bail!("Nobody answers")
        }
    }

    #[test]
    fn a_record_that_cannot_be_read_stops_no_other_site() {
        use std::os::unix::fs::PermissionsExt;

        let host = Files {
            dir: tempfile::tempdir().unwrap(),
            state: RefCell::default(),
        };
        let sites = host.dir.path().join("sites");
        fs::create_dir(&sites).unwrap();
        let line = "0.5 100.00 2097152 7\n";
        for (id, slug) in [(1, "shop"), (2, "blog"), (3, "news")] {
            let record = Record {
                site: SiteSpec {
                    slug: slug.into(),
                    runtime: Some(Runtime::Php),
                    php: Some(PhpVersion::V8_5),
                    ..crate::tests::spec(id)
                },
                user: format!("site_{id}"),
                uid: 1234,
                installed: BTreeMap::new(),
                coming: BTreeMap::new(),
                asleep: false,
            };
            let file = sites.join(format!("{id}.json"));
            fs::write(&file, serde_json::to_vec(&record).unwrap()).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
            fs::create_dir_all(host.log(slug).parent().unwrap()).unwrap();
            fs::write(host.log(slug), line).unwrap();
        }
        let requests = |now| -> Vec<_> {
            let mut sites: Vec<_> = count(&host, now)
                .unwrap()
                .iter()
                .map(|site| (site.site, site.usage.requests))
                .collect();
            sites.sort_unstable();
            sites
        };
        assert_eq!(requests(MONDAY), [(1, 1), (2, 1), (3, 1)]);

        let (news, good) = (sites.join("3.json"), fs::read(sites.join("3.json")).unwrap());
        fs::write(&news, "{").unwrap();
        for slug in ["shop", "blog"] {
            fs::write(host.log(slug), line).unwrap();
        }
        let large = line.repeat(300_000);
        fs::write(host.log("news"), &large).unwrap();
        // A PHP service that somebody made by hand beside those of Sokmo.
        fs::create_dir_all(host.log("reports").parent().unwrap()).unwrap();
        fs::write(host.log("reports"), &large).unwrap();
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            fs::write(sites.join(std::ffi::OsStr::from_bytes(b"\xff.json")), "{}").unwrap();
        }
        assert_eq!(requests(MONDAY + 300), [(1, 2), (2, 2)]);
        for slug in ["shop", "blog", "news"] {
            assert_eq!(fs::read(host.log(slug)).unwrap(), b"", "{slug}");
        }
        assert_eq!(fs::metadata(host.log("reports")).unwrap().len(), large.len() as u64);

        // The site can put a link there.
        let other = host.dir.path().join("other");
        fs::write(&other, &large).unwrap();
        fs::remove_file(host.log("news")).unwrap();
        std::os::unix::fs::symlink(&other, host.log("news")).unwrap();
        requests(MONDAY + 600);
        assert_eq!(fs::read_to_string(&other).unwrap(), large);

        // Its numbers are still there when the record is good again.
        fs::remove_file(host.log("news")).unwrap();
        fs::write(&news, good).unwrap();
        assert_eq!(requests(MONDAY + 900), [(1, 2), (2, 2), (3, 1)]);
        // Nobody looked for its failures meanwhile, so nothing says that there were none.
        let since: Vec<_> = count(&host, MONDAY + 1200)
            .unwrap()
            .iter()
            .map(|site| (site.site, site.failures_since.unwrap()))
            .collect();
        for (id, since) in since {
            assert_eq!(since, if id == 3 { MONDAY + 600 } else { MONDAY }, "site {id}");
        }
    }

    #[test]
    fn a_purge_of_the_package_ends_the_lines_and_the_next_agent_knows_the_file() {
        let start = "; Managed by Sokmo: shop.example.com PHP-FPM.\n[shop]\n";
        let pool = format!("{start}access.log = /run/shop-web/requests.log\naccess.format = \"%d\"\n");
        let foreign = "[reports]\naccess.log = /run/reports-web/requests.log\n";
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let folder = dir.path().to_str().unwrap();
        let units = format!("{folder}/etc/systemd/system");
        fs::create_dir_all(&units).unwrap();
        for (unit, text) in [("shop-web", pool.as_str()), ("reports-web", foreign)] {
            fs::create_dir_all(at(&format!("run/{unit}"))).unwrap();
            fs::write(at(&format!("run/{unit}/requests.log")), "1\n").unwrap();
            let text = text.replace("/run", &format!("{folder}/run"));
            fs::write(format!("{units}/{unit}.conf"), text).unwrap();
        }
        // The whole script, in a folder of this test. Its last file says that it came to the end.
        let last = at("etc/ssh/sshd_config.d/90-sokmo.conf");
        fs::create_dir_all(last.parent().unwrap()).unwrap();
        let mut postrm = include_str!("../debian/postrm").replace("sed -i ", "sed -i.old ");
        for part in ["/etc/", "/run/", "/usr/lib/", "/var/lib/sokmo/"] {
            postrm = postrm.replace(part, &format!("{folder}{part}"));
        }
        // The state is what systemd says now, and after a second.
        let purge = |reload: &str, state: [&str; 2]| {
            fs::write(&last, "").unwrap();
            let [now, later] = state;
            let script = format!(
                "nft() {{ :; }}\nnow='{now}'\nsleep() {{ now='{later}'; }}\nsystemctl() {{ case \"$*\" in\n\
                 try-*) echo \"$*\"; {reload};;\nshow*shop-web*) [ -n \"$now\" ] && echo \"$now\";;\n\
                 stop*|*.timer) echo \"$*\";;\ndaemon-reload) ;;\n*) return 1;;\nesac; }}\n{postrm}"
            );
            let ran = std::process::Command::new("sh")
                .args(["-c", &script, "postrm", "purge"])
                .output()
                .unwrap();
            let asked = String::from_utf8(ran.stdout).unwrap();
            (asked, ran.status.success(), !last.exists())
        };
        let reload = "try-reload-or-restart shop-web.service\n";
        fs::write(format!("{units}/sokmo-php-usage.timer"), "").unwrap();
        // A count that still runs would write the line into the pool again.
        let first = format!("disable --now sokmo-php-usage.timer\nstop sokmo-php-usage.service\n{reload}");
        assert_eq!(purge("exit 1", ["running"; 2]), (first, false, false), "killed");
        // dpkg keeps the purge open then, and the next one tries again.
        assert_eq!(
            purge("return 1", ["running"; 2]),
            (reload.into(), false, true),
            "it still writes"
        );
        assert_eq!(
            purge("return 1", [""; 2]),
            (reload.into(), false, true),
            "systemd does not answer"
        );
        // systemd skips the reload then, and PHP can have read the pool before.
        assert_eq!(
            purge("return 0", ["start"; 2]),
            (String::new(), false, true),
            "it starts"
        );
        assert!(at("run/shop-web/requests.log").exists());
        assert_eq!(
            purge("return 0", ["start", "running"]),
            (reload.into(), true, true),
            "it is ready"
        );
        assert_eq!(
            purge("return 0", ["running"; 2]),
            (String::new(), true, true),
            "once is enough"
        );
        // systemd also calls a unit that is not there dead. One that waits for its next start has no process.
        for state in ["dead", "failed", "auto-restart"] {
            fs::write(at("run/shop-web/requests.log"), "1\n").unwrap();
            assert_eq!(purge("return 5", [state; 2]), (reload.into(), true, true), "{state}");
            assert!(!at("run/shop-web/requests.log").exists());
        }
        assert_eq!(
            fs::read_to_string(format!("{units}/reports-web.conf")).unwrap(),
            foreign.replace("/run", &format!("{folder}/run"))
        );
        assert!(at("run/reports-web/requests.log").exists());
        let left = fs::read_to_string(format!("{units}/shop-web.conf")).unwrap();
        assert_eq!(left, format!("{start}access.format = \"%d\"\n"));

        let path = "/etc/systemd/system/shop-web.conf";
        let record = Record {
            site: crate::tests::spec(1),
            user: "site_1".into(),
            uid: 1000,
            installed: [(path.to_owned(), pool.clone())].into(),
            coming: BTreeMap::new(),
            asleep: false,
        };
        assert!(record.wrote(path, &left) && record.wrote(path, &pool));
        assert!(!record.wrote(path, &format!("{left}; mine\n")));
    }
}
