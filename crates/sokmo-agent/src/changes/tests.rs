use std::cell::Cell;
use std::collections::HashMap;
use std::fs::FileTimes;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::SystemTime;

use anyhow::ensure;

use super::*;
use crate::tests::spec;

/// Three Rust sites behind Caddy, with PostgreSQL.
struct Server {
    files: Mutex<HashMap<String, String>>,
    versions: Mutex<BTreeMap<&'static str, (&'static str, &'static str)>>,
    running: Mutex<BTreeSet<String>>,
    failing: Mutex<BTreeSet<&'static str>>,
    boot: AtomicU64,
    sites: AtomicU64,
    /// The status by site. 200 when it is not here.
    status: Mutex<HashMap<u64, u16>>,
    /// Sites that answer again after so many questions.
    late: Mutex<HashMap<u64, u32>>,
    asked: Mutex<Vec<u64>>,
    slow: Option<SlowSites>,
    needs: Mutex<Duration>,
}

struct Fixture {
    server: Server,
    dir: tempfile::TempDir,
    writes: Cell<u64>,
}

impl Server {
    fn asked(&self) -> Vec<u64> {
        let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
        asked.sort_unstable();
        asked
    }
}

impl Host for Server {
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.lock().unwrap().contains_key(path))
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.lock().unwrap().get(path).cloned())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.files
            .lock()
            .unwrap()
            .insert(path.into(), String::from_utf8(data.to_vec())?);
        Ok(())
    }

    fn records(&self) -> Result<Vec<Record>> {
        self.entries()?.into_iter().map(|(_, record)| record).collect()
    }

    fn entries(&self) -> Result<Vec<(String, Result<Record>)>> {
        if self.exists(&registry::path(1))? {
            return crate::tests::three_entries(self);
        }
        let mut sites: Vec<_> = (1..=self.sites.load(Ordering::Relaxed))
            .map(|id| Record {
                site: spec(id),
                user: format!("site_{id}"),
                uid: 1000 + u32::try_from(id).unwrap(),
                installed: BTreeMap::new(),
                coming: BTreeMap::new(),
                asleep: false,
            })
            .collect();
        if self.slow.is_some() {
            sites.reverse();
        }
        Ok(sites.into_iter().map(|r| (registry::path(r.site.id), Ok(r))).collect())
    }

    fn web_page(&self, port: u16, _: &str, path: &str, limit: Duration) -> Result<u16> {
        assert_eq!(path, "/up");
        let id = u64::from(port) - 8100;
        self.asked.lock().unwrap().push(id);
        ensure!(limit >= *self.needs.lock().unwrap(), "Timed out");
        if let Some(slow) = &self.slow
            && id > 10
        {
            slow.hang(id, limit);
            bail!("Timed out");
        }
        if let Some(left) = self.late.lock().unwrap().get_mut(&id)
            && *left > 0
        {
            *left -= 1;
            bail!("Connection refused");
        }
        let status = self.status.lock().unwrap().get(&id).copied().unwrap_or(200);
        ensure!(status > 0, "Connection refused");
        Ok(status)
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        let lines = |units: Vec<String>| {
            units
                .iter()
                .map(|unit| format!("{unit} loaded active running Something\n"))
                .collect()
        };
        Ok(match (program, args) {
            (DPKG_QUERY, _) => self
                .versions
                .lock()
                .unwrap()
                .iter()
                .map(|(name, (source, version))| format!("{name}\tinstalled\t{source}\t{version}\n"))
                .chain(["old-thing\tconfig-files\told-thing\t1.0\n".to_owned()])
                .collect(),
            (SYSTEMCTL, ["show", "--timestamp=unix", ..]) => {
                format!("UserspaceTimestamp=@{}\n", self.boot.load(Ordering::Relaxed))
            }
            (SYSTEMCTL, ["list-units", _, "--state=running", ..]) => {
                lines(self.running.lock().unwrap().iter().cloned().collect())
            }
            (SYSTEMCTL, ["list-units", _, "--state=failed,auto-restart", ..]) => lines(
                self.failing
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|unit| (*unit).to_owned())
                    .collect(),
            ),
            // No release task runs.
            (SYSTEMCTL, ["is-active", _]) => "inactive\n".into(),
            _ => bail!("unexpected {program} {args:?}"),
        })
    }
}

const BUILD: &str = "sokmo-build-019b4d3c-7a00-7c3e-9b1a-0123456789ab.service";

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            server: Server {
                files: Mutex::default(),
                versions: Mutex::new(BTreeMap::from([
                    ("caddy", ("caddy", "2.10.0")),
                    ("bash", ("bash", "5.2-1")),
                    ("php8.4-cli", ("php8.4", "8.4.28-1+deb")),
                    ("php8.4-fpm", ("php8.4", "8.4.28-1+deb")),
                ])),
                running: Mutex::new(
                    [
                        "caddy.service",
                        "postgresql@18-main.service",
                        "redis-server.service",
                        "app-1-web.service",
                        "app-1-worker@1.service",
                        "user@1000.service",
                        BUILD,
                        "sokmo-build-step.service",
                        "sokmo-build-shop-worker@1.service",
                        "fwupd.service",
                    ]
                    .map(String::from)
                    .into(),
                ),
                failing: Mutex::default(),
                boot: AtomicU64::new(1_700_000_000),
                sites: AtomicU64::new(3),
                status: Mutex::default(),
                late: Mutex::default(),
                asked: Mutex::default(),
                slow: None,
                needs: Mutex::default(),
            },
            dir: tempfile::tempdir().unwrap(),
            writes: Cell::new(0),
        };
        fs::create_dir(fixture.dir.path().join("info")).unwrap();
        fixture.wrote();
        fixture
    }

    /// A server whose calm state is known.
    fn calm() -> Self {
        let fixture = Self::new();
        fixture.check();
        assert!(fixture.records().is_empty());
        fixture.server.asked();
        fixture
    }

    fn changes(&self) -> Changes<'_, Server> {
        let dir = self.dir.path();
        Changes::in_folder(&self.server, dir, dir.join("no-lock"), Duration::from_secs(60))
    }

    fn check(&self) {
        self.changes().check(true).unwrap();
    }

    fn records(&self) -> Vec<ServerChange> {
        self.changes().status().unwrap().records.to_vec()
    }

    fn only(&self) -> ServerChange {
        let records = self.records();
        assert_eq!(records.len(), 1, "{records:?}");
        records.into_iter().next().unwrap()
    }

    /// dpkg wrote its list.
    fn wrote(&self) {
        self.writes.set(self.writes.get() + 1);
        let path = self.dir.path().join("status");
        fs::write(&path, "").unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + self.writes.get());
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_times(FileTimes::new().set_modified(time)).unwrap();
    }

    fn install(&self, name: &'static str, version: &'static str) {
        let source = self
            .server
            .versions
            .lock()
            .unwrap()
            .get(name)
            .map_or(name, |(source, _)| source);
        self.server.versions.lock().unwrap().insert(name, (source, version));
        fs::write(self.dir.path().join("info").join(format!("{name}.list")), "").unwrap();
        self.wrote();
    }

    fn stop(&self, unit: &'static str, failed: bool) {
        self.server.running.lock().unwrap().remove(unit);
        if failed {
            self.server.failing.lock().unwrap().insert(unit);
        }
    }

    /// As if the last record were from long ago.
    fn later(&self) {
        let mut state = self.changes().state().unwrap();
        for record in &mut state.records {
            record.checked_at -= SAME_CHANGE + 1;
        }
        self.changes().save(&state).unwrap();
    }
}

fn units(record: &ServerChange) -> Vec<&str> {
    record.services.iter().map(|service| service.unit.as_str()).collect()
}

#[test]
fn a_harmless_update_is_one_quiet_record() {
    let fixture = Fixture::calm();
    fixture.check();
    assert!(fixture.records().is_empty(), "nothing changed");
    fixture.server.asked();

    fixture.install("bash", "5.2-2");
    fixture.check();
    let record = fixture.only();
    assert_eq!((record.sites, record.stopped_sites()), (3, 0));
    assert!(record.services.is_empty() && record.automatic && !record.restarted);
    assert_eq!(record.programs.len(), 1);
    assert_eq!(record.programs[0].source, "bash");
    assert_eq!(record.programs[0].from, "5.2-1");
    assert_eq!(record.programs[0].to, "5.2-2");
    assert_eq!(fixture.server.asked(), [1, 2, 3], "each site is asked once");
    fixture.check();
    assert_eq!(fixture.records().len(), 1);
}

#[test]
fn a_site_that_stops_is_named_and_one_that_was_down_before_is_not() {
    let fixture = Fixture::new();
    fixture.server.status.lock().unwrap().insert(3, 502);
    fixture.check();
    fixture.install("php8.4-cli", "8.4.29-1+deb");
    fixture.server.status.lock().unwrap().insert(1, 0);
    // A page that is not there is an answer.
    fixture.server.status.lock().unwrap().insert(2, 404);
    fixture.check();
    let record = fixture.only();
    assert_eq!((record.sites, record.stopped), (2, vec![1]));

    // The next update does not name it again.
    fixture.later();
    fixture.install("bash", "5.3");
    fixture.check();
    let last = fixture.records().pop().unwrap();
    assert_eq!((last.sites, last.stopped), (1, vec![]));
}

#[test]
fn a_site_gets_a_moment_to_come_back() {
    let fixture = Fixture::calm();
    fixture.server.late.lock().unwrap().insert(2, 3);
    fixture.install("bash", "5.3");
    let mut changes = fixture.changes();
    changes.after_update = Duration::from_secs(5);
    changes.check(true).unwrap();
    assert_eq!((fixture.only().sites, fixture.only().stopped), (3, vec![]));
    let asked = fixture.server.asked();
    assert_eq!(asked.iter().filter(|id| **id == 1).count(), 1, "{asked:?}");
}

#[test]
fn many_steps_of_one_run_are_one_record() {
    let fixture = Fixture::calm();
    fixture.install("php8.4-cli", "8.4.29-1+deb");
    fixture.server.status.lock().unwrap().insert(1, 0);
    fixture.check();
    let first = fixture.only();
    assert_eq!(first.stopped, [1]);

    fixture.install("php8.4-fpm", "8.4.29-1+deb");
    fixture.install("caddy", "2.10.1");
    fixture.server.status.lock().unwrap().clear();
    fixture.changes().check(false).unwrap();
    let record = fixture.only();
    assert_eq!((record.id, record.at), (first.id, first.at));
    assert!(!record.automatic);
    assert_eq!((record.sites, record.stopped), (3, vec![]), "it answers again");
    let programs: Vec<_> = record
        .programs
        .iter()
        .map(|program| (program.source.as_str(), program.from.as_str(), program.packages))
        .collect();
    assert_eq!(programs, [("caddy", "2.10.0", 1), ("php8.4", "8.4.28-1+deb", 2)]);

    fixture.later();
    fixture.install("caddy", "2.10.2");
    fixture.check();
    let records = fixture.records();
    assert_eq!(records.len(), 2);
    assert!(records[1].id > records[0].id);
    assert_eq!(records[1].programs[0].from, "2.10.1");
}

#[test]
fn only_the_step_that_breaks_something_is_blamed() {
    let fixture = Fixture::calm();
    fixture.install("bash", "5.3");
    fixture.check();
    fixture.install("php8.4-cli", "8.4.29-1+deb");
    fixture.check();
    assert_eq!(fixture.only().programs.len(), 2);

    fixture.install("caddy", "2.10.1");
    fixture.stop("caddy.service", false);
    fixture.check();
    let names = |record: &ServerChange| -> Vec<String> {
        let programs = record.programs.iter();
        programs.map(|program| program.source.clone()).collect()
    };
    let records = fixture.records();
    assert_eq!(records.len(), 2);
    assert_eq!((records[0].sites, records[0].stopped_sites()), (3, 0));
    assert_eq!(names(&records[0]), ["php8.4", "bash"]);
    assert_eq!(
        (names(&records[1]), records[1].stopped_sites()),
        (vec!["caddy".into()], 3)
    );
    assert!(records[1].id > records[0].id);

    // What comes after it can repair it, so it joins.
    fixture.install("bash", "5.4");
    fixture.check();
    let records = fixture.records();
    assert_eq!(records.len(), 2);
    assert_eq!(names(&records[1]), ["caddy", "bash"]);
}

#[test]
fn a_program_that_goes_back_at_once_leaves_no_record() {
    let fixture = Fixture::calm();
    fixture.install("caddy", "2.10.1");
    fixture.check();
    assert_eq!(fixture.records().len(), 1);
    fixture.install("caddy", "2.10.0");
    fixture.check();
    assert!(fixture.records().is_empty());
}

#[test]
fn the_web_server_is_named_when_it_only_stopped_and_others_when_they_failed() {
    let fixture = Fixture::calm();
    fixture.install("caddy", "2.10.1");
    fixture.stop("caddy.service", false);
    fixture.stop("fwupd.service", false);
    fixture.stop("user@1000.service", true);
    fixture.stop(BUILD, true);
    fixture.stop("sokmo-build-step.service", true);
    // Only its name begins like that of a build.
    fixture.stop("sokmo-build-shop-worker@1.service", true);
    fixture.stop("app-1-worker@1.service", true);
    fixture.check();
    let record = fixture.only();
    assert_eq!(
        units(&record),
        [
            "caddy.service",
            "sokmo-build-shop-worker@1.service",
            "app-1-worker@1.service"
        ]
    );
    assert_eq!(record.services[2].site, Some(1));
    // On its own port each site still answers, but no visitor gets there.
    assert_eq!((record.sites, record.stopped), (3, vec![1, 2, 3]));
}

/// systemd-run gives such names to what ends by itself, and the slug of a site can begin the same.
#[test]
fn a_site_whose_name_begins_like_a_passing_unit_is_watched() {
    let fixture = Fixture::new();
    let passing = [
        "run-u42.service",
        "run-r0b1c2d3e4f5061728394a5b6c7d8e9f0.service",
        "run-p812-i3045.service",
        "sokmo-refresh-812.service",
    ];
    let of_a_site = [
        "run-club-worker@1.service",
        "run-r1-worker@1.service",
        "sokmo-refresh-worker@1.service",
    ];
    for unit in passing.into_iter().chain(of_a_site) {
        fixture.server.running.lock().unwrap().insert(unit.to_owned());
    }
    fixture.check();
    fixture.install("bash", "5.2-2");
    for unit in passing.into_iter().chain(of_a_site) {
        fixture.stop(unit, true);
    }
    fixture.check();
    assert_eq!(units(&fixture.only()), of_a_site);
}

#[test]
fn a_restart_names_what_did_not_come_back() {
    let fixture = Fixture::calm();
    let now = now().unwrap();
    fixture.server.boot.store(now - 120, Ordering::Relaxed);
    fixture.stop("redis-server.service", true);
    fixture.stop("app-1-web.service", true);
    fixture.server.status.lock().unwrap().insert(1, 0);
    assert!(fixture.changes().status().unwrap().checking);
    fixture.check();
    let record = fixture.only();
    assert!(record.restarted && record.programs.is_empty());
    assert_eq!((record.at, record.sites), (now - 120, 3));
    assert_eq!(record.stopped, [1]);
    assert_eq!(units(&record), ["redis-server.service"], "the site stands for its unit");
    assert!(!fixture.changes().status().unwrap().checking);
}

#[test]
fn an_update_cut_off_by_a_restart_is_noticed_afterwards() {
    let fixture = Fixture::calm();
    fixture.install("caddy", "2.10.1");
    fixture.server.boot.store(now().unwrap() - 60, Ordering::Relaxed);
    fixture.check();
    let record = fixture.only();
    assert!(record.restarted);
    assert_eq!(record.programs[0].source, "caddy");
}

#[test]
fn a_site_that_somebody_works_on_does_not_count() {
    for marker in [registry::changing(2), registry::removing(2), registry::deploying(2)] {
        let fixture = Fixture::calm();
        fixture.install("bash", "5.3");
        fixture.server.status.lock().unwrap().insert(2, 0);
        let until = (now().unwrap() + 300).to_string();
        fixture.server.files.lock().unwrap().insert(marker.clone(), until);
        fixture.check();
        assert_eq!((fixture.only().sites, fixture.only().stopped), (2, vec![]), "{marker}");
        // It is still known as one that answered.
        assert!(fixture.changes().state().unwrap().calm.unwrap().sites.contains(&2));
    }
}

#[test]
fn a_new_package_is_no_update() {
    let fixture = Fixture::calm();
    fixture.install("php8.5-cli", "8.5.1-1");
    assert!(fixture.changes().status().unwrap().checking);
    fixture.check();
    let status = fixture.changes().status().unwrap();
    assert!(status.records.is_empty() && !status.checking);
}

#[test]
fn the_time_is_when_the_first_package_was_unpacked() {
    let fixture = Fixture::calm();
    fixture.install("bash", "5.3");
    fixture.install("caddy", "2.10.1");
    let unpacked = now().unwrap() - 300;
    let list = fixture.dir.path().join("info/bash.list");
    let file = fs::File::options().write(true).open(list).unwrap();
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(unpacked);
    file.set_times(FileTimes::new().set_modified(time)).unwrap();
    fixture.check();
    assert_eq!(fixture.only().at, unpacked);
}

#[test]
fn the_list_stays_small() {
    let fixture = Fixture::calm();
    fixture.server.sites.store(150, Ordering::Relaxed);
    fixture.check();
    for id in 1..=150 {
        fixture.server.status.lock().unwrap().insert(id, 0);
    }
    let versions: Vec<&'static str> = (0..30)
        .map(|n| &*Box::leak(format!("6.{n}").into_boxed_str()))
        .collect();
    fixture.install("bash", versions[0]);
    fixture.check();
    let record = fixture.only();
    assert_eq!(
        (record.stopped.len(), record.more_stopped, record.sites),
        (100, 50, 150)
    );
    for version in &versions[1..] {
        fixture.later();
        fixture.install("bash", version);
        fixture.check();
    }
    let records = fixture.records();
    assert_eq!(records.len(), RECORDS);
    assert_eq!(records.last().unwrap().programs[0].to, "6.29");
}

#[test]
fn a_damaged_file_starts_again_without_a_false_record() {
    let fixture = Fixture::calm();
    fixture.install("bash", "5.3");
    fixture.server.files.lock().unwrap().insert(STATE.into(), "{".into());
    assert_eq!(fixture.changes().status().unwrap(), ServerChanges::default());
    fixture.check();
    assert!(fixture.records().is_empty());
    assert!(fixture.changes().state().unwrap().calm.is_some());
}

#[test]
fn a_look_at_the_sources_is_not_the_daily_work() {
    let fixture = Fixture::new();
    let changes = fixture.changes();
    assert!(!changes.daily_work().unwrap());
    let daily = host::lock(&changes.daily_lock).unwrap();
    assert!(changes.daily_work().unwrap());
    let _look = host::lock(&changes.look_lock).unwrap();
    assert!(!changes.daily_work().unwrap());
    drop(daily);
    assert!(!changes.daily_work().unwrap());
}

#[test]
fn the_daily_work_is_noticed_while_the_hook_of_another_run_waits() {
    let fixture = Fixture::new();
    let mut changes = fixture.changes();
    changes.dpkg_lock = fixture.dir.path().join("dpkg");
    let dpkg = fs::File::create(&changes.dpkg_lock).unwrap();
    // SAFETY: all fields of flock are integers for which zero is valid.
    let mut whole: libc::flock = unsafe { std::mem::zeroed() };
    whole.l_type = libc::F_WRLCK as libc::c_short;
    // Belongs to the open file, so this process sees it as if another one held it.
    // SAFETY: the file stays open and the lock points to an initialized flock during the call.
    assert_eq!(unsafe { libc::fcntl(dpkg.as_raw_fd(), libc::F_OFD_SETLK, &whole) }, 0);

    let work = |daily: bool| {
        let dpkg = dpkg.try_clone().unwrap();
        let _daily = daily.then(|| host::lock(&changes.daily_lock).unwrap());
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            // SAFETY: all fields of flock are integers for which zero is valid.
            let mut free: libc::flock = unsafe { std::mem::zeroed() };
            free.l_type = libc::F_UNLCK as libc::c_short;
            // SAFETY: the file stays open and the lock points to an initialized flock during the call.
            unsafe { libc::fcntl(dpkg.as_raw_fd(), libc::F_OFD_SETLK, &free) }
        });
        let automatic = changes.wait(false).unwrap();
        assert_eq!(done.join().unwrap(), 0);
        automatic
    };
    assert!(work(true), "the daily work began after the hook did");
    // SAFETY: the file stays open and the lock points to an initialized flock during the call.
    assert_eq!(unsafe { libc::fcntl(dpkg.as_raw_fd(), libc::F_OFD_SETLK, &whole) }, 0);
    assert!(!work(false), "somebody else installs");
    assert!(!changes.wait(false).unwrap() && changes.wait(true).unwrap());
}

#[test]
fn a_short_check_keeps_the_other_two_sites_for_the_next_change() {
    for restart in [false, true] {
        let fixture = Fixture::calm();
        if restart {
            fixture.server.boot.store(1_700_000_100, Ordering::Relaxed);
        } else {
            fixture.install("bash", "5.3");
        }
        fixture.server.status.lock().unwrap().insert(1, 0);
        let mut changes = fixture.changes();
        changes.after_update = Duration::ZERO;
        changes.after_restart = Duration::ZERO;
        changes.asking = Duration::from_secs(2);
        let start = Instant::now();
        let calls = AtomicU64::new(0);
        let clock = || {
            let tick = calls.fetch_add(1, Ordering::Relaxed);
            if tick < 2 {
                start
            } else {
                start + Duration::from_secs(2)
            }
        };
        changes.clock = &clock;
        changes.check(true).unwrap();
        let record = fixture.only();
        assert_eq!(record.stopped, [1]);
        assert_eq!(record.sites, 1);
        assert_eq!(serde_json::to_value(&record).unwrap()["unchecked"], 2);
        assert_eq!(changes.state().unwrap().calm.unwrap().sites, [2, 3].into());

        fixture.later();
        fixture.install("bash", "5.4");
        fixture.server.status.lock().unwrap().insert(3, 0);
        fixture.check();
        assert_eq!(fixture.records()[1].stopped, [3]);
    }
}

#[test]
fn a_quiet_look_forgets_only_removed_sites_when_time_runs_out() {
    let fixture = Fixture::calm();
    fixture.server.sites.store(2, Ordering::Relaxed);
    let mut changes = fixture.changes();
    changes.asking = Duration::ZERO;
    changes.check(true).unwrap();
    fixture.server.sites.store(4, Ordering::Relaxed);
    changes.check(true).unwrap();
    assert_eq!(changes.state().unwrap().calm.unwrap().sites, [1, 2].into());
    assert!(fixture.server.asked().is_empty());
}

#[derive(Default)]
struct SlowSites {
    waiting: Mutex<Vec<u64>>,
    workers: Mutex<std::collections::HashSet<std::thread::ThreadId>>,
    ready: Condvar,
    elapsed: AtomicU64,
}

impl SlowSites {
    fn hang(&self, id: u64, limit: Duration) {
        self.workers.lock().unwrap().insert(std::thread::current().id());
        let mut waiting = self.waiting.lock().unwrap();
        waiting.push(id);
        self.ready.notify_all();
        // All four must be in flight before the fourth can finish ahead of the first.
        if id >= 37 {
            let (guard, _) = self
                .ready
                .wait_timeout_while(waiting, Duration::from_secs(30), |ids| {
                    ids.len() < 4 || (id > 37 && !ids.contains(&36))
                })
                .unwrap();
            waiting = guard;
        }
        assert!(waiting.len() >= 4, "the four requests did not overlap");
        if id.is_multiple_of(4) {
            self.elapsed.fetch_add(limit.as_secs(), Ordering::Relaxed);
        }
    }
}

#[test]
fn thirty_slow_sites_leave_time_for_the_other_ten_and_keep_site_order() {
    let mut fixture = Fixture::new();
    fixture.server.sites.store(40, Ordering::Relaxed);
    fixture.check();
    fixture.server.asked();
    fixture.server.slow = Some(SlowSites::default());
    fixture.install("bash", "5.3");
    let mut changes = fixture.changes();
    changes.after_update = Duration::ZERO;
    let start = Instant::now();
    let clock = || start + Duration::from_secs(fixture.server.slow.as_ref().unwrap().elapsed.load(Ordering::Relaxed));
    changes.clock = &clock;
    changes.check(true).unwrap();
    let record = fixture.only();
    assert_eq!(record.stopped, (11..=40).rev().collect::<Vec<_>>());
    assert_eq!(record.sites, 40);
    assert_eq!(fixture.server.slow.as_ref().unwrap().workers.lock().unwrap().len(), 4);
    assert_eq!(fixture.server.asked(), (1..=40).collect::<Vec<_>>());
    assert!(serde_json::to_value(record).unwrap().get("unchecked").is_none());
}

#[test]
fn the_next_regular_look_completes_the_restart_record() {
    let fixture = Fixture::calm();
    fixture.server.boot.store(now().unwrap() - 120, Ordering::Relaxed);
    let mut changes = fixture.changes();
    changes.after_restart = Duration::ZERO;
    changes.asking = Duration::ZERO;
    changes.check(true).unwrap();
    let first = fixture.only();
    assert!(first.stopped.is_empty());
    fixture.server.sites.store(4, Ordering::Relaxed);
    fixture.server.status.lock().unwrap().extend([(2, 0), (4, 0)]);
    fixture.check();
    let record = fixture.only();
    assert_eq!(first.id, record.id);
    assert_eq!(record.stopped, [2]);
    assert_eq!(record.sites, 3);
    assert!(record.restarted);
}

#[test]
fn four_hundred_slow_sites_share_ninety_seconds_after_a_restart() {
    let fixture = Fixture::new();
    fixture.server.sites.store(400, Ordering::Relaxed);
    fixture.check();
    fixture.server.asked();
    fixture.server.boot.store(now().unwrap() - 120, Ordering::Relaxed);
    fixture
        .server
        .status
        .lock()
        .unwrap()
        .extend((1..=400).map(|id| (id, 0)));

    let start = Instant::now();
    let ticks = AtomicU64::new(0);
    // Four requests take two seconds.
    let clock = || {
        let tick = ticks.fetch_add(1, Ordering::Relaxed);
        start + Duration::from_secs(2 * (tick.saturating_sub(1) / 4))
    };
    let mut changes = fixture.changes();
    changes.clock = &clock;
    changes.after_restart = AFTER_RESTART;
    changes.check(true).unwrap();
    let record = fixture.only();
    assert_eq!(fixture.server.asked(), (1..=180).collect::<Vec<_>>());
    assert_eq!((record.sites, record.more_stopped, record.unchecked), (180, 80, 220));
    assert_eq!(record.stopped, (1..=100).collect::<Vec<_>>());
    assert_eq!(changes.state().unwrap().calm.unwrap().sites, (181..=400).collect());

    ticks.store(0, Ordering::Relaxed);
    changes.check(true).unwrap();
    assert_eq!(fixture.server.asked(), (181..=300).collect::<Vec<_>>());
    let record = fixture.only();
    assert_eq!((record.sites, record.more_stopped, record.unchecked), (300, 200, 100));
}

#[test]
fn a_site_asked_just_before_the_deadline_gets_two_seconds() {
    let fixture = Fixture::calm();
    fixture.install("bash", "5.3");
    *fixture.server.needs.lock().unwrap() = look::ANSWER;
    let mut changes = fixture.changes();
    let start = Instant::now();
    let calls = AtomicU64::new(0);
    let clock = || match calls.fetch_add(1, Ordering::Relaxed) {
        0 => start,
        _ => start + Duration::from_millis(59_900),
    };
    changes.clock = &clock;
    changes.after_update = Duration::ZERO;
    changes.check(true).unwrap();
    assert_eq!((fixture.only().sites, fixture.only().stopped), (3, vec![]));
}

#[test]
fn a_restart_gives_a_site_ninety_seconds() {
    let fixture = Fixture::calm();
    fixture.server.boot.store(1_700_000_100, Ordering::Relaxed);
    fixture.server.late.lock().unwrap().insert(2, 1);
    let start = Instant::now();
    let clock = || {
        let asked = fixture.server.asked.lock().unwrap().len();
        start + Duration::from_secs(if asked < 3 { 0 } else { 75 })
    };
    let mut changes = fixture.changes();
    changes.clock = &clock;
    changes.after_restart = AFTER_RESTART;
    changes.pause = Duration::ZERO;
    changes.check(true).unwrap();
    assert_eq!(fixture.server.asked(), [1, 2, 2, 3]);
    assert!(fixture.only().stopped.is_empty());
}

#[test]
fn an_update_stops_retrying_after_twenty_seconds() {
    let fixture = Fixture::calm();
    fixture.install("bash", "5.3");
    fixture.server.late.lock().unwrap().insert(2, 1);
    let start = Instant::now();
    let clock = || {
        let asked = fixture.server.asked.lock().unwrap().len();
        start + if asked < 3 { Duration::ZERO } else { AFTER_UPDATE }
    };
    let mut changes = fixture.changes();
    changes.clock = &clock;
    changes.after_update = AFTER_UPDATE;
    changes.pause = Duration::ZERO;
    changes.check(true).unwrap();
    assert_eq!(fixture.only().stopped, [2]);
}

#[test]
fn a_site_stays_stopped_when_the_next_step_has_no_time_for_it() {
    let fixture = Fixture::calm();
    fixture.install("bash", "5.3");
    fixture.server.status.lock().unwrap().insert(1, 0);
    fixture.check();
    assert_eq!(fixture.only().stopped, [1]);
    fixture.install("bash", "5.4");
    let mut changes = fixture.changes();
    changes.asking = Duration::ZERO;
    changes.check(true).unwrap();
    let second = fixture.only();
    for _ in 0..3 {
        fixture.check();
    }
    let last = fixture.only();
    assert_eq!((second.stopped, second.sites, second.unchecked), (vec![1], 1, 2));
    assert_eq!((last.stopped, last.sites, last.unchecked), (vec![1], 3, 0));
}

#[test]
fn even_stops_beyond_the_first_hundred_survive_the_next_step() {
    let fixture = Fixture::new();
    fixture.server.sites.store(103, Ordering::Relaxed);
    fixture.check();
    fixture.install("bash", "5.3");
    fixture
        .server
        .status
        .lock()
        .unwrap()
        .extend((1..=102).map(|id| (id, 0)));
    fixture.check();
    assert_eq!(fixture.only().more_stopped, 2);

    fixture.install("bash", "5.4");
    let mut changes = fixture.changes();
    changes.asking = Duration::ZERO;
    changes.check(true).unwrap();
    let second = fixture.only();
    assert_eq!((second.sites, second.more_stopped, second.unchecked), (102, 2, 1));
    fixture.server.status.lock().unwrap().insert(103, 0);
    fixture.check();
    let last = fixture.only();
    assert_eq!((last.sites, last.more_stopped, last.unchecked), (103, 3, 0));

    fixture.server.status.lock().unwrap().remove(&102);
    fixture.install("bash", "5.5");
    fixture.check();
    let last = fixture.only();
    assert_eq!((last.sites, last.more_stopped, last.unchecked), (103, 2, 0));
}

#[test]
fn a_later_failure_counts_only_in_the_first_hour_after_the_change() {
    let fixture = Fixture::calm();
    let sites = targets(&fixture.server.records().unwrap());
    let mut state = State {
        records: vec![ServerChange {
            at: 100,
            checked_at: 130,
            unchecked: 3,
            ..ServerChange::default()
        }],
        pending: [1, 2, 3].into(),
        ..State::default()
    };
    let first = Answers {
        no: [1].into(),
        unchecked: [2, 3].into(),
        ..Answers::default()
    };
    assert!(state.finish(&sites, &first, 3699));
    assert_eq!(state.pending, [2, 3].into());
    let late = Answers {
        no: [2].into(),
        unchecked: [3].into(),
        ..Answers::default()
    };
    assert!(state.finish(&sites, &late, 3701));
    assert!(state.pending.is_empty());
    let record = &state.records[0];
    assert_eq!((record.sites, record.unchecked), (1, 2));
    assert_eq!(record.stopped, [1]);
}

#[test]
fn a_step_leaves_an_old_record_with_unnamed_stops_intact() {
    let fixture = Fixture::new();
    fixture.server.sites.store(101, Ordering::Relaxed);
    fixture.check();
    fixture.install("bash", "5.3");
    fixture.stop("caddy.service", false);
    fixture.check();
    let first = fixture.only();
    assert_eq!(first.more_stopped, 1);
    let changes = fixture.changes();
    let mut state = changes.state().unwrap();
    state.extra_stopped.clear();
    changes.save(&state).unwrap();

    fixture.install("bash", "5.4");
    fixture.check();
    let records = fixture.records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0], first);
    assert_eq!((records[1].sites, records[1].unchecked), (0, 0));
}

#[test]
fn damaged_neighbour_stays_unchecked_until_it_can_be_asked() -> Result<()> {
    let fixture = Fixture::calm();
    let host = &fixture.server;
    for record in host.records()? {
        record.save(host)?;
    }
    let file = registry::path(2);
    let before = host.config(&file)?.unwrap();
    host.save(&file, b"{")?;
    fixture.install("bash", "5.2-2");
    fixture.changes().check(true)?;
    assert_eq!(host.asked(), [1, 3]);
    assert_eq!((fixture.only().sites, fixture.only().unchecked), (2, 1));
    fixture.check();
    assert_eq!(fixture.only().unchecked, 1);
    assert!(fixture.changes().state()?.calm.unwrap().sites.contains(&2));
    host.save(&file, before.as_bytes())?;
    fixture.check();
    assert_eq!((fixture.only().sites, fixture.only().unchecked), (3, 0));
    Ok(())
}

#[test]
fn damaged_neighbour_missing_at_the_first_look_is_not_a_known_answer() -> Result<()> {
    let fixture = Fixture::new();
    let host = &fixture.server;
    for record in host.records()? {
        record.save(host)?;
    }
    let before = host.config(&registry::path(2))?.unwrap();
    host.save(&registry::path(2), b"{")?;
    fixture.check();
    fixture.install("bash", "5.2-2");
    fixture.check();
    assert_eq!((fixture.only().sites, fixture.only().unchecked), (2, 1));
    // Nobody knows whether this site answered before the update.
    host.save(&registry::path(2), before.as_bytes())?;
    host.status.lock().unwrap().insert(2, 500);
    fixture.check();
    assert_eq!(fixture.only().stopped_sites(), 0);
    Ok(())
}

#[test]
fn a_stopped_site_whose_record_is_damaged_since_keeps_its_own_change() {
    let state = || State {
        records: vec![ServerChange {
            at: 100,
            checked_at: 130,
            stopped: vec![2],
            ..ServerChange::default()
        }],
        ..State::default()
    };
    assert!(state().earlier(140, false, &[3].into()).is_some());
    let mut kept = state();
    assert!(kept.earlier(140, false, &[2].into()).is_none());
    assert_eq!(kept.records[0].stopped, [2]);
}
