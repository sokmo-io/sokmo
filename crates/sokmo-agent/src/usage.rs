//! Counts what the PHP of each site uses. PHP-FPM writes one short line for each request to a file
//! in memory: time, processor, memory and size, never an address or a name. Every five minutes the
//! lines become a few numbers for the day, and the file is empty again.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sokmo_engine::php::usage::{DAYS, Peak, PhpUsage, SiteUsage, Times};

use crate::SYSTEMCTL;
use crate::host::{self, Host};
use crate::registry::Record;
use crate::system::change;

const STATE: &str = "/var/lib/sokmo/php-usage.json";
const DAY: u64 = 24 * 60 * 60;
/// One line is about 30 bytes. More than this is not counted, and goes away too.
const MOST_READ: u64 = 256 * 1024 * 1024;

const SERVICE_PATH: &str = "/etc/systemd/system/sokmo-php-usage.service";
const SERVICE: &str = "# Managed by the sokmo-agent package.
[Unit]
Description=Count what PHP uses
ConditionPathExistsGlob=/etc/systemd/system/*-web.conf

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
struct Fpm {
    #[serde(rename = "process manager")]
    manager: String,
    #[serde(rename = "start time")]
    start: u64,
    #[serde(rename = "active processes")]
    active: u64,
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
    /// By days since 1970.
    days: BTreeMap<u64, PhpUsage>,
}

pub fn configure(host: &impl Host) -> Result<()> {
    change(host, [(SERVICE_PATH, Some(SERVICE)), (TIMER_PATH, Some(TIMER))], || {
        host.exec(SYSTEMCTL, &["daemon-reload"])?;
        // A timer that already waits would keep its old times.
        host.exec(SYSTEMCTL, &["reenable", TIMER_NAME])?;
        host.exec(SYSTEMCTL, &["restart", TIMER_NAME])?;
        Ok(())
    })
}

/// Counts what is new, and gives the last days of every site.
pub fn read(host: &impl Host) -> Result<Vec<SiteUsage>> {
    count(host, SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn count(host: &impl Host, now: u64) -> Result<Vec<SiteUsage>> {
    let _lock = host::lock(host.lock_dir().join("sokmo-php-usage.lock"))?;
    let records = host.records()?;
    let mut sites = Vec::new();
    for record in records.iter().filter(|record| record.site.php.is_some()) {
        sites.push((record, record.site.target()?.slug().to_owned()));
    }
    // A damaged file costs the numbers of a week, not the counting.
    let mut state: State = host
        .config(STATE)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    state
        .sites
        .retain(|id, _| sites.iter().any(|(record, _)| record.site.id == *id));
    if sites.is_empty() {
        return Ok(Vec::new());
    }

    let today = now / DAY;
    let mut answer = Vec::new();
    for (record, slug) in &sites {
        let kept = state.sites.entry(record.site.id).or_default();
        kept.days.retain(|day, _| *day <= today && day + DAYS > today);
        let day = kept.days.entry(today).or_insert(PhpUsage {
            since: now,
            ..PhpUsage::default()
        });
        match host.requests(&format!("/run/{slug}-web/requests.log"), record.uid) {
            Ok(requests) => add(day, requests, now),
            Err(error) => eprintln!("Cannot count the requests of {slug}: {error:#}"),
        }
        // Nobody answers before the first deploy.
        let fpm = fpm(host, slug, record);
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
            usage: PhpUsage::default(),
        });
    }

    // The first time, what the journal has from before says nothing about these days.
    let since = match state.read_at {
        0 => now,
        read_at => read_at.max(now.saturating_sub(DAY)).min(now),
    };
    match limits(host, &sites, since, now) {
        Ok(hits) => {
            for (id, at, limit) in hits {
                let Some(kept) = state.sites.get_mut(&id) else {
                    continue;
                };
                // An earlier site can have had the same name.
                if kept.days.values().next().is_none_or(|first| at < first.since) {
                    continue;
                }
                if let Some(day) = kept.days.get_mut(&today) {
                    Times::add(limit(day), at);
                }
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

fn fpm(host: &impl Host, slug: &str, record: &Record) -> Option<Fpm> {
    let socket = format!("/run/{slug}-web/status.sock");
    let text = host.fpm_status(&socket, record.uid, Duration::from_secs(1)).ok()?;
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

/// Reads the lines and empties the file. The folder belongs to the site, so anything can be there.
pub fn take_requests(path: &str, owner: u32) -> Result<Requests> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Requests::default()),
        Err(error) => return Err(error.into()),
    };
    let about = file.metadata()?;
    ensure!(about.is_file() && about.uid() == owner, "Unsafe file {path}");
    let found = add_up(BufReader::with_capacity(64 * 1024, (&file).take(MOST_READ)));
    file.set_len(0)?;
    found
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
    use std::fs;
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
        fn records(&self) -> Result<Vec<Record>> {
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
            };
            Ok(vec![
                record(1, "shop", Some(PhpVersion::V8_5)),
                record(2, "blog", Some(PhpVersion::V8_4)),
                Record {
                    site: SiteSpec {
                        slug: "api".into(),
                        ..crate::tests::spec(3)
                    },
                    ..record(3, "api", None)
                },
            ])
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
        let first = server.shop(MONDAY);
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
}
