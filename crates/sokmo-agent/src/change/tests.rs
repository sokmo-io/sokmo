use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;

use anyhow::bail;
use sokmo_engine::Runtime;
use sokmo_engine::php::more::PhpMore;

use super::*;
use crate::registry::Access;

mod extensions;
mod trial;

const OLD: PhpVersion = PhpVersion::V8_4;
const NEW: PhpVersion = PhpVersion::V8_5;
const JOB: &str = "sokmo-job-x.service";
const POOL: &str = "/etc/systemd/system/app-1-web.conf";
const FRONT: &str = "/etc/caddy/sites/app-1.caddy";

/// A server with one PHP site. A unit runs what its file said at the last `daemon-reload`.
struct Server {
    files: RefCell<BTreeMap<String, String>>,
    loaded: RefCell<BTreeMap<String, String>>,
    web: Cell<Option<PhpVersion>>,
    workers: Cell<Option<PhpVersion>>,
    trial: Cell<Option<PhpVersion>>,
    /// What the health page answers on the old and the new version, live. 0: PHP-FPM does not start.
    live: Cell<[u16; 2]>,
    /// The same for the new version in the trial.
    tried: Cell<u16>,
    /// What the trial answers before `tried`.
    first: RefCell<Vec<u16>>,
    /// `/proc/meminfo`, and what the sites may use and use.
    memory: RefCell<String>,
    /// What the kernel counts for the trial, and what systemd writes into the journal about it.
    trial_events: RefCell<String>,
    /// The starts of the trial with a kill in the journal. This one is `INVOCATION`.
    kills: RefCell<Vec<&'static str>>,
    /// A unit with the name of the trial that is not one of ours.
    foreign: Cell<bool>,
    /// What the live site answers with chosen settings, on any version.
    chosen: Cell<u16>,
    /// The pool that the live PHP-FPM read, and the file that the web server read.
    pool: RefCell<String>,
    front: RefCell<String>,
    front_loads: Cell<bool>,
    workers_start: Cell<bool>,
    /// The errors of the release check.
    check: Cell<&'static str>,
    /// The extensions that the live release asks for. The check names those that its PHP does not load.
    release_needs: Cell<&'static [&'static str]>,
    current: Cell<&'static str>,
    task: Cell<&'static str>,
    codename: Cell<&'static str>,
    calls: RefCell<Vec<String>>,
    /// The process is killed at this call. From then on nothing it does has an effect.
    kill_at: Cell<usize>,
    count: Cell<usize>,
    /// The folders of links, and what the web pages and the workers read at their last start.
    links: RefCell<BTreeMap<String, BTreeMap<String, String>>>,
    web_reads: RefCell<Option<String>>,
    workers_read: RefCell<String>,
    /// Extensions with links that the program with this name does not load.
    broken: Cell<(&'static str, &'static str)>,
    /// PHP ends at its start with this one.
    crashes: Cell<&'static str>,
    /// PHP names its modules and ends with this code.
    exit_code: Cell<i32>,
    /// No file can be written in /run.
    run_is_full: Cell<bool>,
    /// The page answers 500 without this one. The live PHP has what it loaded at its last start.
    page_needs: Cell<&'static str>,
    web_has: RefCell<String>,
    /// On for every site.
    everywhere: Cell<&'static [&'static str]>,
    /// A site can be removed while the records are read without the lock.
    guarded: Cell<bool>,
    dir: tempfile::TempDir,
}

impl Server {
    fn new() -> Self {
        let server = Self {
            files: RefCell::default(),
            loaded: RefCell::default(),
            web: Cell::new(Some(OLD)),
            workers: Cell::new(Some(OLD)),
            trial: Cell::new(None),
            live: Cell::new([200, 200]),
            tried: Cell::new(200),
            first: RefCell::default(),
            trial_events: RefCell::default(),
            kills: RefCell::default(),
            foreign: Cell::new(false),
            memory: RefCell::new("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".into()),
            chosen: Cell::new(200),
            pool: RefCell::default(),
            front: RefCell::default(),
            front_loads: Cell::new(true),
            workers_start: Cell::new(true),
            check: Cell::new(""),
            release_needs: Cell::new(&[]),
            current: Cell::new("releases/1111111aaaaaaa-7\n"),
            task: Cell::new("inactive"),
            codename: Cell::new("noble"),
            calls: RefCell::default(),
            kill_at: Cell::new(usize::MAX),
            count: Cell::new(0),
            links: RefCell::default(),
            web_reads: RefCell::default(),
            workers_read: RefCell::default(),
            broken: Cell::new(("", "")),
            crashes: Cell::new(""),
            exit_code: Cell::new(0),
            run_is_full: Cell::new(false),
            page_needs: Cell::new(""),
            web_has: RefCell::default(),
            everywhere: Cell::new(&[]),
            guarded: Cell::new(false),
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir(server.dir.path().join("proc")).unwrap();
        let mut site = crate::tests::spec(1);
        site.runtime = Some(Runtime::Php);
        site.php = Some(OLD);
        let mut record = Record {
            user: "site_1".into(),
            uid: 1234,
            installed: BTreeMap::new(),
            coming: BTreeMap::new(),
            asleep: false,
            site,
        };
        let mut files = registry::render(&server, &record.site.target().unwrap()).unwrap();
        // As an earlier agent wrote it. Going back must bring exactly this.
        files.web.contents.push_str("# Earlier agent\n");
        record.remember(&files, &record.clone());
        for (path, text) in &record.installed {
            server.set(path, text);
        }
        server.set(registry::DIR, "");
        server.set(php::SETFACL, "");
        record.save(&server).unwrap();
        server.loaded.replace(server.files.borrow().clone());
        server.pool.replace(server.file(POOL));
        server.front.replace(server.file(FRONT));
        server.forget_calls();
        server
    }

    fn set(&self, path: &str, text: &str) {
        self.files.borrow_mut().insert(path.into(), text.into());
    }

    fn file(&self, path: &str) -> String {
        self.files.borrow()[path].clone()
    }

    fn forget_calls(&self) {
        self.calls.borrow_mut().clear();
        self.count.set(0);
    }

    fn record(&self) -> Record {
        self.records().unwrap().remove(0)
    }

    fn revive(&self) {
        self.kill_at.set(usize::MAX);
    }

    fn step(&self, call: String) -> Result<()> {
        let count = self.count.get() + 1;
        self.count.set(count);
        ensure!(count < self.kill_at.get(), "killed");
        self.calls.borrow_mut().push(call);
        Ok(())
    }

    fn change(&self) -> Change<'_, Self> {
        Change {
            host: self,
            job: JOB.into(),
            pause: Duration::ZERO,
            patience: Duration::ZERO,
        }
    }

    /// What it reported, and why it failed.
    fn run(&self) -> (Vec<Told>, Option<JobProblem>) {
        self.run_to(&wanted())
    }

    fn run_to(&self, wanted: &Wanted) -> (Vec<Told>, Option<JobProblem>) {
        let mut told = Vec::new();
        let result = self.change().run(wanted, &mut |what| {
            told.push(what);
            Ok(())
        });
        let problem = result.err().map(|error| match error.downcast::<JobProblem>() {
            Ok(problem) => problem,
            Err(error) => panic!("no fixed reason: {error:#}"),
        });
        (told, problem)
    }

    fn called(&self, text: &str) -> usize {
        self.calls.borrow().iter().filter(|call| call.contains(text)).count()
    }

    /// Files, processes and record agree on one version, and nothing of a change is left.
    fn whole(&self, version: PhpVersion) {
        let record = self.record();
        assert_eq!(record.site.php, Some(version));
        for (path, text) in &record.installed {
            assert_eq!(self.files.borrow().get(path), Some(text), "{path}");
            assert!(
                path == FRONT || self.loaded.borrow().get(path) == Some(text),
                "loaded {path}"
            );
        }
        assert_eq!((self.web.get(), self.workers.get()), (Some(version), Some(version)));
        let folder = record.site.target().unwrap().php_ini_folder();
        assert_eq!(*self.web_reads.borrow(), folder);
        let memory = record.site.php_settings.job_memory;
        assert_eq!(
            *self.workers_read.borrow(),
            jobs::environment(folder.as_deref(), memory)
        );
        assert!(memory.is_none() || self.file(jobs::FILE) == jobs::INI);
        let loads = !record
            .site
            .php_extensions
            .without(record.site.php_extensions_held)
            .is_empty();
        let links = folder.map(|folder| self.links.borrow().contains_key(&folder));
        assert!(links.is_none_or(|links| links == loads));
        assert_eq!(*self.pool.borrow(), self.file(POOL));
        assert_eq!(*self.front.borrow(), self.file(FRONT));
        assert_eq!(self.trial.get(), None);
        let left: Vec<_> = self
            .files
            .borrow()
            .keys()
            .filter(|path| path.contains("trial") || path.ends_with(".changing"))
            .cloned()
            .collect();
        assert!(left.is_empty(), "{left:?}");
        crate::registered(self, &[record], 1).unwrap();
    }

    /// The live site was never touched.
    fn untouched(&self) {
        self.whole(OLD);
        assert_eq!(self.called("write /etc/"), 0);
        assert_eq!(self.called("daemon-reload") + self.called(" restart "), 0);
    }
}

const INVOCATION: &str = "22222222222222222222222222222222";
/// For `tried`: PHP-FPM says that it is ready, and is gone before the first question.
const ENDS_AT_ONCE: u16 = 2;

fn wanted() -> Wanted<'static> {
    Wanted {
        site: 1,
        owner: "owner-1",
        version: NEW,
        settings: None,
        extensions: None,
        again: PhpExtensions::none(),
        health_path: "/up",
    }
}

const CHOSEN: PhpSettings = PhpSettings {
    memory: Some(256),
    upload: Some(200),
    processes: Some(12),
    start: None,
    seconds: None,
    fields: None,
    max_memory: Some(512),
    job_memory: None,
    block_commands: true,
    more: PhpMore::empty(),
};

/// The same version with other settings.
fn chosen() -> Wanted<'static> {
    Wanted {
        version: OLD,
        settings: Some(CHOSEN),
        ..wanted()
    }
}

fn steps(told: &[Told]) -> Vec<JobStep> {
    told.iter()
        .filter_map(|what| match what {
            Told::Step(step) => Some(*step),
            _ => None,
        })
        .collect()
}

fn health(told: &[Told]) -> Option<Option<u16>> {
    told.iter().find_map(|what| match what {
        Told::Health(answer) => Some(*answer),
        _ => None,
    })
}

/// The version in the first `php-fpm8.x` or `php8.x` of a unit.
fn runs(unit: &str) -> Option<PhpVersion> {
    let command = unit.lines().find_map(|line| line.strip_prefix("ExecStart="))?;
    PhpVersion::ALL
        .into_iter()
        .find(|version| command.split(' ').next().unwrap().ends_with(version.as_str()))
}

/// The same version with another limit for background work.
fn background(megabytes: Option<u16>) -> Wanted<'static> {
    Wanted {
        version: OLD,
        settings: Some(PhpSettings {
            job_memory: megabytes,
            ..PhpSettings::default()
        }),
        ..wanted()
    }
}

/// The folder of extensions that a unit names.
fn reads(unit: &str) -> Option<String> {
    let line = unit
        .lines()
        .find_map(|line| line.strip_prefix("Environment=PHP_INI_SCAN_DIR=:"))?;
    Some(line.to_owned())
}

impl Server {
    /// What `php -m` says when it reads this folder too.
    fn start_trial(&self, args: &[&str]) -> (bool, String) {
        if self
            .files
            .borrow()
            .contains_key("/etc/systemd/system/app-1_trial.service")
        {
            let error = "Failed to start transient service unit: Unit app-1_trial.service was already loaded";
            return (false, error.into());
        }
        assert!(self.files.borrow().contains_key(*args.last().unwrap()));
        // With --quiet it says nothing about a program that fails.
        if self.tried.get() == 0 {
            return (false, String::new());
        }
        if self.tried.get() == ENDS_AT_ONCE {
            return (true, String::new());
        }
        self.trial.set(
            PhpVersion::ALL
                .into_iter()
                .find(|version| args.contains(&&*format!("/usr/sbin/php-fpm{version}"))),
        );
        (true, String::new())
    }

    fn modules(&self, program: &str, folder: Option<&str>) -> String {
        let links = self.links.borrow();
        // A folder without any link is gone.
        let own = folder
            .and_then(|folder| links.get(folder))
            .into_iter()
            .flat_map(|links| links.values());
        let own = own.map(|ini| ini.rsplit('/').next().unwrap().trim_end_matches(".ini"));
        let (bad_program, bad) = self.broken.get();
        let own: Vec<_> = own.collect();
        if own.contains(&self.crashes.get()) {
            return String::new();
        }
        own.into_iter()
            .chain(self.everywhere.get().iter().copied())
            .filter(|module| *module != bad || !program.contains(bad_program))
            .fold("[PHP Modules]\nCore\n".into(), |all, module| {
                all + &module.to_uppercase() + "\n"
            })
    }
}

impl Host for Server {
    fn names(&self, folder: &str) -> Result<Vec<String>> {
        if folder.ends_with("/conf.d") {
            return Ok(self
                .everywhere
                .get()
                .iter()
                .map(|name| format!("20-{name}.ini"))
                .collect());
        }
        let start = format!("{folder}/");
        let links = self.links.borrow();
        let below = links.keys().filter_map(|path| path.strip_prefix(&start));
        let mut names: Vec<_> = below.map(|rest| rest.split('/').next().unwrap().to_owned()).collect();
        names.dedup();
        Ok(names)
    }
    fn link(&self, folder: &str, links: &BTreeMap<String, String>) -> Result<()> {
        if self.links.borrow().get(folder) == Some(links) {
            return Ok(());
        }
        self.step(format!("link {folder}"))?;
        let mut all = self.links.borrow_mut();
        match links.is_empty() {
            true => all.remove(folder),
            false => all.insert(folder.into(), links.clone()),
        };
        Ok(())
    }
    fn lock_dir(&self) -> std::path::PathBuf {
        self.dir.path().into()
    }
    fn php_lock(&self) -> std::path::PathBuf {
        self.dir.path().join("php")
    }
    fn proc(&self) -> std::path::PathBuf {
        self.dir.path().join("proc")
    }
    fn check_home(&self, _: &str, _: u32, _: u32, _: bool) -> Result<()> {
        Ok(())
    }
    fn records(&self) -> Result<Vec<Record>> {
        self.entries()?.into_iter().map(|(_, record)| record).collect()
    }
    fn entries(&self) -> Result<Vec<(String, Result<Record>)>> {
        ensure!(
            !self.guarded.get() || host::try_lock(self.lock_dir().join("sokmo-agent.lock"))?.is_none(),
            "a site was removed meanwhile"
        );
        Ok(self
            .files
            .borrow()
            .keys()
            .filter_map(|path| {
                let id = path
                    .strip_prefix(registry::DIR)?
                    .strip_prefix('/')?
                    .strip_suffix(".json")?
                    .parse()
                    .ok()?;
                registry::one(self, id).transpose().map(|record| (path.clone(), record))
            })
            .collect())
    }
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }
    fn config(&self, path: &str) -> Result<Option<String>> {
        if path == "/usr/lib/os-release" {
            return Ok(Some(format!("VERSION_CODENAME={}\n", self.codename.get())));
        }
        if path.ends_with("/app-1_trial.service/memory.events") {
            let events = self.trial_events.borrow();
            return Ok((!events.is_empty()).then(|| events.clone()));
        }
        if let Some(ini) = path.strip_prefix("/etc/php/8.") {
            // PHP 8.5 has no package for soap here.
            return Ok((ini != "5/mods-available/soap.ini").then(|| "; priority=25\nextension=x.so\n".into()));
        }
        Ok(self.files.borrow().get(path).cloned())
    }
    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        self.step(format!("write {path}"))?;
        ensure!(
            !self.run_is_full.get() || content.is_none() || !path.starts_with("/run/"),
            "No space left on device"
        );
        match content {
            Some(text) => self.set(path, text),
            None => {
                self.files.borrow_mut().remove(path);
            }
        }
        Ok(())
    }
    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.install(path, Some(std::str::from_utf8(data)?))
    }
    fn page(&self, socket: &str, owner: Option<u32>, page: &Page, _: Duration) -> Result<u16> {
        self.step(format!("ask {socket}"))?;
        assert_eq!((page.domain, page.path), ("app1.example.com", "/up"));
        let trial = socket == "/run/app-1_trial/web.sock";
        assert!(
            page.release == "/home/site_1/app-1/releases/1111111aaaaaaa-7"
                || trial && page.release == "/home/site_1/app-1/releases/2222222bbbbbbb-8"
        );
        let status = match socket {
            "/run/app-1-web.sock" => {
                assert_eq!(owner, None);
                let version = self.web.get().context("nobody answers")?;
                if !self.web_has.borrow().contains(&self.page_needs.get().to_uppercase()) {
                    return Ok(500);
                }
                if self.pool.borrow().contains("memory_limit") {
                    self.chosen.get()
                } else {
                    self.live.get()[usize::from(version == NEW)]
                }
            }
            "/run/app-1_trial/web.sock" => {
                assert_eq!(owner, Some(1234));
                assert!(self.trial.get().is_some());
                let mut first = self.first.borrow_mut();
                if first.is_empty() {
                    self.tried.get()
                } else {
                    first.remove(0)
                }
            }
            _ => bail!("unexpected {socket}"),
        };
        ensure!(status > 1, "no answer");
        Ok(status)
    }
    fn outcome(&self, program: &str, args: &[&str]) -> Result<(bool, String)> {
        self.step(format!("{program} {}", args.join(" ")))?;
        if args.contains(&"--unit=app-1_trial.service") {
            return Ok(self.start_trial(args));
        }
        assert!(args.contains(&"--unit=app-1-artisan.service"));
        assert!(args.contains(&"--working-directory=/home/site_1/app-1/releases/1111111aaaaaaa-7"));
        let folder = args
            .iter()
            .find_map(|arg| arg.strip_prefix("--setenv=PHP_INI_SCAN_DIR=:"));
        let modules = sokmo_engine::php::extensions::loaded(&self.modules("php", folder));
        let needs = self.release_needs.get().iter();
        let missing: Vec<_> = needs.filter(|name| !modules.contains(**name)).copied().collect();
        if !missing.is_empty() {
            let names = missing.join(", ");
            let says = format!("This release needs PHP extensions that PHP on this server does not have: {names}.\n");
            return Ok((false, says));
        }
        Ok((self.check.get().is_empty(), self.check.get().into()))
    }
    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        // Reading needs no crash of its own: a crash there is one at the next change.
        let changes = match (program, args[0]) {
            (SYSTEMD_RUN, _) => true,
            (SYSTEMCTL, verb) => !["is-active", "is-system-running", "show"].contains(&verb),
            _ => false,
        };
        if changes {
            self.step(format!("{program} {}", args.join(" ")))?;
        }
        Ok(match (program, args[0]) {
            ("/usr/bin/cat", _) => {
                let gone = args.iter().any(|path| path.contains("_trial"));
                assert!(!gone, "cat says into the log of the deploy that the file is gone");
                self.memory.borrow().clone()
            }
            ("/usr/bin/timeout", _) => {
                assert_eq!(args[1], "/usr/bin/journalctl");
                assert!(args.iter().any(|arg| arg.starts_with("--since=@1")), "{args:?}");
                if args.contains(&"_PID=1") {
                    assert!(args.contains(&"MESSAGE_ID=fe6faa94e7774663a0da52717891d8ef"));
                    let of = args.iter().find_map(|arg| arg.strip_prefix("INVOCATION_ID="));
                    let kills = self.kills.borrow();
                    let found = kills.iter().filter(|kill| of.is_none_or(|of| of == **kill));
                    found.map(|_| "A process was killed.\n").collect()
                } else {
                    assert_eq!(
                        args[args.len() - 2..],
                        ["_UID=1234", &format!("_SYSTEMD_INVOCATION_ID={INVOCATION}")]
                    );
                    self.calls.borrow_mut().push("read the journal of app-1_trial".into());
                    String::new()
                }
            }
            (SYSTEMCTL, "show") if args[1] == "--property=InvocationID" => {
                assert_eq!(args[2..], ["--value", "app-1_trial.service"]);
                if self.trial.get().is_some() {
                    format!("{INVOCATION}\n")
                } else {
                    "\n".into()
                }
            }
            (SYSTEMCTL, "show") => self.trial_properties(args),
            ("/usr/bin/install", _) => {
                assert_eq!(args, ["-d", "-m", "0755", jobs::FOLDER]);
                String::new()
            }
            ("/usr/bin/getent", "passwd") => "site_1:x:1234:1234::/home/site_1:/bin/bash".into(),
            ("/usr/bin/getent", "group") => "site_1:x:1234:".into(),
            ("/usr/bin/id", _) => "site_1 sokmo-sites".into(),
            ("/usr/bin/dpkg-query", _) => [OLD, NEW]
                .iter()
                .flat_map(|version| {
                    version
                        .packages()
                        .into_iter()
                        .map(move |name| format!("{name} installed {version}.14\n"))
                })
                .collect(),
            ("/usr/sbin/runuser", "-u") if args[3] == "/usr/bin/readlink" => {
                assert_eq!(args[1], "site_1");
                self.current.get().into()
            }
            (SYSTEMCTL, "is-active") => {
                assert_eq!(args[1], "app-1-artisan.service");
                self.task.get().into()
            }
            (SYSTEMCTL, "daemon-reload") => {
                self.loaded.replace(self.files.borrow().clone());
                String::new()
            }
            // Without a release nothing runs.
            (SYSTEMCTL, _) if args.contains(&"try-restart") && self.current.get().is_empty() => String::new(),
            (SYSTEMCTL, "restart" | "try-restart" | "--no-block") => {
                let unit = |name: &str| {
                    let loaded = self.loaded.borrow();
                    runs(&loaded[&format!("/etc/systemd/system/{name}")]).unwrap()
                };
                let folder = |name: &str| reads(&self.loaded.borrow()[&format!("/etc/systemd/system/{name}")]);
                if args.contains(&"app-1-web.service") {
                    let version = unit("app-1-web.service");
                    let starts = self.live.get()[usize::from(version == NEW)] != 0;
                    self.web.set(starts.then_some(version));
                    self.pool.replace(self.file(POOL));
                    self.web_reads.replace(folder("app-1-web.service"));
                    self.web_has
                        .replace(self.modules("php-fpm8.4", self.web_reads.borrow().as_deref()));
                    ensure!(starts, "PHP-FPM did not start");
                } else {
                    assert_eq!(
                        args[args.len() - 2..],
                        ["app-1-worker@1.service", "app-1-worker@2.service"]
                    );
                    let version = unit("app-1-worker@.service");
                    ensure!(self.workers_start.get() || version == OLD, "a worker did not start");
                    self.workers.set(Some(version));
                    let loaded = self.loaded.borrow();
                    let lines = loaded["/etc/systemd/system/app-1-worker@.service"].split_inclusive('\n');
                    self.workers_read.replace(
                        lines
                            .filter(|line| line.contains("=PHP_INI_SCAN_DIR=") || line.contains("=SOKMO_JOB_MEMORY="))
                            .collect(),
                    );
                }
                String::new()
            }
            ("/usr/bin/caddy", _) => {
                ensure!(self.front_loads.get(), "the configuration is broken");
                String::new()
            }
            (SYSTEMCTL, "reload") => {
                assert_eq!(args[1], "caddy");
                self.front.replace(self.file(FRONT));
                String::new()
            }
            (SYSTEMCTL, "try-reload-or-restart") => {
                ensure!(args[1] != "app-4-web.service" || self.workers_start.get(), "no reload");
                if args[1] == "app-1-web.service" {
                    self.pool.replace(self.file(POOL));
                }
                String::new()
            }
            (SYSTEMCTL, "stop") => {
                assert!(["app-1_trial.service", "app-1-trial.service"].contains(&args[1]));
                self.trial.set(None);
                String::new()
            }
            (SYSTEMD_RUN, _) => {
                let unit = args.iter().find_map(|arg| arg.strip_prefix("--unit=")).unwrap();
                ensure!(
                    !self.files.borrow().contains_key(&format!("/etc/systemd/system/{unit}")),
                    "Unit {unit} was already loaded or has a fragment file."
                );
                let folder = args
                    .iter()
                    .find_map(|arg| arg.strip_prefix("--setenv=PHP_INI_SCAN_DIR=:"));
                assert!(unit.starts_with("app-1_trial-") && args.ends_with(&["-m"]));
                let modules = self.modules(args[args.len() - 2], folder);
                let code = if modules.is_empty() { 139 } else { self.exit_code.get() };
                // What the agent wraps around PHP really runs here, around a program that ends like this.
                let program = args.iter().position(|arg| *arg == "--").unwrap() + 1;
                let ["/usr/bin/dash", wrapper @ .., _, "-m"] = &args[program..] else {
                    panic!("{args:?}");
                };
                let php = [
                    "/bin/sh",
                    "-c",
                    "printf %s \"$0\"; exit $1",
                    &modules,
                    &code.to_string(),
                ];
                let output = std::process::Command::new("/bin/sh").args(wrapper).args(php).output()?;
                String::from_utf8(output.stdout)?
            }
            ("/usr/bin/env", _) => self.modules(args[1], args[0].strip_prefix("PHP_INI_SCAN_DIR=:")),
            ("/usr/bin/apt-cache", "pkgnames") => {
                "php8.4-imagick\nphp8.4-soap\nphp8.4-xdebug\nphp8.5-imagick\nphp8.5-xdebug\n".into()
            }
            _ => bail!("unexpected {program} {args:?}"),
        })
    }
}

#[test]
fn a_change_is_tried_first_and_saved_last() {
    let server = Server::new();
    let (told, problem) = server.run();
    assert_eq!(problem, None);
    assert_eq!(
        steps(&told),
        [
            JobStep::Checking,
            JobStep::Trying,
            JobStep::Changing,
            JobStep::RestartingWorkers
        ]
    );
    server.whole(NEW);
    let calls = server.calls.borrow();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    let order = [
        at("app-1-artisan.service"),
        at("--unit=app-1_trial.service"),
        at("ask /run/app-1_trial/web.sock"),
        at("stop app-1_trial.service"),
        at("write /var/lib/sokmo/sites/1.changing"),
        at("write /etc/systemd/system/app-1-web.service"),
        at("daemon-reload"),
        at("restart app-1-web.service"),
        at("restart app-1-worker@1.service"),
        at("write /var/lib/sokmo/sites/1.json"),
    ];
    assert!(order.is_sorted(), "{order:?} in {calls:#?}");
    // Visitors wait on the socket, and Caddy knows nothing of versions.
    assert!(
        !calls
            .iter()
            .any(|call| call.contains(".socket") || call.contains("caddy"))
    );
    let live = calls[at("restart app-1-web")..at("restart app-1-worker@1")].iter();
    assert_eq!(live.filter(|call| call.contains("ask /run/app-1-web.sock")).count(), 3);
    drop(calls);

    // The same version again is refused at once.
    let error = check(&server, &wanted()).unwrap_err().to_string();
    assert_eq!(error, "This site already runs PHP 8.5 with these settings");
}

#[test]
fn settings_change_like_a_version_and_stay_with_the_next_one() {
    let server = Server::new();
    let (told, problem) = server.run_to(&chosen());
    assert_eq!(problem, None);
    assert_eq!(steps(&told), [JobStep::Checking, JobStep::Trying, JobStep::Changing]);
    assert!(!told.iter().any(|what| matches!(what, Told::OldPhp(_))));
    server.whole(OLD);
    let has_all = |server: &Server| {
        assert_eq!(server.record().site.php_settings, CHOSEN);
        let pool = server.pool.borrow();
        for line in [
            "pm.max_children = 12\n",
            "php_value[memory_limit] = 256M\n",
            "php_admin_value[upload_max_filesize] = 200M\n",
        ] {
            assert!(pool.contains(line), "{line} in {pool}");
        }
        assert!(pool.contains("php_admin_value[disable_functions] = exec,"));
        // PHP 8.4 has no such limit, and 8.5 does.
        let hard = server.record().site.php >= Some(NEW);
        assert_eq!(pool.contains("php_value[max_memory_limit] = 512M\n"), hard);
        assert!(server.front.borrow().contains("max_size 200MB"));
    };
    has_all(&server);
    // The code runs on the same PHP, so only the live site and the trial are asked, and jobs go on.
    assert_eq!(server.called("artisan") + server.called("worker"), 0);
    let calls = server.calls.borrow().clone();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    let order = [
        at("ask /run/app-1_trial/web.sock"),
        at("write /var/lib/sokmo/sites/1.changing"),
        at(&format!("write {POOL}")),
        at("restart app-1-web.service"),
        at(&format!("write {FRONT}")),
        at("reload caddy"),
        at("write /var/lib/sokmo/sites/1.json"),
    ];
    assert!(order.is_sorted(), "{order:?} in {calls:#?}");
    assert!(check(&server, &chosen()).is_err());

    assert_eq!(server.run().1, None);
    server.whole(NEW);
    has_all(&server);

    // Back to what Sokmo gives.
    let back = Wanted {
        settings: Some(PhpSettings::default()),
        ..wanted()
    };
    assert_eq!(server.run_to(&back).1, None);
    server.whole(NEW);
    assert!(!server.pool.borrow().contains("memory_limit") && server.front.borrow().contains("max_size 64MB"));
}

#[test]
fn a_limit_for_background_work_moves_only_that() {
    let server = Server::new();
    // Also while the web pages have a problem: they do not get another value.
    server.live.set([500, 500]);
    let (told, problem) = server.run_to(&background(Some(256)));
    assert_eq!(problem, None);
    assert_eq!(
        steps(&told),
        [JobStep::Checking, JobStep::Changing, JobStep::RestartingWorkers]
    );
    server.whole(OLD);
    assert_eq!(
        server.called("restart app-1-web") + server.called("ask ") + server.called(SYSTEMD_RUN),
        0
    );
    assert!(
        server
            .file("/etc/systemd/system/app-1-scheduler.service")
            .contains("SOKMO_JOB_MEMORY=256M\n")
    );
    assert!(check(&server, &background(Some(256))).is_err());

    // Another value for the web pages with it is tried like before.
    server.live.set([200, 200]);
    let both = Wanted {
        settings: Some(PhpSettings {
            job_memory: Some(512),
            ..CHOSEN
        }),
        ..chosen()
    };
    let (told, problem) = server.run_to(&both);
    assert_eq!(problem, None);
    assert_eq!(steps(&told).len(), 4);
    server.whole(OLD);

    // It stays with another version, and the default takes it away.
    assert_eq!(server.run().1, None);
    server.whole(NEW);
    assert_eq!(server.record().site.php_settings.job_memory, Some(512));
    let none = Wanted {
        settings: Some(PhpSettings::default()),
        ..wanted()
    };
    assert_eq!(server.run_to(&none).1, None);
    server.whole(NEW);
    assert!(
        !server
            .file("/etc/systemd/system/app-1-worker@.service")
            .contains("SOKMO_JOB_MEMORY")
    );
}

#[test]
fn a_limit_for_background_work_leaves_a_pool_that_waits_for_its_turn() {
    let server = with_sites(9);
    let restarts = host::own_lock(&server, 1).unwrap();
    share_memory(&server, None).unwrap();
    drop(restarts);
    let waits = [vec![1], (2..=9).collect()];
    assert_eq!(pools(&server), waits);

    assert_eq!(server.run_to(&background(Some(256))).1, None);
    assert_eq!(pools(&server), waits, "PHP still runs with it");
    server.whole(OLD);
    server.forget_calls();
    share_left(&server).unwrap();
    assert_eq!((pools(&server), reloads(&server)), ([vec![], (1..=9).collect()], 1));
    assert_eq!(*server.pool.borrow(), server.file(POOL), "PHP has read it");
}

#[test]
fn a_limit_for_background_work_that_was_cut_off_is_repaired() {
    let last = {
        let server = Server::new();
        server.run_to(&background(Some(256)));
        server.count.get()
    };
    let mut ended = [0, 0];
    for moment in 1..=last + 1 {
        let server = Server::new();
        server.kill_at.set(moment);
        let _ = server.change().run(&background(Some(256)), &mut |_| Ok(()));
        server.forget_calls();
        server.revive();
        repair_all(&server).unwrap();
        server.whole(OLD);
        assert_eq!(server.called("restart app-1-web"), 0, "{moment}");
        ended[usize::from(server.record().site.php_settings.job_memory.is_some())] += 1;
    }
    assert!(ended[0] > 0 && ended[1] > 0, "{ended:?}");

    let server = Server::new();
    server.set(jobs::FILE, "memory_limit = 1M\n");
    assert_eq!(server.run_to(&background(Some(256))).1, None);
    assert_eq!(server.file(jobs::FILE), jobs::INI);
}

#[test]
fn settings_that_do_not_work_go_away_again() {
    let server = Server::new();
    server.tried.set(500);
    assert_eq!(server.run_to(&chosen()).1, Some(JobProblem::TrialFailed));
    server.untouched();

    let server = Server::new();
    server.chosen.set(500);
    assert_eq!(server.run_to(&chosen()).1, Some(JobProblem::PhpUndone));
    server.whole(OLD);
    assert!(server.record().site.php_settings.is_default());
    assert_eq!(server.called("worker"), 0);

    // Somebody broke the web server's own configuration, and it goes on with the one it has.
    let server = Server::new();
    server.front_loads.set(false);
    assert_eq!(server.run_to(&chosen()).1, Some(JobProblem::PhpUndone));
    server.whole(OLD);
    assert!(server.record().site.php_settings.is_default());
}

#[test]
fn settings_that_were_cut_off_at_any_moment_are_repaired() {
    for live in [200, 500] {
        let last = {
            let server = Server::new();
            server.chosen.set(live);
            server.run_to(&chosen());
            server.count.get()
        };
        let mut ended = [0, 0];
        for moment in 1..=last + 1 {
            let server = Server::new();
            server.chosen.set(live);
            server.kill_at.set(moment);
            let _ = server.change().run(&chosen(), &mut |_| Ok(()));
            server.trial.set(None);
            // The repair is cut off as well, at each of its own steps.
            for again in 1.. {
                server.forget_calls();
                server.kill_at.set(again);
                if repair_all(&server).is_ok() {
                    break;
                }
            }
            server.revive();
            server.whole(OLD);
            ended[usize::from(!server.record().site.php_settings.is_default())] += 1;
        }
        assert!(ended[0] > 0 && (live == 500 || ended[1] > 0), "{ended:?}");
    }
}

#[test]
fn what_cannot_work_is_refused_at_once_with_its_reason() {
    type Edit = fn(&Server);
    let edit_record = |server: &Server, edit: fn(&mut Record)| {
        let mut record = server.record();
        edit(&mut record);
        record.save(server).unwrap();
    };
    let cases: [(Edit, &str); 7] = [
        (|s| s.codename.set("jammy"), "Ubuntu 24.04 or 26.04"),
        (
            |s| s.set("/var/lib/sokmo/role.json", "\"database\""),
            "does not host sites",
        ),
        (|s| s.current.set(""), "no live release yet"),
        (|s| s.current.set("/etc"), "does not point at a release"),
        (
            |s| s.set("/var/lib/sokmo/sites/1.removing", "timer"),
            "removal in progress",
        ),
        (
            |s| s.set("/etc/systemd/system/app-1-web.service", "edited"),
            "modified file",
        ),
        (|s| s.task.set("active"), "Try again when it is done"),
    ];
    for (edit, reason) in cases {
        let server = Server::new();
        edit(&server);
        server.forget_calls();
        let error = format!("{:#}", check(&server, &wanted()).unwrap_err());
        assert!(error.contains(reason), "{error}");
        assert!(server.calls.borrow().is_empty(), "{reason}");
        // The same, when it happens after the job started.
        let (told, problem) = server.run();
        assert!(
            matches!(problem, Some(JobProblem::SiteChanged | JobProblem::SiteBusy)),
            "{problem:?}"
        );
        assert_eq!(steps(&told), [JobStep::Checking]);
        assert!(server.calls.borrow().is_empty(), "{reason}");
    }

    let server = Server::new();
    for other in [
        Wanted { site: 2, ..wanted() },
        Wanted {
            owner: "owner-2",
            ..wanted()
        },
    ] {
        assert_eq!(
            check(&server, &other).unwrap_err().to_string(),
            "This server has no such site"
        );
    }
    edit_record(&server, |record| {
        record.site.php = None;
        record.site.runtime = None;
    });
    assert!(
        check(&server, &wanted())
            .unwrap_err()
            .to_string()
            .contains("Only a Laravel PHP site")
    );
}

#[test]
fn a_deploy_keeps_a_change_away_until_it_ends() {
    let server = Server::new();
    let busy = |server: &Server| {
        let error = check(server, &wanted())
            .err()
            .map(|error| error.downcast::<JobProblem>().unwrap());
        assert_eq!(error.is_some(), server.run().1 == Some(JobProblem::SiteBusy));
        assert_eq!(error, Some(JobProblem::SiteBusy));
        assert_eq!(server.called("write /etc/"), 0);
    };
    let ends_in = |server: &Server| {
        let text = server.config(&registry::deploying(1)).unwrap().unwrap();
        text.parse::<u64>().unwrap() - now().as_secs()
    };
    deploy_goes_on(&server, 1, release::limit("migrate") + BETWEEN_COMMANDS).unwrap();
    assert!(ends_in(&server) > 1000);
    busy(&server);
    // A restart belongs to the deploy, and gives its health check time.
    with_unit(&server, 1, "restart", "workers", || Ok(())).unwrap();
    assert!((100..=120).contains(&ends_in(&server)));
    busy(&server);
    // Also one that takes longer than the deploy may be silent, or that fails.
    let slow = || {
        server.set(&registry::deploying(1), "1");
        anyhow::bail!("The worker does not stop")
    };
    with_unit(&server, 1, "restart", "workers", slow).unwrap_err();
    busy(&server);
    // A rollback checks the health after its reload, and can still go back. A deploy ends with the other one.
    for last in ["reload", "refresh"] {
        with_unit(&server, 1, "restart", "workers", || Ok(())).unwrap();
        with_unit(&server, 1, last, "web", || Ok(())).unwrap();
        assert!((31..=40).contains(&ends_in(&server)), "{last}");
        busy(&server);
    }
    // Without a deploy, after one, after one that lost its connection, and with a clock that was set
    // back: a restart or reload does not begin one.
    server.files.borrow_mut().remove(&registry::deploying(1));
    for until in [None, Some("1"), Some("99999999999"), Some("x")] {
        if let Some(until) = until {
            server.set(&registry::deploying(1), until);
        }
        check(&server, &wanted()).unwrap();
        with_unit(&server, 1, "restart", "all", || Ok(())).unwrap();
        with_unit(&server, 1, "reload", "web", || Ok(())).unwrap();
        check(&server, &wanted()).unwrap();
    }
}

#[test]
fn a_change_keeps_every_other_command_of_the_site_away() {
    let server = Server::new();
    let record = server.record();
    let records = [record.clone()];
    let running = try_hold(&server, 1).unwrap().unwrap();
    server.set(&registry::changing(1), r#"{"php":"8.5"}"#);
    // Halfway through writing.
    let (_, files) = on(&server, &record, wanted().marker(&record)).unwrap();
    server.set(&files.web.path, &files.web.contents);

    let says = |result: Result<()>| {
        let error = result.unwrap_err().to_string();
        assert!(error.contains("is being changed"), "{error}");
    };
    says(settle(&server, &record));
    says(crate::unregister(&server, &records, 1, false));
    says(crate::apply(&server, SiteSpecOn(OLD).into(), &records));
    assert_eq!(server.run().1, Some(JobProblem::SiteBusy));
    // The end of another job leaves it alone.
    repair_all(&server).unwrap();
    assert!(server.exists(&registry::changing(1)).unwrap());
    assert_eq!(server.called("write /etc/"), 0);
    // Status, logs and the diagnosis go on.
    crate::registered(&server, &records, 1).unwrap();
    // But never with a file that is from neither version.
    server.set(&files.worker.path, "edited");
    assert!(crate::registered(&server, &records, 1).is_err());
    drop(running);
}

struct SiteSpecOn(PhpVersion);

impl From<SiteSpecOn> for sokmo_engine::agent::SiteSpec {
    fn from(SiteSpecOn(version): SiteSpecOn) -> Self {
        Self {
            runtime: Some(Runtime::Php),
            php: Some(version),
            ..crate::tests::spec(1)
        }
    }
}

#[test]
fn a_release_that_cannot_run_on_it_is_named_and_nothing_happens() {
    let extensions = "This release needs PHP extensions that PHP 8.5.14 on this server does not have: acme, shop.\n";
    let newer = "Your Composer dependencies require a PHP version \">= 9.0.0\".\n";
    for (says, problem, names) in [
        (extensions, JobProblem::MissingExtensions, &["acme", "shop"][..]),
        (newer, JobProblem::NeedsNewerPhp, &[]),
        ("planted: killed\n", JobProblem::CheckFailed, &[]),
    ] {
        let server = Server::new();
        server.check.set(says);
        let (told, found) = server.run();
        assert_eq!(found, Some(problem));
        let missing = told.iter().find_map(|what| match what {
            Told::Missing(names) => Some(names.clone()),
            _ => None,
        });
        assert_eq!(missing.unwrap(), names);
        assert_eq!(steps(&told), [JobStep::Checking]);
        assert_eq!(server.called("trial"), 0);
        server.untouched();
    }
}

#[test]
fn a_site_that_is_already_broken_is_not_changed() {
    for (status, answer) in [(500, Some(500)), (1, None)] {
        let server = Server::new();
        server.live.set([status, 200]);
        let (told, problem) = server.run();
        assert_eq!(
            (problem, health(&told)),
            (Some(JobProblem::SiteUnhealthy), Some(answer))
        );
        server.untouched();
    }
}

#[test]
fn a_trial_that_fails_leaves_nothing_and_the_live_site_alone() {
    // It does not start, does not answer, or answers with an error.
    for (tried, answer) in [(0, None), (1, Some(None)), (503, Some(Some(503)))] {
        let server = Server::new();
        server.tried.set(tried);
        let (told, problem) = server.run();
        assert_eq!((problem, health(&told)), (Some(JobProblem::TrialFailed), answer));
        assert_eq!(steps(&told), [JobStep::Checking, JobStep::Trying]);
        assert_eq!(server.called("stop app-1_trial.service"), usize::from(tried != 0));
        server.untouched();
    }
}

#[test]
fn a_live_site_that_fails_goes_back() {
    // PHP-FPM does not start, the page fails, and a worker does not start.
    for (new, workers, answer) in [(0, true, None), (500, true, Some(Some(500))), (200, false, None)] {
        let server = Server::new();
        server.live.set([200, new]);
        server.workers_start.set(workers);
        let (told, problem) = server.run();
        assert_eq!((problem, health(&told)), (Some(JobProblem::PhpUndone), answer));
        assert_eq!(steps(&told).last(), Some(&JobStep::Restoring));
        server.whole(OLD);
        assert_eq!(server.called("write /var/lib/sokmo/sites/1.json"), 0);
        // Repaired, it can be tried again.
        server.live.set([200, 200]);
        server.workers_start.set(true);
        assert_eq!(server.run().1, None);
        server.whole(NEW);
    }
}

#[test]
fn a_way_back_that_does_not_help_is_said() {
    let server = Server::new();
    // The old version answers before the change and not after it.
    let broken = |what: Told| {
        if matches!(what, Told::Step(JobStep::Changing)) {
            server.live.set([500, 500]);
        }
        Ok(())
    };
    let error = server.change().run(&wanted(), &mut { broken }).unwrap_err();
    assert_eq!(error.downcast::<JobProblem>().unwrap(), JobProblem::PhpNotRestored);
    server.whole(OLD);
}

#[test]
fn a_site_that_moved_after_the_trial_is_left_alone() {
    let cases: [fn(&Server); 3] = [
        |s| s.current.set("releases/2222222bbbbbbb-8\n"),
        |s| {
            let mut record = s.record();
            record.site.workers = 1;
            record.save(s).unwrap();
        },
        |s| s.set("/etc/systemd/system/app-1-worker@.service", "edited"),
    ];
    for edit in cases {
        let server = Server::new();
        let moved = |what: Told| {
            if matches!(what, Told::Step(JobStep::Changing)) {
                edit(&server);
            }
            Ok(())
        };
        let error = server.change().run(&wanted(), &mut { moved }).unwrap_err();
        assert_eq!(error.downcast::<JobProblem>().unwrap(), JobProblem::SiteChanged);
        assert_eq!(server.called("write /etc/") + server.called("daemon-reload"), 0);
        assert!(!server.exists(&registry::changing(1)).unwrap());
    }
}

/// How many calls a whole change makes, on a server where the live site then works or not.
fn calls(new: u16) -> usize {
    let server = Server::new();
    server.live.set([200, new]);
    server.run();
    server.count.get()
}

#[test]
fn a_kill_at_any_moment_leaves_a_site_that_the_next_command_repairs() {
    type Repair = fn(&Server);
    // The end of the job or a start of the server, a command for the site, and another change.
    let repairs: [Repair; 3] = [
        |s| repair_all(s).unwrap(),
        |s| settle(s, &s.record()).unwrap(),
        |s| {
            if s.record().site.php == Some(OLD) {
                s.live.set([200, 200]);
                assert_eq!(s.run().1, None);
                s.whole(NEW);
            } else {
                repair_all(s).unwrap();
            }
        },
    ];
    for new in [200, 500] {
        let last = calls(new);
        assert!(last > 15, "{last}");
        let mut ended = [0, 0];
        for (moment, repair) in (1..=last + 1).flat_map(|at| repairs.iter().map(move |repair| (at, repair))) {
            let server = Server::new();
            server.live.set([200, new]);
            server.kill_at.set(moment);
            let _ = server.change().run(&wanted(), &mut |_| Ok(()));
            // The unit's end takes the trial with it, but not its file.
            server.trial.set(None);
            server.revive();
            repair(&server);
            let version = server.record().site.php.unwrap();
            server.whole(version);
            ended[usize::from(version == NEW)] += 1;
        }
        assert!(ended[0] > 0 && (new == 500 || ended[1] > 0), "{ended:?}");
    }
}

#[test]
fn a_repair_that_is_killed_too_can_run_again() {
    let halfway = || {
        let server = Server::new();
        let at = {
            server.run();
            let calls = server.calls.borrow();
            calls
                .iter()
                .position(|call| call.contains("restart app-1-worker@1"))
                .unwrap()
                + 1
        };
        let server = Server::new();
        server.kill_at.set(at);
        let _ = server.change().run(&wanted(), &mut |_| Ok(()));
        assert_eq!((server.web.get(), server.workers.get()), (Some(NEW), Some(OLD)));
        server.revive();
        server.forget_calls();
        server
    };
    let server = halfway();
    repair_all(&server).unwrap();
    let last = server.count.get();
    for moment in 1..=last {
        let server = halfway();
        server.kill_at.set(moment);
        assert!(repair_all(&server).is_err());
        server.revive();
        repair_all(&server).unwrap();
        server.whole(OLD);
    }
    // PHP-FPM does not start now: said once, and it does not block the site for ever.
    let server = halfway();
    server.live.set([0, 200]);
    assert!(settle(&server, &server.record()).is_err());
    settle(&server, &server.record()).unwrap();
}

#[test]
fn a_trial_has_the_sandbox_of_the_site_and_ends_with_the_job() {
    let server = Server::new();
    let record = server.record();
    let (next, files) = on(&server, &record, wanted().marker(&record)).unwrap();
    let site = next.site.target().unwrap();
    let args = trial_args(&site, NEW, &files.web.contents, Some(JOB)).unwrap();
    for expected in [
        "--uid=site_1",
        "--service-type=notify",
        "--collect",
        "--property=BindsTo=sokmo-job-x.service",
        "--property=RuntimeMaxSec=120",
        "--property=RuntimeDirectory=app-1_trial",
        "--property=RuntimeDirectoryMode=0700",
    ] {
        assert!(args.contains(&expected.to_owned()), "{expected}");
    }
    // Every protection of the web unit, and nothing about its socket or its place at boot.
    let (_, sandbox) = files.web.contents.split_once("\nNoNewPrivileges=yes\n").unwrap();
    let (sandbox, _) = sandbox.split_once("[Install]").unwrap();
    let mut lines = 0;
    for line in sandbox
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        assert!(args.contains(&format!("--property={line}")), "{line}");
        lines += 1;
    }
    assert!(lines > 25 && sandbox.contains("symlink"));
    let text = args.join("\n");
    assert!(!text.contains("[Install]") && !text.contains("FPM_SOCKETS") && !text.contains("WantedBy"));
    assert!(text.ends_with("--fpm-config\n/run/app-1_trial.conf"));
    // The same program with the same OPcache.
    assert!(text.contains("\n--\n/usr/sbin/php-fpm8.5\n-d\nopcache.memory_consumption=256\n-d\n"));

    let pool = &files.php.unwrap().pool.contents;
    let check = "php_value[auto_prepend_file] = /etc/systemd/system/shop-web.php\n";
    let pool = &format!("{pool}{check}");
    let trial = trial_pool(&site, pool).unwrap();
    assert!(trial.ends_with(check), "a trial checks files too");
    assert!(trial.contains("\nlisten = /run/app-1_trial/web.sock\n"));
    assert!(trial.contains("\npm.status_listen = /run/app-1_trial/status.sock\n"));
    assert!(trial.contains("\naccess.log = /run/app-1_trial/requests.log\n"));
    assert!(trial.contains("\npm.max_children = 1\n") && !trial.contains("/run/app-1-web"));
    let differ = pool.lines().zip(trial.lines()).filter(|(live, own)| live != own);
    assert_eq!((differ.count(), pool.lines().count()), (4, trial.lines().count()));
}

#[test]
fn what_still_runs_the_old_version_is_counted_for_this_site_only() {
    let server = Server::new();
    // SAFETY: getuid takes no arguments and only reads the real user ID.
    let uid = unsafe { libc::getuid() };
    let mut record = server.record();
    record.uid = uid;
    let site = record.site.target().unwrap();
    let sites = "/sokmo.slice/sokmo-sites.slice/";
    for (pid, (program, unit)) in (100..).zip([
        ("/usr/sbin/php-fpm8.4", format!("{sites}app-1-web.service")),
        ("/usr/bin/php8.4", format!("{sites}app-1-worker@2.service")),
        ("/usr/bin/php8.4 (deleted)", format!("{sites}app-1-scheduler.service")),
        ("/usr/bin/php8.4", format!("{sites}app-1-scheduler.service")),
        ("/usr/bin/php8.4", "/user.slice/user-1.slice/session-2.scope".into()),
        // The new version, no PHP, and a site in the same account.
        ("/usr/bin/php8.5", format!("{sites}app-1-worker@1.service")),
        ("/usr/bin/sleep", format!("{sites}app-1-scheduler.service")),
        ("/usr/bin/php8.4", format!("{sites}app-12-worker@1.service")),
    ]) {
        let dir = server.proc().join(pid.to_string());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("maps"), format!("7f-7f r-xp 0 fc:01 1  {program}\n")).unwrap();
        fs::write(dir.join("cgroup"), format!("0::{unit}\n")).unwrap();
    }
    let php = Php::new(&server, Duration::ZERO);
    let left = php.left(OLD, &site, uid).unwrap();
    assert_eq!((left.web, left.workers, left.scheduler, left.other), (1, 1, 2, 1));
    assert_eq!(php.left(OLD, &site, uid + 1).unwrap().other, 0);

    let (told, problem) = server.run();
    assert_eq!(problem, None);
    let said = told
        .iter()
        .any(|what| matches!(what, Told::OldPhp(old) if old.scheduler == 2));
    assert!(said);
}

/// After a change, every release task uses the new version, also for a release from before.
#[test]
fn a_kept_release_is_checked_with_the_new_version() {
    let server = Server::new();
    server.run();
    let records = [server.record()];
    let (_, site, files, _) = crate::registered(&server, &records, 1).unwrap();
    for task in ["check", "optimize"] {
        let args = release::prepare(&server, &site, &files, "0000000ccccccc-3", task)
            .unwrap()
            .unwrap();
        assert!(args.contains(&"/usr/bin/php8.5".to_owned()), "{task}");
    }
}

#[test]
fn an_agent_without_a_marker_or_from_before_sees_a_normal_site() {
    let server = Server::new();
    server.run();
    let record = server.record();
    let files = registry::render(&server, &record.site.target().unwrap()).unwrap();
    // What `site apply` and an older agent check: one complete set of known files.
    registry::check_files(
        &server,
        &record.site.target().unwrap(),
        &files,
        Access::Registered(&record),
    )
    .unwrap();
    let text = server.config(&registry::path(1)).unwrap().unwrap();
    let fields: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut names: Vec<_> = fields.as_object().unwrap().keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["installed", "site", "uid", "user"]);
}

fn pool_path(id: u64) -> String {
    format!("/etc/systemd/system/app-{id}-web.conf")
}

/// The sites whose processes always run, and those whose processes start with a visitor.
fn pools(server: &Server) -> [Vec<u64>; 2] {
    let mut ids: Vec<_> = server.records().unwrap().iter().map(|r| r.site.id).collect();
    ids.sort_unstable();
    let files = server.files.borrow();
    ids.into_iter()
        .partition::<Vec<_>, _>(|id| files[&pool_path(*id)].contains("\npm = static\n"))
        .into()
}

/// A server of 4 GB with this many PHP sites. It keeps the processes of 8 always running.
fn with_sites(count: u64) -> Server {
    let server = Server::new();
    for id in 2..=count {
        let mut site = crate::tests::spec(id);
        site.runtime = Some(Runtime::Php);
        site.php = Some(NEW);
        let mut record = Record {
            user: format!("site_{id}"),
            uid: 1234 + id as u32,
            installed: BTreeMap::new(),
            coming: BTreeMap::new(),
            asleep: false,
            site,
        };
        // Written while the server had fewer sites.
        let files = registry::render(&server, &record.site.target().unwrap()).unwrap();
        record.remember(&files, &record.clone());
        for (path, text) in &record.installed {
            server.set(path, text);
        }
        record.save(&server).unwrap();
    }
    server.forget_calls();
    server
}

fn reloads(server: &Server) -> usize {
    let calls = server.calls.borrow();
    calls
        .iter()
        .filter(|call| call.contains("try-reload-or-restart"))
        .count()
}

#[test]
fn many_php_sites_share_the_memory_and_give_it_back() {
    let server = with_sites(8);
    share_memory(&server, None).unwrap();
    assert!(server.calls.borrow().is_empty(), "eight fit as they are");

    let server = with_sites(9);
    share_memory(&server, None).unwrap();
    assert_eq!(pools(&server), [vec![], (1..=9).collect()]);
    // The last one was written with the new rule already. Nothing restarts.
    assert_eq!(reloads(&server), 8);
    assert!(!server.calls.borrow().iter().any(|call| call.contains(" restart ")));
    for record in server.records().unwrap() {
        let path = pool_path(record.site.id);
        assert_eq!(record.installed.get(&path), server.files.borrow().get(&path));
    }
    server.forget_calls();
    share_memory(&server, None).unwrap();
    assert!(server.calls.borrow().is_empty(), "once is enough");

    server.files.borrow_mut().remove(&registry::path(9));
    share_memory(&server, None).unwrap();
    assert_eq!(pools(&server), [(1..=8).collect(), vec![]]);
}

#[test]
fn a_site_that_cannot_follow_stops_no_other() {
    let server = with_sites(9);
    // One changes its PHP version, one restarts, one change was cut off, one file was edited by hand,
    // and one does not reload.
    let _busy = try_hold(&server, 2).unwrap().unwrap();
    let _restarts = host::own_lock(&server, 6).unwrap();
    server.set(&registry::changing(3), "{\"php\":\"8.4\"}");
    server.workers_start.set(false);
    let edited = format!("{}; mine\n", server.files.borrow()[&pool_path(5)]);
    server.set(&pool_path(5), &edited);

    let error = share_memory(&server, None).unwrap_err().to_string();
    assert!(
        error.contains("site 4: ") && error.contains("site 5: Unmanaged or modified file"),
        "{error}"
    );
    assert_eq!(pools(&server), [vec![2, 3, 4, 5, 6], vec![1, 7, 8, 9]]);
    assert_eq!(server.files.borrow()[&pool_path(5)], edited);

    // Those that were busy follow by themselves.
    drop((_busy, _restarts));
    server.files.borrow_mut().remove(&registry::changing(3));
    server.set(&pool_path(5), edited.strip_suffix("; mine\n").unwrap());
    assert!(share_left(&server).is_err(), "one still does not reload");
    assert_eq!(pools(&server), [vec![4], vec![1, 2, 3, 5, 6, 7, 8, 9]]);
    server.workers_start.set(true);
    server.forget_calls();
    share_left(&server).unwrap();
    assert_eq!(pools(&server), [vec![], (1..=9).collect()]);
    server.forget_calls();
    share_left(&server).unwrap();
    assert!(server.calls.borrow().is_empty(), "once is enough");
}

#[test]
fn a_repair_reads_the_records_while_nobody_removes_a_site() {
    let server = with_sites(2);
    server.guarded.set(true);
    repair_all(&server).unwrap();
}

#[test]
fn damaged_neighbour_does_not_block_a_php_change() {
    let server = with_sites(3);
    server.set(&registry::path(2), "{");
    check(&server, &wanted()).unwrap();
    assert_eq!(server.run().1, None);
    assert_eq!(registry::one(&server, 1).unwrap().unwrap().site.php, Some(NEW));
    assert_eq!(server.file(&registry::path(2)), "{");
}

#[test]
fn damaged_neighbour_does_not_stop_the_other_pools_from_sharing_memory() {
    let server = with_sites(3);
    server.set(&registry::path(2), "{");
    server
        .memory
        .replace("MemTotal: 1000000 kB\nMemAvailable: 500000 kB\n".into());
    let error = share_memory(&server, None).unwrap_err();
    assert!(error.to_string().contains(&registry::path(2)), "{error}");
    assert_eq!(reloads(&server), 2);
    assert!(server.exists(LEFT).unwrap());
}

#[test]
fn damaged_neighbour_is_reported_after_other_php_repairs() {
    let server = with_sites(3);
    server.set(&registry::path(2), "{");
    server.set("/run/app-1_trial.conf", "cut off before the trial started");
    let error = repair_all(&server).unwrap_err();
    assert!(error.to_string().contains(&registry::path(2)), "{error}");
    assert!(!server.exists("/run/app-1_trial.conf").unwrap());
}

#[test]
fn a_change_that_was_put_back_is_not_called_broken_because_of_another_record() {
    let server = with_sites(3);
    server.set(&registry::path(2), "{");
    server.set("/run/app-1_trial.conf", "cut off before the trial started");
    let unreadable = repair_readable(&server).unwrap();
    assert!(unreadable.len() == 1 && unreadable[0].contains(&registry::path(2)));
    assert!(!server.exists("/run/app-1_trial.conf").unwrap());
    // A change was at work on this one, and nobody can say where it stopped.
    server.set(&registry::changing(2), "{}");
    let error = repair_readable(&server).unwrap_err();
    assert!(error.to_string().contains(&registry::path(2)), "{error}");
}

#[test]
fn a_php_change_cannot_try_or_restart_a_sleeping_site() -> Result<()> {
    let server = Server::new();
    let mut record = serde_json::to_value(server.record())?;
    record["asleep"] = true.into();
    server.set(&registry::path(1), &record.to_string());
    assert_eq!(
        check(&server, &wanted()).unwrap_err().to_string(),
        "Wake this sleeping site first."
    );
    assert_eq!(server.run().1, Some(JobProblem::SiteChanged));
    assert_eq!(server.called(SYSTEMD_RUN), 0);
    Ok(())
}
