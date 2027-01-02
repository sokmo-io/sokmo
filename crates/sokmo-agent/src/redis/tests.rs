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

const FIRST_PLAN: &str = "\
    Inst libjemalloc2 (5.3.0-2build1 Ubuntu:24.04/noble [amd64])
Inst valkey-tools (7.2.14 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])
Inst valkey-server (7.2.14 Ubuntu:24.04/noble-updates [amd64])
Conf libjemalloc2 (5.3.0-2build1 Ubuntu:24.04/noble [amd64])
Conf valkey-tools (7.2.14 Ubuntu:24.04/noble-updates [amd64])
Conf valkey-server (7.2.14 Ubuntu:24.04/noble-updates [amd64])
";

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
    /// The same for the first installation.
    first_plan: Cell<&'static str>,
    /// Redis takes no write now.
    paused: Cell<bool>,
    /// After this many calls the app has a job to dispatch, and does it as soon as Redis takes it.
    app: Cell<Option<usize>>,
    /// Redis crashes when it should stop, and systemd starts it again before that.
    crashes: Cell<bool>,
    stop_takes: Cell<Duration>,
    /// Somebody starts Redis as soon as its removal is marked.
    started_by_hand: Cell<bool>,
    /// At this look for the locks somebody starts Redis, the app gets an OK for a job, and Redis is stopped again.
    used_by_hand: Cell<usize>,
    /// Somebody restarts Redis while its removal waits for the locks of all sites.
    restarted_by_hand: Cell<bool>,
    shuts_down: Cell<bool>,
    /// How often a Redis started.
    starts: Cell<u32>,
    /// After a command of Redis with this text, the next question has no answer.
    silent: Cell<&'static str>,
    /// The agent is killed right after a command of Redis with this text.
    killed: Cell<&'static str>,
    /// A call with this text fails, and the agent goes on.
    fails: Cell<&'static str>,
    /// The first call with this text fails, and the agent ends there: nothing after it happens.
    cut: Cell<&'static str>,
    /// The same for the call with this number, from 1.
    cut_at: Cell<usize>,
    dead: Cell<bool>,
    /// Its second look at all names comes too late.
    slow: Cell<bool>,
    /// Its second look at all names has those of the first one too.
    again: Cell<bool>,
    /// All names are other ones at the second look.
    renames: Cell<bool>,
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
            first_plan: Cell::new(FIRST_PLAN),
            paused: Cell::new(false),
            app: Cell::new(None),
            crashes: Cell::new(false),
            stop_takes: Cell::new(Duration::ZERO),
            started_by_hand: Cell::new(false),
            used_by_hand: Cell::new(0),
            restarted_by_hand: Cell::new(false),
            shuts_down: Cell::new(false),
            starts: Cell::new(0),
            silent: Cell::new(""),
            killed: Cell::new(""),
            fails: Cell::new(""),
            cut: Cell::new(""),
            cut_at: Cell::new(0),
            dead: Cell::new(false),
            slow: Cell::new(false),
            again: Cell::new(false),
            renames: Cell::new(false),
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
            asleep: false,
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

    /// A folder with all in it.
    fn forget(&self, folder: &str) {
        let inside = format!("{folder}/");
        let mut files = self.files.borrow_mut();
        files.retain(|path, _| path != folder && !path.starts_with(&inside));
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
        (remove(self, id, &owner, false, &mut left), left)
    }

    /// What the panel asks for by itself, after a removal that was cut off.
    fn go_on_removing(&self, id: u64) -> Result<()> {
        remove(self, id, &crate::tests::spec(id).owner, true, &mut None)
    }

    fn status(&self, id: u64) -> RedisStatus {
        status(self, &self.records().unwrap(), id, None).unwrap()
    }

    fn unit(&self, id: u64) -> String {
        redis::unit(&self.slug(id))
    }

    /// The app goes on whatever happens to the agent.
    fn work(&self) {
        let due = self.app.get().is_some_and(|after| self.calls.borrow().len() >= after);
        if due && !self.paused.get() && !self.live.borrow().is_empty() {
            self.app.set(None);
            self.keys.borrow_mut().insert("queues:late".into(), ("list", 1));
        }
    }

    fn call(&self, call: &str) -> Result<()> {
        self.work();
        ensure!(!self.dead.get(), "the agent is gone");
        self.calls.borrow_mut().push(call.to_owned());
        let fails = self.fails.get();
        ensure!(fails.is_empty() || !call.contains(fails), "no: {call}");
        let cut = self.cut.get();
        if !cut.is_empty() && call.contains(cut) || self.calls.borrow().len() == self.cut_at.get() {
            self.dead.set(true);
            bail!("cut off at {call}");
        }
        Ok(())
    }

    fn revive(&self) {
        self.cut.set("");
        self.cut_at.set(0);
        self.killed.set("");
        self.dead.set(false);
        // It ends by itself.
        self.paused.set(false);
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
        let slug = unit.strip_suffix("-redis.service").unwrap();
        let data = redis::data(slug);
        // systemd makes it, also when the program then fails.
        self.put(&data, "");
        ensure!(
            self.masked.get() && self.packages.borrow().contains_key("valkey-server"),
            "no program"
        );
        assert!(loaded.contains(&format!("/etc/sokmo-redis/{slug}.conf")));
        let config = self.file(&redis::config_path(slug)).context("no settings")?;
        let limit = config.lines().find_map(|line| line.strip_prefix("maxmemory ")).unwrap();
        let limit: u64 = limit.trim_end_matches("mb").parse()?;
        self.put(&format!("{data}/appendonlydir"), "");
        self.live.borrow_mut().insert(unit.into(), limit * MIB);
        self.starts.set(self.starts.get() + 1);
        self.paused.set(false);
        Ok(())
    }

    fn stop(&self, unit: &str) -> Result<()> {
        if self.crashes.take() {
            self.start(unit)?;
            self.work();
        }
        std::thread::sleep(self.stop_takes.get());
        self.live.borrow_mut().remove(unit);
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
            "is-system-running" => if self.shuts_down.get() {
                "stopping\n"
            } else {
                "running\n"
            }
            .into(),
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
            "stop" => {
                self.stop(unit)?;
                String::new()
            }
            "disable" => {
                self.enabled.borrow_mut().remove(unit);
                if args.contains(&"--now") {
                    self.stop(unit)?;
                }
                String::new()
            }
            "show" if args[1] == "--property=ExecMainStartTimestampMonotonic" => format!("{}\n", self.starts.get()),
            _ => String::new(),
        })
    }

    /// Two looks, half of the names each.
    fn names(&self, cursor: &str) -> Result<Reply> {
        let keys = self.keys.borrow();
        let (some, next) = match cursor {
            "0" => (keys.keys().step_by(2), "7"),
            _ if self.slow.get() => bail!("The time is up"),
            _ if self.again.get() => (keys.keys().step_by(1), "0"),
            _ => {
                let mut rest = keys.keys();
                rest.next();
                (rest.step_by(2), "0")
            }
        };
        let other = if self.renames.get() && cursor != "0" { "2" } else { "" };
        let some = some.map(|key| Reply::Text(format!("{key}{other}").into()));
        Ok(Reply::List(vec![Reply::Text(next.into()), Reply::List(some.collect())]))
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
            ["INFO", "keyspace"] => text(format!(
                "# Keyspace\r\ndb0:keys={},expires=0,avg_ttl=0\r\n",
                self.keys.borrow().len()
            )),
            ["CONFIG", "SET", "maxmemory", limit] => {
                let limit: u64 = limit.trim_end_matches("mb").parse()?;
                self.live.borrow_mut().insert(unit.into(), limit * MIB);
                text("OK".into())
            }
            ["SELECT", "0"] => text("OK".into()),
            ["SCAN", cursor, "MATCH", pattern, "COUNT", _, kind @ ..] => {
                // The second look names the first key again.
                let keys = self.keys.borrow();
                let keys = keys.iter().filter(|(key, (is, _))| {
                    let is = if matches!(*is, "wake" | "mixed") { "list" } else { *is };
                    key.contains("queues:")
                        && key.ends_with(pattern.rsplit('*').next().unwrap_or(""))
                        && kind.last().is_none_or(|kind| *kind == is)
                });
                let keys: Vec<_> = keys.map(|(key, _)| key).collect();
                ensure!(keys.iter().map(|key| key.len()).sum::<usize>() < 16 << 20, "too large");
                let (next, some) = match *cursor {
                    "0" => ("7", &keys[..]),
                    _ => ("0", &keys[..keys.len().min(1)]),
                };
                let some = some.iter().map(|key| Reply::Text(key.as_bytes().into()));
                Ok(Reply::List(vec![Reply::Text(next.into()), Reply::List(some.collect())]))
            }
            ["TYPE", key] => text(match self.keys.borrow().get(*key) {
                Some(("wake" | "mixed", _)) => "list".into(),
                Some((kind, _)) => (*kind).into(),
                None => "none".into(),
            }),
            ["LINDEX", key, "0" | "-1"] => text(match self.keys.borrow()[*key].0 {
                "wake" | "mixed" => "1".into(),
                _ => r#"{"job":1}"#.into(),
            }),
            ["LRANGE", key, from, to] => {
                let (kind, size) = self.keys.borrow()[*key];
                let places = from.parse::<i64>()?..=to.parse::<i64>()?.min(size - 1);
                let one = |place| match kind {
                    // The job is right before the last mark.
                    "mixed" if place == size - 2 => r#"{"job":1}"#,
                    _ => "1",
                };
                let some = places.map(|place| Reply::Text(one(place).into()));
                Ok(Reply::List(some.collect()))
            }
            ["SCAN", cursor, "COUNT", _] => self.names(cursor),
            ["CLIENT", "PAUSE", _, "WRITE"] => {
                self.paused.set(true);
                text("OK".into())
            }
            ["CLIENT", "UNPAUSE"] => {
                self.paused.set(false);
                text("OK".into())
            }
            ["LLEN" | "ZCARD", key] => Ok(Reply::Number(self.keys.borrow()[*key].1)),
            _ => bail!("unexpected {words:?}"),
        }
    }
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        let left = self.used_by_hand.get();
        self.used_by_hand.set(left.saturating_sub(1));
        let unit = self.unit(1);
        if left == 1 && self.start(&unit).is_ok() {
            self.keys.borrow_mut().insert("queues:late".into(), ("list", 1));
            self.stop(&unit).unwrap();
        }
        if self.restarted_by_hand.get() && self.live.borrow().contains_key(&unit) {
            self.restarted_by_hand.set(false);
            self.start(&unit).unwrap();
        }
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
        let whole = records.map(|(_, text)| {
            let record = Record::decode(text, None)?;
            let beside = files.get(&registry::horizon_path(record.site.id));
            Ok(record.with_horizon(beside.map(String::as_str)))
        });
        whole.collect()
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
        if content.is_some_and(|text| text.contains("removing")) && self.started_by_hand.take() {
            self.start(&self.unit(1))?;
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
        self.work();
        if self.silent.get() == "now" {
            self.silent.set("");
            bail!("No answer in time");
        }
        let changes = commands.iter().filter(|words| ["CONFIG", "CLIENT"].contains(&words[0]));
        let changes: Vec<_> = changes.map(|words| format!("redis {}", words.join(" "))).collect();
        for change in &changes {
            self.call(change)?;
        }
        ensure!(!self.dead.get() && self.live.borrow().contains_key(&unit), "No answer");
        let answers = commands.iter().map(|words| self.answer(&unit, words)).collect();
        let did = |text: &str| !text.is_empty() && changes.iter().any(|change| change.contains(text));
        if did(self.silent.get()) {
            self.silent.set("now");
        }
        if did(self.killed.get()) {
            self.dead.set(true);
        }
        answers
    }

    fn packages(&self, program: &str, args: &[&str], _: Hear) -> Result<(bool, String)> {
        self.call(&format!("{program} {}", args.join(" ")))?;
        if args.iter().any(|arg| arg.starts_with("valkey-server")) && !args.contains(&"--download-only") {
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
            ("/usr/bin/apt-get", "-s") if args.contains(&"--only-upgrade") => self.plan.get().into(),
            ("/usr/bin/apt-get", "-s") => self.first_plan.get().into(),
            ("/usr/bin/rm" | "/usr/bin/mv", _) => {
                let data = args[args.len() - 1];
                assert!(data.starts_with("/var/lib/sokmo-redis/") && !data.ends_with('/'));
                self.forget(data);
                if program == "/usr/bin/mv" {
                    assert_eq!(args[0], "-T");
                    self.forget(args[args.len() - 2]);
                    self.put(data, "");
                }
                // What was moved away before has nothing of the one that is there now.
                if program == "/usr/bin/mv" || !data.ends_with(".gone") {
                    let mut keys = self.keys.borrow_mut();
                    assert!(!keys.contains_key("queues:late"), "a job with an OK is deleted");
                    keys.clear();
                }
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
    assert!(server.position("mask valkey-server") < server.position("--download-only"));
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
            ("shop-queues:default:notify", ("wake", 5)),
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
    // The cache of the app keeps no Redis.
    server.keys.borrow_mut().insert("shop-cache:menu".into(), ("string", 1));
    server.cut.set("disable --now");
    assert!(server.remove(1).0.is_err());
    server.revive();
    server.set(1, 32).unwrap();
    assert!(server.keys.borrow().is_empty());
    assert_eq!(server.status(1).limit_bytes, Some(32 * MIB));
}

/// Its limit counts until its files are gone, so the panel has to know that something is left.
#[test]
fn a_removal_that_was_cut_off_says_so_until_it_is_over() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    let runs = server.status(1);
    assert!(!runs.removing);
    crate::kept_answers::keep("redis-status", &runs);
    server.cut.set("/usr/bin/rm");
    assert!(server.remove(1).0.is_err());
    server.revive();
    let left = RedisStatus {
        stopped: true,
        limit_bytes: Some(64 * MIB),
        removing: true,
        ..RedisStatus::default()
    };
    assert_eq!(server.status(1), left);
    crate::kept_answers::keep("redis-status.removing", &left);
    assert!(kept_free(&server).unwrap() > 0);
    server.remove(1).0.unwrap();
    assert_eq!(server.status(1), RedisStatus::default());
    assert_eq!(kept_free(&server).unwrap(), 0);
}

/// The panel asked twice, and the second request arrives when the site has a new Redis.
#[test]
fn a_late_request_to_go_on_with_a_removal_leaves_a_new_redis_alone() {
    let server = Server::new();
    let cut_off = || {
        server.set(1, 64).unwrap();
        server.cut.set("/usr/bin/rm");
        assert!(server.remove(1).0.is_err());
        server.revive();
    };
    cut_off();
    server.go_on_removing(1).unwrap();
    assert_eq!(server.status(1), RedisStatus::default());
    server.go_on_removing(1).unwrap();

    server.set(1, 32).unwrap();
    server.calls.take();
    server.go_on_removing(1).unwrap();
    assert_eq!(server.changes(), [""; 0]);
    assert!(server.status(1).running);
    server.remove(1).0.unwrap();

    // Somebody started the old one again since. It serves the app, so its removal is off.
    cut_off();
    server.start(&server.unit(1)).unwrap();
    server.go_on_removing(1).unwrap();
    let status = server.status(1);
    assert!(status.running && !status.removing);
    assert!(server.file(&redis::unit_path(&server.slug(1))).is_some());
    assert_eq!(server.file(&redis::given_up(&server.slug(1))), None);
    // The removal had taken it out of the start of the server.
    assert!(server.enabled.borrow().contains(&server.unit(1)));
}

/// A removal that was cut off after its mark, with the data still there.
fn marked() -> Server {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.cut.set("/usr/bin/mv");
    assert!(server.remove(1).0.is_err());
    server.revive();
    assert!(server.status(1).removing);
    server.calls.take();
    server
}

#[test]
fn a_removal_goes_on_after_a_cut_at_any_step_of_its_second_count() {
    let whole = marked();
    whole.go_on_removing(1).unwrap();
    let steps = whole.calls.take();
    let start = steps.iter().position(|step| step.contains("enable --now")).unwrap();
    let mut stayed = Vec::new();
    for at in 1..=steps.len() {
        let server = marked();
        server.cut_at.set(at);
        let _ = server.go_on_removing(1);
        assert!(server.dead.get(), "{}", steps[at - 1]);
        server.revive();
        server.go_on_removing(1).unwrap();
        if server.status(1) != RedisStatus::default() {
            assert!(server.status(1).running && !server.status(1).removing);
            stayed.push(at - 1);
        }
    }
    // Without its note, it can be a start of somebody else.
    assert_eq!(stayed, [start + 1, start + 2], "{steps:#?}");
}

#[test]
fn a_redis_that_somebody_starts_after_a_cut_count_is_left_alone() {
    let server = marked();
    server.killed.set("CLIENT PAUSE");
    assert!(server.go_on_removing(1).is_err());
    server.revive();
    let unit = server.unit(1);
    server.stop(&unit).unwrap();
    server.start(&unit).unwrap();
    server.calls.take();
    server.go_on_removing(1).unwrap();
    assert!(!server.called("CLIENT PAUSE") && !server.called("systemctl stop"));
    let status = server.status(1);
    assert!(status.running && !status.removing);
}

/// The first look at the jobs is over, and the second one waits for the locks of all sites.
#[test]
fn a_redis_that_somebody_restarts_during_the_second_count_is_left_alone() {
    let server = marked();
    server.restarted_by_hand.set(true);
    assert_eq!(problem(server.go_on_removing(1)), JobProblem::RedisInUse);
    assert!(!server.called("CLIENT PAUSE") && !server.called("systemctl stop"));
    let status = server.status(1);
    assert!(status.running && !status.removing);
}

#[test]
fn a_count_without_an_answer_is_not_tried_for_ever() {
    let server = marked();
    server.silent.set("now");
    assert!(server.go_on_removing(1).is_err());
    assert!(server.status(1).running);
    server.go_on_removing(1).unwrap();
    let status = server.status(1);
    assert!(status.running && !status.removing);
}

#[test]
fn a_start_that_cannot_be_read_calls_nothing_off() {
    let server = marked();
    server.killed.set("CLIENT PAUSE");
    assert!(server.go_on_removing(1).is_err());
    server.revive();
    server.fails.set("--property=ExecMainStartTimestampMonotonic");
    assert!(server.go_on_removing(1).is_err());
    server.fails.set("");
    server.go_on_removing(1).unwrap();
    assert_eq!(server.status(1), RedisStatus::default());
}

#[test]
fn a_job_that_came_after_a_cut_count_keeps_redis() {
    let server = marked();
    server.killed.set("CLIENT PAUSE");
    assert!(server.go_on_removing(1).is_err());
    server.revive();
    server.app.set(Some(0));
    server.work();
    assert_eq!(problem(server.go_on_removing(1)), JobProblem::RedisInUse);
    let status = server.status(1);
    assert_eq!((status.running, status.removing, status.jobs), (true, false, Some(1)));
}

/// Somebody started Redis between two tries, the app wrote a job, and it is down again. No mark tells of that.
#[test]
fn a_removal_that_goes_on_counts_what_came_since() {
    let cut_off = || {
        let server = Server::new();
        server.set(1, 64).unwrap();
        server.cut.set("/usr/bin/mv");
        assert!(server.remove(1).0.is_err());
        server.revive();
        server.start(&server.unit(1)).unwrap();
        server.keys.borrow_mut().insert("queues:late".into(), ("list", 1));
        server.stop(&server.unit(1)).unwrap();
        server
    };
    let serves = |server: &Server| {
        let status = server.status(1);
        assert_eq!((status.running, status.removing, status.jobs), (true, false, Some(1)));
        assert!(server.enabled.borrow().contains(&server.unit(1)));
    };
    let server = cut_off();
    assert_eq!(problem(server.go_on_removing(1)), JobProblem::RedisInUse);
    serves(&server);
    let server = cut_off();
    let (result, left) = server.remove(1);
    assert_eq!((problem(result), left), (JobProblem::RedisInUse, Some(1)));
    serves(&server);
    // A new one takes it over.
    let server = cut_off();
    server.set(1, 128).unwrap();
    serves(&server);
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
    let status = server.status(1);
    assert_eq!(status.limit_bytes, Some(64 * MIB));
    assert_eq!((status.running, status.stopped), (false, true));
    assert_eq!(problem(server.remove(1).0), JobProblem::NotStarted);
}

/// It can only be busy for longer than the agent waits.
#[test]
fn a_redis_that_does_not_answer_is_not_called_stopped() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.silent.set("now");
    let status = server.status(1);
    assert_eq!((status.running, status.stopped), (false, false));
    let status = server.status(1);
    assert_eq!((status.running, status.stopped), (true, false));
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
        server.called("--only-upgrade valkey-server") && server.called("--download-only")
    };
    assert!(!raise("0 upgraded\n"));
    assert!(!raise("Inst libc6 [1] (2 Ubuntu:24.04/noble-updates [amd64])\n"));
    assert!(raise("Inst valkey-server [1] (2 Ubuntu:24.04/noble-updates [amd64])\n"));
    // Somebody's package that is half installed. apt would finish it too.
    assert!(!raise(
        "Inst valkey-server [1] (2 Ubuntu:24.04/noble-updates [amd64])\nConf valkey-server (2 Ubuntu:24.04/noble-updates [amd64])\nConf shop-tools (1.0 [amd64])\n"
    ));
    // Once a day.
    server.calls.take();
    raise_if_due(&server).unwrap();
    assert!(!server.called("systemd-run"));
}

#[test]
fn a_queue_may_have_any_name() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    let count = |keys: &[(&str, &'static str, i64)]| {
        let keys = keys.iter().map(|(key, kind, size)| ((*key).to_owned(), (*kind, *size)));
        server.keys.replace(keys.collect());
        server.status(1).jobs
    };
    // The queue `notify` and its list that wakes the workers.
    let both = [
        ("shop-queues:notify", "list", 5),
        ("shop-queues:notify:notify", "wake", 5),
    ];
    assert_eq!(count(&both), Some(5));
    assert_eq!(server.remove(1).1, Some(5));
    // Sokmo runs no worker for a queue with a colon. An app can still have one.
    assert_eq!(count(&[("queues:mail:notify", "list", 3)]), Some(3));
    assert_eq!(count(&[("queues:mail:notify", "wake", 3)]), Some(0));
    // The prefix of the app looks like a queue, or a queue like the prefix.
    assert_eq!(count(&[("queues:queues:notify", "list", 2)]), Some(2));
    assert_eq!(count(&[("queues:queues:notify", "wake", 2)]), Some(0));
}

/// Another site can hold the locks for long, and Redis can be used and stopped again meanwhile.
#[test]
fn a_job_that_comes_while_a_removal_waits_for_the_locks_stays() {
    for cut in ["", "/usr/bin/mv", "/usr/bin/rm"] {
        let mut kept = 0;
        for wait in 1..12 {
            let server = Server::new();
            server.set(1, 64).unwrap();
            if !cut.is_empty() {
                server.cut.set(cut);
                assert!(server.remove(1).0.is_err());
                server.revive();
            }
            server.used_by_hand.set(wait);
            // The move of the data panics when it has the job.
            let _ = server.remove(1);
            if server.keys.borrow().contains_key("queues:late") {
                kept += 1;
                assert_eq!(problem(server.remove(1).0), JobProblem::RedisInUse, "{cut} {wait}");
                assert!(server.status(1).running, "{cut} {wait}");
            }
        }
        assert!(kept >= 4, "{cut} {kept}");
    }
}

#[test]
fn a_job_with_an_ok_is_never_deleted() {
    let ready = || {
        let server = Server::new();
        server.set(1, 64).unwrap();
        server.calls.take();
        server
    };
    let whole = ready();
    whole.remove(1).0.unwrap();
    let steps = whole.changes();
    let calls = whole.calls.borrow().len();
    let (mut kept, mut gone) = (0, 0);
    // The app dispatches at any moment, and the agent is killed at any other, or not at all.
    for step in steps.iter().map(String::as_str).chain([""]) {
        for after in 0..=calls {
            let server = ready();
            server.app.set(Some(after));
            server.cut.set(Box::leak(step.to_owned().into_boxed_str()));
            let _ = server.remove(1);
            server.revive();
            server.work();
            // Removing the data panics when it has the job.
            match server.remove(1).0 {
                Ok(()) => gone += 1,
                Err(error) => {
                    assert_eq!(problem(Err::<(), _>(error)), JobProblem::RedisInUse, "{step} {after}");
                    assert!(server.status(1).running && !server.paused.get(), "{step} {after}");
                    assert!(server.enabled.borrow().contains(&server.unit(1)), "{step} {after}");
                    kept += 1;
                }
            }
        }
    }
    assert!(kept > 20 && gone > 20, "{kept} {gone}");
}

#[test]
fn a_redis_that_came_back_before_its_stop_is_counted_again() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.crashes.set(true);
    server.calls.take();
    // Nobody pauses the new one, so the app gets its OK there.
    server.app.set(Some(0));
    server.paused.set(true);
    assert!(server.remove(1).0.is_err());
    assert!(server.status(1).running);
    let (result, left) = server.remove(1);
    assert_eq!((problem(result), left), (JobProblem::RedisInUse, Some(1)));
}

#[test]
fn a_redis_that_somebody_started_again_is_counted_again() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.cut.set("/usr/bin/rm");
    assert!(server.remove(1).0.is_err());
    server.revive();
    server.start(&server.unit(1)).unwrap();
    server.app.set(Some(0));
    assert_eq!(server.remove(1).1, Some(1));
    assert_eq!(server.status(1).jobs, Some(1));
    // Stopped by hand it still has the job, and the mark of before says nothing about that.
    server.live.borrow_mut().clear();
    let (result, left) = server.remove(1);
    assert_eq!((problem(result), left), (JobProblem::RedisInUse, Some(1)));
    // Another limit keeps it too.
    server.set(1, 128).unwrap();
    assert_eq!(server.status(1).jobs, Some(1));
}

#[test]
fn a_redis_that_somebody_starts_after_the_count_stays() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.started_by_hand.set(true);
    assert_eq!(problem(server.remove(1).0), JobProblem::RedisInUse);
    assert!(server.file(&redis::data(&server.slug(1))).is_some());
    assert!(server.status(1).running);
    server.remove(1).0.unwrap();
    assert_eq!(server.file(&redis::data(&server.slug(1))), None);
}

#[test]
fn a_shrink_that_fails_gives_the_old_limit_back() {
    let old = |server: &Server| {
        assert_eq!(server.live.borrow()[&server.unit(1)], 128 * MIB);
        assert_eq!(server.file(&registry::redis_path(1)).unwrap(), r#"{"limit_mb":128}"#);
        let slug = server.slug(1);
        assert!(
            server
                .file(&redis::config_path(&slug))
                .unwrap()
                .contains("maxmemory 128mb")
        );
        assert!(
            server
                .file(&redis::unit_path(&slug))
                .unwrap()
                .contains("MemoryMax=288M")
        );
    };
    let server = Server::new();
    server.set(1, 128).unwrap();
    server.silent.set("maxmemory 64mb");
    assert!(server.set(1, 64).is_err());
    server.silent.set("");
    old(&server);
    // The files, and what systemd reads.
    for fails in ["write /etc/systemd/system/", "daemon-reload"] {
        server.fails.set(fails);
        assert!(server.set(1, 64).is_err());
        server.fails.set("");
        old(&server);
    }
}

#[test]
fn the_record_says_the_larger_limit_until_the_files_have_the_smaller() {
    let server = Server::new();
    server.set(1, 128).unwrap();
    server.calls.take();
    server.set(1, 64).unwrap();
    assert!(server.position("daemon-reload") < server.position("write /var/lib/sokmo/sites/1.redis"));
    server.calls.take();
    server.set(1, 128).unwrap();
    assert!(server.position("write /var/lib/sokmo/sites/1.redis") < server.position("write /etc/sokmo-redis"));
}

#[test]
fn the_first_packages_come_from_ubuntu_alone() {
    for (from, to) in [
        (
            "valkey-server (7.2.14 Ubuntu:24.04/noble-updates",
            "valkey-server (9.1 Somebody:24.04/noble",
        ),
        (
            "(7.2.14 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security",
            "(7.2.14 Ubuntu:24.04/noble-updates, Somebody:noble",
        ),
        ("(5.3.0-2build1 Ubuntu:24.04/noble", "(5.3.1 Somebody:24.04/noble"),
        ("Conf libjemalloc2", "Remv shop-tools"),
    ] {
        let server = Server::new();
        let plan = FIRST_PLAN.replacen(from, to, 1);
        assert_ne!(plan, FIRST_PLAN);
        server.first_plan.set(Box::leak(plan.into_boxed_str()));
        assert_eq!(problem(server.set(1, 64)), JobProblem::PackageSource, "{to}");
        assert!(!server.called("mask") && !server.called("--download-only"));
        assert_eq!(server.file(packages::OURS), None);
    }
}

#[test]
fn no_site_can_have_the_unit_of_the_daily_look() {
    let server = Server::new();
    server.set(1, 16).unwrap();
    server.calls.take();
    raise_if_due(&server).unwrap();
    let calls = server.calls.borrow();
    let units = calls
        .iter()
        .filter_map(|call| call.split(' ').find_map(|word| word.strip_prefix("--unit=")));
    let units: Vec<_> = units.collect();
    let [unit] = units[..] else { panic!("{units:?}") };
    let unit = format!("{}.service", unit.trim_end_matches(".service"));
    for end in [
        "-web.service",
        "-scheduler.service",
        "-hold.service",
        "-artisan.service",
        "_trial.service",
    ] {
        assert!(!unit.ends_with(end));
    }
    assert_eq!(site_of(&unit), None);
    // It comes and goes, so nobody hears that it stopped.
    assert!(crate::updates::is_unnamed(&unit));
}

#[test]
fn a_redis_that_never_was_there_can_be_removed() {
    for cut in ["write /etc/sokmo-redis", "write /etc/systemd/system/"] {
        let server = Server::new();
        server.cut.set(cut);
        assert!(server.set(1, 64).is_err());
        server.revive();
        assert!(server.file(&registry::redis_path(1)).is_some());
        // Its removal can be cut off too, and that is no setup to finish.
        server.cut.set("/usr/bin/rm");
        assert!(server.remove(1).0.is_err());
        server.revive();
        assert!(server.status(1).removing, "{cut}");
        server.go_on_removing(1).unwrap();
        assert_eq!(server.file(&registry::redis_path(1)), None);
        assert_eq!(server.file(&redis::config_path(&server.slug(1))), None);
        assert_eq!(kept_free(&server).unwrap(), 0);
    }
    // Data that nobody can count stays.
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.live.borrow_mut().clear();
    server.files.borrow_mut().remove(&redis::unit_path(&server.slug(1)));
    server.loaded.borrow_mut().clear();
    assert_eq!(problem(server.remove(1).0), JobProblem::NotStarted);
    assert!(server.file(&redis::data(&server.slug(1))).is_some());
}

#[test]
fn a_start_without_the_settings_does_not_keep_a_removal_from_its_end() {
    let cut_off = || {
        let server = Server::new();
        server.set(1, 64).unwrap();
        // The settings are gone by then, and the data too.
        server.cut.set("remove /etc/systemd/system/");
        assert!(server.remove(1).0.is_err());
        server.revive();
        assert!(server.start(&server.unit(1)).is_err());
        assert!(server.file(&redis::data(&server.slug(1))).is_some());
        server
    };
    let server = cut_off();
    server.go_on_removing(1).unwrap();
    assert_eq!(server.file(&redis::data(&server.slug(1))), None);
    assert_eq!(server.file(&redis::unit_path(&server.slug(1))), None);
    assert_eq!(server.file(&registry::redis_path(1)), None);
    let server = cut_off();
    server.set(1, 128).unwrap();
    assert!(server.status(1).running);
}

#[test]
fn a_unit_without_its_file_stops_before_the_data_goes() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    // systemd still knows the unit then, and can start it again and again.
    server.cut.set("daemon-reload");
    assert!(server.remove(1).0.is_err());
    server.revive();
    assert_eq!(server.file(&redis::unit_path(&server.slug(1))), None);
    server.put(&redis::data(&server.slug(1)), "");
    server.calls.borrow_mut().clear();
    server.go_on_removing(1).unwrap();
    assert!(server.position(&format!("{SYSTEMCTL} stop {}", server.unit(1))) < server.position("/usr/bin/mv"));
    assert_eq!(server.file(&redis::data(&server.slug(1))), None);
}

#[test]
fn a_redis_that_starts_in_an_empty_folder_is_counted_first() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.cut.set("remove /etc/sokmo-redis/");
    assert!(server.remove(1).0.is_err());
    server.revive();
    let (unit, data) = (server.unit(1), redis::data(&server.slug(1)));
    assert!(server.file(&redis::config_path(&server.slug(1))).is_some());
    // Somebody starts it. systemd has made the folder, and Redis takes its first job when it is up.
    assert!(!server.live.borrow().contains_key(&unit));
    server.put(&data, "");
    server.keys.borrow_mut().insert("queues:late".into(), ("list", 1));
    assert_eq!(problem(server.go_on_removing(1)), JobProblem::RedisInUse);
    assert!(server.file(&data).is_some());
    assert!(server.status(1).running);
}

/// What systemd starts after a job that was killed.
#[test]
fn after_a_kill_redis_serves_as_before() {
    let server = Server::new();
    server.set(1, 128).unwrap();
    server.set(2, 16).unwrap();
    let unit = server.unit(1);
    let limit = || server.live.borrow()[&unit];

    server.killed.set("maxmemory 64mb");
    assert!(server.set(1, 64).is_err());
    assert_eq!(limit(), 64 * MIB);
    server.revive();
    settle(&server).unwrap();
    assert_eq!(limit(), 128 * MIB);

    // The files are smaller, and the record is not.
    server.cut.set("write /var/lib/sokmo/sites/1.redis");
    assert!(server.set(1, 64).is_err());
    server.revive();
    settle(&server).unwrap();
    assert_eq!(limit(), 128 * MIB);
    let config = server.file(&redis::config_path(&server.slug(1))).unwrap();
    assert!(config.contains("maxmemory 128mb"));

    // Without that, the next request does it.
    server.killed.set("maxmemory 64mb");
    assert!(server.set(1, 64).is_err());
    server.revive();
    server.set(1, 128).unwrap();
    assert_eq!(limit(), 128 * MIB);

    server.killed.set("CLIENT PAUSE");
    assert!(server.remove(1).0.is_err());
    server.revive();
    server.paused.set(true);
    settle(&server).unwrap();
    assert!(!server.paused.get());

    server.cut.set("systemctl disable");
    assert!(server.remove(1).0.is_err());
    server.revive();
    // Nothing starts while the server stops.
    server.shuts_down.set(true);
    settle(&server).unwrap();
    assert!(!server.status(1).running);
    server.shuts_down.set(false);
    settle(&server).unwrap();
    assert!(server.status(1).running);

    // One that is given up stays down.
    server.cut.set("/usr/bin/rm");
    assert!(server.remove(1).0.is_err());
    server.revive();
    settle(&server).unwrap();
    assert!(!server.live.borrow().contains_key(&unit));
}

#[test]
fn a_stop_that_outlasts_the_pause_deletes_nothing() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    server.stop_takes.set(Duration::from_millis(60));
    let owner = crate::tests::spec(1).owner;
    let result = remove::remove_within(&server, 1, &owner, false, &mut None, Duration::from_millis(50));
    assert_eq!(problem(result), JobProblem::NotStarted);
    assert!(server.status(1).running && server.enabled.borrow().contains(&server.unit(1)));
    assert_eq!(server.file(&registry::redis_path(1)).unwrap(), r#"{"limit_mb":64}"#);
}

mod status;

#[test]
fn damaged_neighbour_does_not_block_redis() {
    let server = Server::new();
    server.add_site(3);
    server.put(&registry::path(2), "{");
    for id in [1, 3] {
        check(&server, id, &crate::tests::spec(id).owner).unwrap();
        server.set(id, 64).unwrap();
        server.remove(id).0.unwrap();
    }
    let error = check(&server, 2, "owner-2").unwrap_err();
    assert!(error.to_string().contains(&registry::path(2)), "{error}");
    assert_eq!(server.file(&registry::path(2)).as_deref(), Some("{"));
}
