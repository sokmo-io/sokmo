use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::FileTimes;
use std::os::fd::AsRawFd;
use std::time::SystemTime;

use anyhow::ensure;

use super::*;
use crate::tests::spec;

/// Three Rust sites behind Caddy, with PostgreSQL.
struct Server {
    files: RefCell<HashMap<String, String>>,
    versions: RefCell<BTreeMap<&'static str, (&'static str, &'static str)>>,
    running: RefCell<BTreeSet<String>>,
    failing: RefCell<BTreeSet<&'static str>>,
    boot: Cell<u64>,
    sites: Cell<u64>,
    /// The status by site. 200 when it is not here.
    status: RefCell<HashMap<u64, u16>>,
    /// Sites that answer again after so many questions.
    late: RefCell<HashMap<u64, u32>>,
    asked: RefCell<Vec<u64>>,
}

struct Fixture {
    server: Server,
    dir: tempfile::TempDir,
    writes: Cell<u64>,
}

impl Host for Server {
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.files
            .borrow_mut()
            .insert(path.into(), String::from_utf8(data.to_vec())?);
        Ok(())
    }

    fn records(&self) -> Result<Vec<Record>> {
        Ok((1..=self.sites.get())
            .map(|id| Record {
                site: spec(id),
                user: format!("site_{id}"),
                uid: 1000 + u32::try_from(id).unwrap(),
                installed: BTreeMap::new(),
                coming: BTreeMap::new(),
            })
            .collect())
    }

    fn web_page(&self, port: u16, _: &str, path: &str, _: Duration) -> Result<u16> {
        assert_eq!(path, "/up");
        let id = u64::from(port) - 8100;
        self.asked.borrow_mut().push(id);
        if let Some(left) = self.late.borrow_mut().get_mut(&id)
            && *left > 0
        {
            *left -= 1;
            bail!("Connection refused");
        }
        let status = self.status.borrow().get(&id).copied().unwrap_or(200);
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
                .borrow()
                .iter()
                .map(|(name, (source, version))| format!("{name}\tinstalled\t{source}\t{version}\n"))
                .chain(["old-thing\tconfig-files\told-thing\t1.0\n".to_owned()])
                .collect(),
            (SYSTEMCTL, ["show", "--timestamp=unix", ..]) => format!("UserspaceTimestamp=@{}\n", self.boot.get()),
            (SYSTEMCTL, ["list-units", _, "--state=running", ..]) => {
                lines(self.running.borrow().iter().cloned().collect())
            }
            (SYSTEMCTL, ["list-units", _, "--state=failed,auto-restart", ..]) => {
                lines(self.failing.borrow().iter().map(|unit| (*unit).to_owned()).collect())
            }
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
                files: RefCell::default(),
                versions: RefCell::new(BTreeMap::from([
                    ("caddy", ("caddy", "2.10.0")),
                    ("bash", ("bash", "5.2-1")),
                    ("php8.4-cli", ("php8.4", "8.4.28-1+deb")),
                    ("php8.4-fpm", ("php8.4", "8.4.28-1+deb")),
                ])),
                running: RefCell::new(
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
                failing: RefCell::default(),
                boot: Cell::new(1_700_000_000),
                sites: Cell::new(3),
                status: RefCell::default(),
                late: RefCell::default(),
                asked: RefCell::default(),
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
        fixture.server.asked.take();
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
            .borrow()
            .get(name)
            .map_or(name, |(source, _)| source);
        self.server.versions.borrow_mut().insert(name, (source, version));
        fs::write(self.dir.path().join("info").join(format!("{name}.list")), "").unwrap();
        self.wrote();
    }

    fn stop(&self, unit: &'static str, failed: bool) {
        self.server.running.borrow_mut().remove(unit);
        if failed {
            self.server.failing.borrow_mut().insert(unit);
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
    fixture.server.asked.take();

    fixture.install("bash", "5.2-2");
    fixture.check();
    let record = fixture.only();
    assert_eq!((record.sites, record.stopped_sites()), (3, 0));
    assert!(record.services.is_empty() && record.automatic && !record.restarted);
    assert_eq!(record.programs.len(), 1);
    assert_eq!(record.programs[0].source, "bash");
    assert_eq!(record.programs[0].from, "5.2-1");
    assert_eq!(record.programs[0].to, "5.2-2");
    assert_eq!(fixture.server.asked.take(), [1, 2, 3], "each site is asked once");
    fixture.check();
    assert_eq!(fixture.records().len(), 1);
}

#[test]
fn a_site_that_stops_is_named_and_one_that_was_down_before_is_not() {
    let fixture = Fixture::new();
    fixture.server.status.borrow_mut().insert(3, 502);
    fixture.check();
    fixture.install("php8.4-cli", "8.4.29-1+deb");
    fixture.server.status.borrow_mut().insert(1, 0);
    // A page that is not there is an answer.
    fixture.server.status.borrow_mut().insert(2, 404);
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
    fixture.server.late.borrow_mut().insert(2, 3);
    fixture.install("bash", "5.3");
    let mut changes = fixture.changes();
    changes.after_update = Duration::from_secs(5);
    changes.check(true).unwrap();
    assert_eq!((fixture.only().sites, fixture.only().stopped), (3, vec![]));
    let asked = fixture.server.asked.take();
    assert_eq!(asked.iter().filter(|id| **id == 1).count(), 1, "{asked:?}");
}

#[test]
fn many_steps_of_one_run_are_one_record() {
    let fixture = Fixture::calm();
    fixture.install("php8.4-cli", "8.4.29-1+deb");
    fixture.server.status.borrow_mut().insert(1, 0);
    fixture.check();
    let first = fixture.only();
    assert_eq!(first.stopped, [1]);

    fixture.install("php8.4-fpm", "8.4.29-1+deb");
    fixture.install("caddy", "2.10.1");
    fixture.server.status.borrow_mut().clear();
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
        fixture.server.running.borrow_mut().insert(unit.to_owned());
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
    fixture.server.boot.set(now - 120);
    fixture.stop("redis-server.service", true);
    fixture.stop("app-1-web.service", true);
    fixture.server.status.borrow_mut().insert(1, 0);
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
    fixture.server.boot.set(now().unwrap() - 60);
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
        fixture.server.status.borrow_mut().insert(2, 0);
        let until = (now().unwrap() + 300).to_string();
        fixture.server.files.borrow_mut().insert(marker.clone(), until);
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
    fixture.server.sites.set(150);
    fixture.check();
    for id in 1..=150 {
        fixture.server.status.borrow_mut().insert(id, 0);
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
    fixture.server.files.borrow_mut().insert(STATE.into(), "{".into());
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
    let mut whole: libc::flock = unsafe { std::mem::zeroed() };
    whole.l_type = libc::F_WRLCK as libc::c_short;
    // Belongs to the open file, so this process sees it as if another one held it.
    assert_eq!(unsafe { libc::fcntl(dpkg.as_raw_fd(), libc::F_OFD_SETLK, &whole) }, 0);

    let work = |daily: bool| {
        let dpkg = dpkg.try_clone().unwrap();
        let _daily = daily.then(|| host::lock(&changes.daily_lock).unwrap());
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let mut free: libc::flock = unsafe { std::mem::zeroed() };
            free.l_type = libc::F_UNLCK as libc::c_short;
            unsafe { libc::fcntl(dpkg.as_raw_fd(), libc::F_OFD_SETLK, &free) }
        });
        let automatic = changes.wait(false).unwrap();
        assert_eq!(done.join().unwrap(), 0);
        automatic
    };
    assert!(work(true), "the daily work began after the hook did");
    assert_eq!(unsafe { libc::fcntl(dpkg.as_raw_fd(), libc::F_OFD_SETLK, &whole) }, 0);
    assert!(!work(false), "somebody else installs");
    assert!(!changes.wait(false).unwrap() && changes.wait(true).unwrap());
}
