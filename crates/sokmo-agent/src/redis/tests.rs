use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sokmo_engine::Runtime;
use sokmo_engine::php::PhpVersion;
use sokmo_engine::redis::RedisReady;
use sokmo_engine::restore::Space;

use super::client::Reply;
use super::*;
use crate::host::Room;
use crate::listen::Hear;

const PACKAGE_UNIT: &str = "valkey-server.service";
const MIB: u64 = 1 << 20;

/// Stands in for apt, dpkg, systemd and every Redis.
struct Server {
    files: RefCell<BTreeMap<String, String>>,
    /// The units as systemd has read them.
    loaded: RefCell<BTreeMap<String, String>>,
    packages: RefCell<BTreeMap<String, &'static str>>,
    masked: Cell<bool>,
    /// The package's own service runs.
    package_runs: Cell<bool>,
    enabled: RefCell<BTreeSet<String>>,
    /// The Redis that run: the limit that each has now.
    live: RefCell<BTreeMap<String, u64>>,
    /// What each holds: with an end, and without.
    holds: Cell<(u64, u64)>,
    /// Keys by name, with their kind and size.
    keys: RefCell<BTreeMap<String, (&'static str, i64)>>,
    memory: Cell<u64>,
    free: Cell<u64>,
    codename: Cell<&'static str>,
    candidate: Cell<&'static str>,
    plan: Cell<&'static str>,
    /// The first call with this text fails, and the agent ends there: nothing after it happens.
    cut: Cell<&'static str>,
    dead: Cell<bool>,
    calls: RefCell<Vec<String>>,
    locks: tempfile::TempDir,
}

impl Server {
    /// Two sites with PHP, 1 and 2.
    fn new() -> Self {
        let server = Self {
            files: RefCell::default(),
            loaded: RefCell::default(),
            packages: RefCell::default(),
            masked: Cell::new(false),
            package_runs: Cell::new(false),
            enabled: RefCell::default(),
            live: RefCell::default(),
            holds: Cell::new((0, MIB)),
            keys: RefCell::default(),
            memory: Cell::new(1963),
            free: Cell::new(20 << 30),
            codename: Cell::new("noble"),
            candidate: Cell::new("7.2.14+dfsg1-0ubuntu0.1"),
            plan: Cell::new(""),
            cut: Cell::new(""),
            dead: Cell::new(false),
            calls: RefCell::default(),
            locks: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(server.locks.path().join("proc")).unwrap();
        server.put("/var/lib/sokmo/role.json", "\"app\"");
        server.put(registry::DIR, "");
        for id in [1, 2] {
            server.add_site(id);
        }
        server.calls.take();
        server
    }

    fn add_site(&self, id: u64) {
        let mut site = crate::tests::spec(id);
        site.runtime = Some(Runtime::Php);
        site.php = Some(PhpVersion::ALL[0]);
        let mut record = Record {
            user: format!("site_{id}"),
            uid: 1233 + u32::try_from(id).unwrap(),
            installed: BTreeMap::new(),
            coming: BTreeMap::new(),
            site,
        };
        let files = registry::render(self, &record.site.target().unwrap()).unwrap();
        record.remember(&files, &record.clone());
        for (path, text) in &record.installed {
            self.put(path, text);
        }
        record.save(self).unwrap();
    }

    fn put(&self, path: &str, text: &str) {
        self.files.borrow_mut().insert(path.into(), text.into());
    }

    fn file(&self, path: &str) -> Option<String> {
        self.files.borrow().get(path).cloned()
    }

    fn target(&self, id: u64) -> SiteTarget {
        crate::tests::spec(id).target().unwrap()
    }

    fn slug(&self, id: u64) -> String {
        self.target(id).slug().to_owned()
    }

    fn set_with(&self, id: u64, limit_mb: u32, space: &mut Option<Space>) -> Result<RedisReady> {
        let owner = crate::tests::spec(id).owner;
        let php = Php::new(self, Duration::ZERO);
        let wanted = Wanted {
            site: id,
            owner: &owner,
            limit_mb,
        };
        set(self, &php, &wanted, space)
    }

    fn set(&self, id: u64, limit_mb: u32) -> Result<RedisReady> {
        self.set_with(id, limit_mb, &mut None)
    }

    fn remove(&self, id: u64) -> (Result<()>, Option<u64>) {
        let mut left = None;
        let owner = crate::tests::spec(id).owner;
        (remove(self, id, &owner, &mut left), left)
    }

    fn status(&self, id: u64) -> RedisStatus {
        status(self, &self.records().unwrap(), id).unwrap()
    }

    fn unit(&self, id: u64) -> String {
        redis::unit(&self.slug(id))
    }

    fn call(&self, call: &str) -> Result<()> {
        ensure!(!self.dead.get(), "the agent is gone");
        self.calls.borrow_mut().push(call.to_owned());
        let cut = self.cut.get();
        if !cut.is_empty() && call.contains(cut) {
            self.dead.set(true);
            bail!("cut off at {call}");
        }
        Ok(())
    }

    fn revive(&self) {
        self.cut.set("");
        self.dead.set(false);
    }

    fn position(&self, text: &str) -> usize {
        let calls = self.calls.borrow();
        let found = calls.iter().position(|call| call.contains(text));
        found.unwrap_or_else(|| panic!("no {text} in {calls:#?}"))
    }

    fn called(&self, text: &str) -> bool {
        self.calls.borrow().iter().any(|call| call.contains(text))
    }

    /// Calls that change something.
    fn changes(&self) -> Vec<String> {
        let reads = [
            "is-active",
            "is-enabled",
            "list-units",
            "getent",
            "/usr/bin/id",
            "dpkg-query",
            "meminfo",
            "--property=",
        ];
        let calls = self.calls.borrow();
        let changes = calls
            .iter()
            .filter(|call| !reads.iter().any(|read| call.contains(read)));
        changes.cloned().collect()
    }

    fn start(&self, unit: &str) -> Result<()> {
        let loaded = self
            .loaded
            .borrow()
            .get(unit)
            .cloned()
            .context("systemd has not read it")?;
        ensure!(
            self.masked.get() && self.packages.borrow().contains_key("valkey-server"),
            "no program"
        );
        let slug = unit.strip_suffix("-redis.service").unwrap();
        assert!(loaded.contains(&format!("/etc/sokmo-redis/{slug}.conf")));
        let config = self.file(&redis::config_path(slug)).context("no settings")?;
        let limit = config.lines().find_map(|line| line.strip_prefix("maxmemory ")).unwrap();
        let limit: u64 = limit.trim_end_matches("mb").parse()?;
        self.put(&redis::data(slug), "");
        self.live.borrow_mut().insert(unit.into(), limit * MIB);
        Ok(())
    }

    fn used(&self, unit: &str) -> u64 {
        let (with_end, without) = self.holds.get();
        let limit = self.live.borrow()[unit];
        (with_end + without).min(limit.max(without))
    }

    fn systemctl(&self, args: &[&str]) -> Result<String> {
        let unit = args.last().copied().unwrap_or_default();
        Ok(match args[0] {
            "is-enabled" if unit == PACKAGE_UNIT => if self.masked.get() { "masked" } else { "enabled" }.into(),
            "is-enabled" => match self.enabled.borrow().contains(unit) {
                true => "enabled\n".into(),
                false => "disabled\n".into(),
            },
            "is-active" if unit == PACKAGE_UNIT => match self.package_runs.get() {
                true => "active\n".into(),
                false => "inactive\n".into(),
            },
            "is-active" if unit.ends_with("-redis.service") => match self.live.borrow().contains_key(unit) {
                true => "active\n".into(),
                false => "failed\n".into(),
            },
            "is-active" => "inactive\n".into(),
            "mask" => {
                self.masked.set(true);
                String::new()
            }
            "show" if args[1] == "--property=NeedDaemonReload" => {
                let same = self.file(&format!("/etc/systemd/system/{unit}")) == self.loaded.borrow().get(unit).cloned();
                if same { "no\n" } else { "yes\n" }.into()
            }
            "daemon-reload" => {
                let files = self.files.borrow();
                let units = files.iter().filter_map(|(path, text)| {
                    let name = path.strip_prefix("/etc/systemd/system/")?;
                    Some((name.to_owned(), text.clone()))
                });
                self.loaded.replace(units.collect());
                String::new()
            }
            "list-units" => match unit.strip_suffix("@*.service") {
                Some(name) => format!(
                    "{name}@1.service loaded active running a worker\n{name}@2.service loaded deactivating stop-sigterm a worker\n"
                ),
                None => bail!("unexpected {unit}"),
            },
            "enable" => {
                self.enabled.borrow_mut().insert(unit.into());
                self.start(unit)?;
                String::new()
            }
            "start" => {
                self.start(unit)?;
                String::new()
            }
            "disable" => {
                self.enabled.borrow_mut().remove(unit);
                self.live.borrow_mut().remove(unit);
                String::new()
            }
            _ => String::new(),
        })
    }

    fn answer(&self, unit: &str, words: &[&str]) -> Result<Reply> {
        let text = |text: String| Ok(Reply::Text(text.into()));
        match words {
            ["PING"] => text("PONG".into()),
            ["INFO"] => text(format!(
                "# Server\r\nredis_version:7.2.4\r\nvalkey_version:7.2.14\r\nused_memory:{}\r\nused_memory_human:1M\r\n\
                 maxmemory:{}\r\n",
                self.used(unit),
                self.live.borrow()[unit]
            )),
            ["INFO", "keyspace"] => text("# Keyspace\r\ndb0:keys=9,expires=0,avg_ttl=0\r\n".into()),
            ["CONFIG", "SET", "maxmemory", limit] => {
                let limit: u64 = limit.trim_end_matches("mb").parse()?;
                self.live.borrow_mut().insert(unit.into(), limit * MIB);
                text("OK".into())
            }
            ["SELECT", "0"] => text("OK".into()),
            ["SCAN", cursor, "MATCH", "*queues:*", "COUNT", _, "TYPE", kind] => {
                // The second look names the first key again.
                let keys = self.keys.borrow();
                let keys: Vec<_> = keys
                    .iter()
                    .filter(|(_, (is, _))| is == kind)
                    .map(|(key, _)| key)
                    .collect();
                let (next, some) = match *cursor {
                    "0" => ("7", &keys[..]),
                    _ => ("0", &keys[..keys.len().min(1)]),
                };
                let some = some.iter().map(|key| Reply::Text(key.as_bytes().into()));
                Ok(Reply::List(vec![Reply::Text(next.into()), Reply::List(some.collect())]))
            }
            ["LLEN" | "ZCARD", key] => Ok(Reply::Number(self.keys.borrow()[*key].1)),
            _ => bail!("unexpected {words:?}"),
        }
    }
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        self.locks.path().into()
    }

    fn proc(&self) -> PathBuf {
        self.locks.path().join("proc")
    }

    fn php_lock(&self) -> PathBuf {
        self.locks.path().join("php.lock")
    }

    fn session_poll_interval(&self) -> Duration {
        Duration::ZERO
    }

    fn check_directory(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn check_home(&self, _: &str, _: u32, _: u32, _: bool) -> Result<()> {
        Ok(())
    }

    fn records(&self) -> Result<Vec<Record>> {
        let files = self.files.borrow();
        let records = files
            .iter()
            .filter(|(path, _)| path.starts_with(registry::DIR) && path.ends_with(".json"));
        records.map(|(_, text)| Record::decode(text, None)).collect()
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        if path == "/usr/lib/os-release" {
            return Ok(Some(format!("VERSION_CODENAME={}\n", self.codename.get())));
        }
        Ok(self.file(path))
    }

    fn names(&self, folder: &str) -> Result<Vec<String>> {
        let files = self.files.borrow();
        let names = files
            .keys()
            .filter_map(|path| path.strip_prefix(folder)?.strip_prefix('/'));
        Ok(names.map(str::to_owned).collect())
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        let verb = if content.is_some() { "write" } else { "remove" };
        self.call(&format!("{verb} {path}"))?;
        match content {
            Some(text) => self.put(path, text),
            None => drop(self.files.borrow_mut().remove(path)),
        }
        Ok(())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        Host::install(self, path, Some(std::str::from_utf8(data)?))
    }

    fn room(&self, _: &str) -> Result<Room> {
        Ok(Room {
            size: 40 << 30,
            free: self.free.get(),
            files: None,
        })
    }

    fn redis(&self, socket: &str, _: u32, commands: &[&[&str]], _: Duration) -> Result<Vec<Reply>> {
        let slug = socket
            .strip_prefix("/run/")
            .and_then(|path| path.strip_suffix("-redis/redis.sock"));
        let unit = redis::unit(slug.unwrap());
        for words in commands.iter().filter(|words| words[0] == "CONFIG") {
            self.call(&format!("redis {}", words.join(" ")))?;
        }
        ensure!(!self.dead.get() && self.live.borrow().contains_key(&unit), "No answer");
        commands.iter().map(|words| self.answer(&unit, words)).collect()
    }

    fn packages(&self, program: &str, args: &[&str], _: Hear) -> Result<(bool, String)> {
        self.call(&format!("{program} {}", args.join(" ")))?;
        if args.contains(&"valkey-server") && !args.contains(&"--download-only") {
            assert!(self.masked.get(), "the package would start its own service");
            for name in ["valkey-server", "valkey-tools"] {
                self.packages.borrow_mut().insert(name.into(), "installed");
            }
        }
        Ok((true, String::new()))
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        self.call(&format!("{program} {}", args.join(" ")))?;
        Ok(match (program, args[0]) {
            (SYSTEMCTL, _) => self.systemctl(args)?,
            ("/usr/bin/getent", "passwd") if args.len() == 2 => {
                let id = args[1].strip_prefix("site_").unwrap();
                let uid = 1233 + id.parse::<u32>()?;
                format!("site_{id}:x:{uid}:{uid}::/home/site_{id}:/usr/sbin/nologin")
            }
            ("/usr/bin/getent", "passwd") => String::new(),
            ("/usr/bin/getent", "group") => {
                format!("site_{}:x:{}:", args[1].parse::<u32>()? - 1233, args[1])
            }
            ("/usr/bin/id", _) => format!("{} sokmo-sites", args[1]),
            ("/usr/bin/cat", "/proc/meminfo") => format!("MemTotal: {} kB\n", self.memory.get() * 1024),
            ("/usr/bin/dpkg-query", _) => {
                let packages = self.packages.borrow();
                let asked = packages.iter().filter(|(name, _)| args.contains(&name.as_str()));
                asked.map(|(name, state)| format!("{name} {state}\n")).collect()
            }
            ("/usr/bin/apt-cache", "policy") => {
                format!(
                    "valkey-server:\n  Installed: (none)\n  Candidate: {}\n",
                    self.candidate.get()
                )
            }
            ("/usr/bin/apt-get", "-s") => self.plan.get().into(),
            ("/usr/bin/rm", _) => {
                let data = args[args.len() - 1];
                assert!(data.starts_with("/var/lib/sokmo-redis/") && !data.ends_with('/'));
                self.files.borrow_mut().remove(data);
                String::new()
            }
            ("/usr/bin/install", _) => {
                self.put(args[args.len() - 1], "");
                String::new()
            }
            ("/usr/bin/systemd-run", _) => String::new(),
            _ => bail!("unexpected {program} {args:?}"),
        })
    }
}

fn problem(result: Result<impl std::fmt::Debug>) -> JobProblem {
    let error = result.unwrap_err();
    *error.downcast_ref().unwrap_or_else(|| panic!("{error:#}"))
}

#[test]
fn a_site_gets_its_redis_and_the_package_never_starts_its_own() {
    let server = Server::new();
    let ready = server.set(1, 64).unwrap();
    assert_eq!((ready.version.as_str(), ready.limit_mb), ("7.2.14", 64));
    assert_eq!(ready.socket, redis::socket(&server.slug(1)));
    // Known before it is there, and masked before it can start.
    assert!(server.position("write /var/lib/sokmo/redis-packages") < server.position("mask valkey-server"));
    assert!(server.position("mask valkey-server") < server.position("valkey-tools --download-only"));
    // The record before the files, the files before the start.
    let unit = server.unit(1);
    assert!(server.position("1.redis") < server.position(&format!("write /etc/systemd/system/{unit}")));
    assert!(server.position("daemon-reload") < server.position("enable --now"));
    assert_eq!(server.file(&registry::redis_path(1)).unwrap(), r#"{"limit_mb":64}"#);

    let status = server.status(1);
    assert!(status.running);
    assert_eq!(status.limit_bytes, Some(64 * MIB));
    assert_eq!((status.used_bytes, status.jobs), (Some(MIB), Some(0)));
    assert_eq!(server.status(2), RedisStatus::default());
}

#[test]
fn the_same_request_again_changes_nothing() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.calls.take();
    assert_eq!(server.set(1, 64).unwrap().limit_mb, 64);
    assert_eq!(server.changes(), [""; 0]);
}

#[test]
fn another_limit_comes_without_a_restart() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.calls.take();
    server.set(1, 128).unwrap();
    // The kernel's limit grows before Redis may use more.
    assert!(server.position("daemon-reload") < server.position("maxmemory 128mb"));
    server.calls.take();
    // The cache goes, and the kernel's limit shrinks after that.
    server.holds.set((100 * MIB, 20 * MIB));
    server.set(1, 32).unwrap();
    assert!(server.position("maxmemory 32mb") < server.position("daemon-reload"));
    assert!(!server.called("restart") && !server.called("--now"));
    let slug = server.slug(1);
    assert!(
        server
            .file(&redis::config_path(&slug))
            .unwrap()
            .contains("maxmemory 32mb")
    );
    assert_eq!(server.status(1).limit_bytes, Some(32 * MIB));
}

#[test]
fn a_limit_below_the_jobs_is_refused_and_the_old_one_stays() {
    let server = Server::new();
    server.set(1, 128).unwrap();
    server.holds.set((0, 90 * MIB));
    assert_eq!(problem(server.set(1, 64)), JobProblem::RedisTooFull);
    assert_eq!(server.status(1).limit_bytes, Some(128 * MIB));
    assert_eq!(server.file(&registry::redis_path(1)).unwrap(), r#"{"limit_mb":128}"#);
    assert!(
        server
            .file(&redis::config_path(&server.slug(1)))
            .unwrap()
            .contains("maxmemory 128mb")
    );
}

#[test]
fn a_foreign_server_stays_as_it_is() {
    let refused = |server: Server| {
        server.calls.take();
        assert_eq!(problem(server.set(1, 64)), JobProblem::ForeignRedis);
        assert_eq!(server.changes(), [""; 0]);
    };
    for package in ["valkey-server", "redis-server", "redis-sentinel"] {
        let server = Server::new();
        server.packages.borrow_mut().insert(package.into(), "installed");
        refused(server);
    }
    let server = Server::new();
    server.package_runs.set(true);
    refused(server);
    // Somebody made a unit or data with this name.
    for path in [redis::unit_path, redis::data] {
        let server = Server::new();
        server.put(&path(&server.slug(1)), "mine");
        refused(server);
    }
    // The commands alone are nobody's server.
    let server = Server::new();
    server.packages.borrow_mut().insert("redis-tools".into(), "installed");
    server.set(1, 64).unwrap();
}

#[test]
fn without_room_nothing_changes() {
    let server = Server::new();
    server.set(1, 128).unwrap();
    server.calls.take();
    assert_eq!(problem(server.set(2, 129)), JobProblem::ServerTooSmall);
    assert_eq!(server.changes(), [""; 0]);
    // What a site has already does not count twice.
    server.set(2, 128).unwrap();
    server.set(2, 64).unwrap();

    let server = Server::new();
    server.memory.set(957);
    assert_eq!(problem(server.set(1, 65)), JobProblem::ServerTooSmall);
    server.free.set(200 * MIB);
    let mut space = None;
    assert_eq!(problem(server.set_with(1, 64, &mut space)), JobProblem::DiskSpace);
    let (needed, free) = (256 * MIB, 200 * MIB);
    assert_eq!(space, Some(Space { needed, free }));
    assert_eq!(server.changes(), [""; 0]);
}

#[test]
fn a_site_that_is_busy_or_another_one_is_left_alone() {
    let server = Server::new();
    let owner = crate::tests::spec(1).owner;
    check(&server, 1, &owner).unwrap();
    assert_eq!(problem(check(&server, 1, "somebody")), JobProblem::SiteChanged);
    assert_eq!(problem(check(&server, 9, &owner)), JobProblem::SiteChanged);
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    server.put(&registry::deploying(1), &soon.to_string());
    assert_eq!(problem(check(&server, 1, &owner)), JobProblem::SiteBusy);
    // It began while the packages came.
    assert_eq!(problem(server.set(1, 64)), JobProblem::SiteBusy);
    assert_eq!(server.file(&registry::redis_path(1)), None);
    assert_eq!(problem(server.remove(1).0), JobProblem::SiteBusy);
    server.put(&registry::removing(2), "timer");
    assert_eq!(problem(server.set(2, 64)), JobProblem::SiteChanged);
    server.put("/var/lib/sokmo/role.json", "\"database\"");
    assert!(check(&server, 1, &owner).is_err());
}

#[test]
fn a_source_without_the_package_says_so() {
    let server = Server::new();
    server.candidate.set("(none)");
    assert_eq!(problem(server.set(1, 64)), JobProblem::PackageSource);
    assert!(!server.called("mask") && server.file(packages::OURS).is_none());
}

#[test]
fn a_job_that_was_cut_off_goes_on_the_next_time() {
    // Everything that a first run changes, one after the other.
    let whole = Server::new();
    whole.set(1, 64).unwrap();
    let steps = whole.changes();
    let end = whole.files.borrow().clone();
    assert!(steps.len() > 12, "{steps:#?}");
    for step in steps {
        let server = Server::new();
        server.cut.set(Box::leak(step.clone().into_boxed_str()));
        let result = server.set(1, 64);
        assert!(result.is_err() || step.contains("php-memory-left"), "{step}");
        server.revive();
        server
            .set(1, 64)
            .unwrap_or_else(|error| panic!("after {step}: {error:#}"));
        share(&server);
        let now = server.files.borrow().clone();
        assert!(now.keys().eq(end.keys()), "{step}");
        for (path, text) in &end {
            assert!(
                now[path] == *text || path.ends_with("redis-packages"),
                "after {step}: {path}"
            );
        }
        assert_eq!(server.status(1).limit_bytes, Some(64 * MIB), "{step}");
    }
}

/// What the timer does every five minutes.
fn share(server: &Server) {
    change::share_left(server).unwrap();
}

#[test]
fn a_redis_with_jobs_stays() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.keys.replace(
        [
            ("shop-queues:default", ("list", 5)),
            ("shop-queues:default:notify", ("list", 5)),
            ("shop-queues:default:delayed", ("zset", 2)),
            ("shop-queues:mail:reserved", ("zset", 1)),
            ("shop-queues:times", ("zset", 40)),
        ]
        .map(|(key, value)| (key.to_owned(), value))
        .into(),
    );
    assert_eq!(server.status(1).jobs, Some(8));
    server.calls.take();
    let (result, left) = server.remove(1);
    assert_eq!((problem(result), left), (JobProblem::RedisInUse, Some(8)));
    assert_eq!(server.changes(), [""; 0]);
    assert!(server.status(1).running);
}

#[test]
fn a_removal_takes_all_of_it_and_can_be_cut_off() {
    let before = {
        let server = Server::new();
        // The packages stay, with the mark that they are ours.
        server.set(2, 16).unwrap();
        server.remove(2).0.unwrap();
        server.files.borrow().clone()
    };
    let whole = Server::new();
    whole.set(1, 64).unwrap();
    whole.calls.take();
    whole.remove(1).0.unwrap();
    assert!(whole.position("write /var/lib/sokmo/sites/1.redis") < whole.position("disable --now"));
    let steps = whole.changes();
    for step in steps {
        let server = Server::new();
        server.set(1, 64).unwrap();
        server.cut.set(Box::leak(step.clone().into_boxed_str()));
        let _ = server.remove(1);
        server.revive();
        server
            .remove(1)
            .0
            .unwrap_or_else(|error| panic!("after {step}: {error:#}"));
        share(&server);
        assert_eq!(*server.files.borrow(), before, "after {step}");
        assert!(
            server.live.borrow().is_empty() && server.enabled.borrow().is_empty(),
            "{step}"
        );
        assert!(server.masked.get());
    }
    // Again: nothing to do.
    whole.calls.take();
    whole.remove(1).0.unwrap();
    assert_eq!(whole.changes(), [""; 0]);
}

#[test]
fn a_new_redis_begins_empty_after_a_removal_that_was_cut_off() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.cut.set("disable --now");
    assert!(server.remove(1).0.is_err());
    server.revive();
    assert_eq!(server.status(1), RedisStatus::default());
    server.calls.take();
    server.set(1, 32).unwrap();
    assert!(server.position("/usr/bin/rm") < server.position("enable --now"));
    assert_eq!(server.status(1).limit_bytes, Some(32 * MIB));
}

#[test]
fn a_redis_that_does_not_start_is_not_removed_unseen() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.live.borrow_mut().clear();
    // It is only down, and comes back for the count.
    server.keys.replace([("queues:default".to_owned(), ("list", 1))].into());
    assert_eq!(server.remove(1).1, Some(1));
    server.live.borrow_mut().clear();
    server.packages.borrow_mut().clear();
    assert_eq!(server.status(1).limit_bytes, Some(64 * MIB));
    assert!(!server.status(1).running);
    assert_eq!(problem(server.remove(1).0), JobProblem::NotStarted);
}

#[test]
fn other_sites_keep_their_files_byte_by_byte() {
    let server = Server::new();
    let of_sites = |server: &Server| -> BTreeMap<String, String> {
        let files = server.files.borrow();
        let ours = |path: &str| path.contains("redis") || path.starts_with("/var/lib/sokmo/");
        let files = files.iter().filter(|(path, _)| !ours(path));
        files.map(|(path, text)| (path.clone(), text.clone())).collect()
    };
    let before = of_sites(&server);
    assert!(before.len() >= 10, "{:#?}", before.keys());
    server.set(1, 64).unwrap();
    // Here there is room for all, so not even the pools of PHP change, and not those of the site itself.
    assert_eq!(of_sites(&server), before);
    server.remove(1).0.unwrap();
    assert_eq!(of_sites(&server), before);
}

#[test]
fn php_gives_room_only_where_there_is_a_redis() {
    let server = Server::new();
    assert_eq!(kept_free(&server).unwrap(), 0);
    server.set(1, 64).unwrap();
    server.set(2, 128).unwrap();
    assert_eq!(kept_free(&server).unwrap(), 2 * 64 + 6 + 2 * 128 + 6);
    // With so little memory left, the processes of these sites start with a visitor.
    let pool = |server: &Server| {
        let files = registry::render(server, &server.records().unwrap()[0].site.target().unwrap()).unwrap();
        files.php.unwrap().pool.contents
    };
    for id in 3..=5 {
        server.add_site(id);
    }
    assert!(pool(&server).contains("pm = ondemand"));
    server.files.borrow_mut().remove(packages::OURS);
    assert!(pool(&server).contains("pm = static"));
}

#[test]
fn an_update_restarts_the_workers_before_their_redis() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.calls.take();
    let unit = server.unit(1);
    assert!(restart(&server, &unit).unwrap());
    let slug = server.slug(1);
    assert_eq!(
        server.changes(),
        [format!(
            "{SYSTEMCTL} --no-block try-restart {slug}-worker@1.service {slug}-worker@2.service {unit}"
        )]
    );
    for other in ["shop-web.service", "mine-redis.service", "-redis.service"] {
        assert!(!restart(&server, other).unwrap(), "{other}");
    }
}

#[test]
fn the_daily_look_is_only_for_our_packages_on_noble() {
    let server = Server::new();
    raise_if_due(&server).unwrap();
    assert!(!server.called("systemd-run"));
    server.set(1, 16).unwrap();
    server.codename.set("resolute");
    raise_if_due(&server).unwrap();
    assert!(!server.called("systemd-run"));
    server.codename.set("noble");
    raise_if_due(&server).unwrap();
    assert!(server.called("systemd-run") && server.called("redis raise"));

    let raise = |plan: &'static str| {
        server.calls.take();
        server.plan.set(plan);
        packages::raise(&server, &Php::new(&server, Duration::ZERO)).unwrap();
        server.called("--only-upgrade valkey-server valkey-tools --download-only")
    };
    assert!(!raise("0 upgraded\n"));
    assert!(!raise("Inst libc6 [1] (2 Ubuntu:24.04/noble-updates [amd64])\n"));
    assert!(raise("Inst valkey-server [1] (2 Ubuntu:24.04/noble-updates [amd64])\n"));
    // Once a day.
    server.calls.take();
    raise_if_due(&server).unwrap();
    assert!(!server.called("systemd-run"));
}
