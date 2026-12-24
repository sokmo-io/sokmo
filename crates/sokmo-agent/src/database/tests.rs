use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use sokmo_engine::known::Known;

use super::*;
use crate::listen::Hear;
use crate::php::APT_GET;

const FIRST_DATA: &[&str] = &[
    "#innodb_redo",
    "auto.cnf",
    "ibdata1",
    "mysql",
    "mysql.ibd",
    "sys",
    "undo_001",
];
const LISTEN: &str = "/etc/mysql/conf.d/sokmo-listen.cnf";
const SETTINGS: &str = "/etc/mysql/mysql.conf.d/sokmo.cnf";

/// Stands in for apt, dpkg, systemd, gpg and MySQL itself.
struct Server {
    files: RefCell<HashMap<String, String>>,
    packages: RefCell<BTreeMap<String, &'static str>>,
    data: RefCell<BTreeSet<String>>,
    processor: Cell<&'static str>,
    memory: Cell<u64>,
    free: Cell<u64>,
    listens: Cell<&'static str>,
    fingerprint: Cell<&'static str>,
    /// Commands with this text fail.
    broken: Cell<&'static str>,
    /// The process is killed while the package's script makes the first data.
    cut: Cell<bool>,
    runs: Cell<bool>,
    /// What systemd says while it does not run.
    down: Cell<&'static str>,
    root_has_a_password: Cell<bool>,
    component: Cell<bool>,
    apps: Cell<u32>,
    /// What MySQL uses now, from its last start.
    live: RefCell<BTreeMap<String, String>>,
    calls: RefCell<Vec<String>>,
    locks: tempfile::TempDir,
}

impl Server {
    fn new() -> Self {
        let files = [
            ("/usr/lib/os-release", "VERSION_CODENAME=noble\n"),
            ("/var/lib/sokmo/role.json", "\"app\""),
        ];
        Self {
            files: RefCell::new(files.map(|(path, text)| (path.into(), text.into())).into()),
            packages: RefCell::default(),
            data: RefCell::default(),
            processor: Cell::new("amd64\n"),
            memory: Cell::new(3915),
            free: Cell::new(20 << 30),
            listens: Cell::new(""),
            fingerprint: Cell::new(MYSQL.fingerprint),
            broken: Cell::new(""),
            cut: Cell::new(false),
            runs: Cell::new(false),
            down: Cell::new("inactive\n"),
            root_has_a_password: Cell::new(false),
            component: Cell::new(false),
            apps: Cell::new(0),
            live: RefCell::default(),
            calls: RefCell::default(),
            locks: tempfile::tempdir().unwrap(),
        }
    }

    fn install(&self, version: &str) -> Result<()> {
        let php = Php::new(self, Duration::ZERO);
        install(self, &php, DatabaseKind::Mysql, version, &mut None)
    }

    fn installed() -> Self {
        let server = Self::new();
        server.install("9.7").unwrap();
        server.calls.take();
        server
    }

    /// As systemd does it, with the condition of the drop-in.
    fn start(&self) {
        let text = self.file("/etc/systemd/system/mysql.service.d/50-sokmo.conf").unwrap();
        assert!(text.contains(&format!("ConditionPathExists=!{UNFINISHED}\n")));
        if self.file(UNFINISHED).is_some() || self.data.borrow().is_empty() {
            return;
        }
        assert!(self.root_has_a_password.get(), "anybody could be root of the database");
        let read = |path: &str| self.file(path).expect("its settings are there before its first start");
        let mut live = BTreeMap::new();
        for line in (read(LISTEN) + &read(SETTINGS)).lines() {
            if let Some((name, value)) = line.split_once(" = ") {
                live.insert(name.to_owned(), value.to_owned());
            }
        }
        self.live.replace(live);
        self.runs.set(true);
    }

    fn file(&self, path: &str) -> Option<String> {
        self.files.borrow().get(path).cloned()
    }

    fn position(&self, text: &str) -> usize {
        let calls = self.calls.borrow();
        let found = calls.iter().position(|call| call.contains(text));
        found.unwrap_or_else(|| panic!("no {text} in {calls:#?}"))
    }

    fn sql(&self, sql: &str) -> String {
        let live = self.live.borrow();
        let value = |name: &str| live.get(name).cloned().unwrap_or_default();
        if sql.starts_with("SELECT SUBSTRING_INDEX") {
            let version = self.file(MYSQL.source_path).unwrap();
            let version = if version.contains("mysql-8.4-lts") {
                "8.4"
            } else {
                "9.7"
            };
            return format!("{version}\t1\t1\t{}\n", u8::from(self.component.get()));
        }
        if sql == COMPONENT {
            return format!("{}\n", u8::from(self.component.get()));
        }
        if sql.starts_with("INSTALL COMPONENT") {
            assert!(!self.component.replace(true));
            return String::new();
        }
        if sql.starts_with("SELECT @@performance_schema") {
            let measures = u8::from(value("performance_schema") == "ON");
            return format!(
                "{measures}\t0\tstderr\t{}\t{}\t0\n",
                value("tmpdir"),
                value("bind_address")
            );
        }
        if sql.contains("information_schema.schemata") {
            return format!("{}\n", self.apps.get());
        }
        if sql.contains("Threads_connected") {
            return format!(
                "{}\t{}\nThreads_connected\t4\n",
                value("innodb_buffer_pool_size"),
                value("max_connections")
            );
        }
        if let Some(names) = sql.strip_prefix("SELECT ").and_then(|sql| sql.strip_suffix(';')) {
            let names = names.split(", ").map(|name| value(name.trim_start_matches("@@")));
            return names.collect::<Vec<_>>().join("\t") + "\n";
        }
        drop(live);
        for line in sql.lines() {
            let set = line.strip_prefix("SET GLOBAL ").and_then(|line| line.strip_suffix(';'));
            let (name, value) = set.and_then(|set| set.split_once(" = ")).expect(sql);
            self.live.borrow_mut().insert(name.into(), value.into());
        }
        String::new()
    }
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        self.locks.path().into()
    }

    fn records(&self) -> Result<Vec<crate::registry::Record>> {
        Ok(Vec::new())
    }

    fn check_directory(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(match path {
            MYSQLD => !self.packages.borrow().is_empty(),
            path => self.files.borrow().contains_key(path),
        })
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.file(path))
    }

    fn names(&self, folder: &str) -> Result<Vec<String>> {
        assert_eq!(folder, DATA);
        Ok(self.data.borrow().iter().cloned().collect())
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        let verb = if content.is_some() { "write" } else { "remove" };
        self.calls.borrow_mut().push(format!("{verb} {path}"));
        match content {
            Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
            None => self.files.borrow_mut().remove(path),
        };
        Ok(())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        Host::install(self, path, Some(std::str::from_utf8(data)?))
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let call = match program {
            "/usr/bin/timeout" if args.contains(&"/usr/bin/mysql") => {
                assert!(args.contains(&"--no-defaults") && args.contains(&"--protocol=socket"));
                format!("sql {}", std::str::from_utf8(input)?)
            }
            "/usr/bin/dash" => "first data".into(),
            _ => format!("{program} {}", args.join(" ")),
        };
        self.calls.borrow_mut().push(call.clone());
        ensure!(
            self.broken.get().is_empty() || !call.contains(self.broken.get()),
            "broken {call}"
        );
        Ok(match (program, args[0]) {
            ("/usr/bin/timeout", _) if call.starts_with("sql ") => {
                ensure!(self.runs.get(), "MySQL does not run");
                self.sql(std::str::from_utf8(input)?)
            }
            ("/usr/bin/timeout", _) if args.contains(&"--version") => {
                "/usr/sbin/mysqld  Ver 9.7.4 for Linux on x86_64 (MySQL Community Server - GPL)\n".into()
            }
            ("/usr/bin/gpg", _) => {
                assert_eq!(input, MYSQL.key.as_bytes());
                format!("pub:-:4096:1:B7:1:2::-:\nfpr:::::::::{}:\n", self.fingerprint.get())
            }
            ("/usr/bin/dpkg", "--print-architecture") => self.processor.get().into(),
            ("/usr/bin/dpkg-query", _) => {
                let packages = self.packages.borrow();
                let asked = |name: &&String| {
                    args.iter().any(|arg| match arg.split_once('*') {
                        Some((start, rest)) => name.starts_with(start) && name.contains(rest.trim_end_matches('*')),
                        None => arg == name,
                    })
                };
                let found = packages.keys().filter(asked);
                found.map(|name| format!("{name} {}\n", packages[name])).collect()
            }
            ("/usr/bin/ss", _) => self.listens.get().into(),
            ("/usr/bin/cat", "/proc/meminfo") => format!("MemTotal: {} kB\n", self.memory.get() * 1024),
            ("/usr/bin/df", _) => format!("Avail\n{}\n", self.free.get()),
            ("/usr/bin/apt-cache", "policy") | ("/usr/bin/install", "-d") => String::new(),
            ("/usr/bin/find", DATA) => {
                assert!(!self.runs.get());
                self.data.borrow_mut().clear();
                self.root_has_a_password.set(false);
                String::new()
            }
            ("/usr/bin/dash", "-ec") => {
                assert!(self.data.borrow().is_empty() && !self.runs.get());
                self.data
                    .borrow_mut()
                    .extend(FIRST_DATA.iter().map(|name| name.to_string()));
                self.root_has_a_password.set(true);
                String::new()
            }
            (MYSQLD, "--validate-config") => String::new(),
            ("/usr/sbin/nft", _) | (SYSTEMCTL, "daemon-reload" | "disable") => String::new(),
            (SYSTEMCTL, "is-active") => if self.runs.get() { "active\n" } else { self.down.get() }.into(),
            (SYSTEMCTL, "is-enabled") => "enabled\n".into(),
            (SYSTEMCTL, "enable") if args.contains(&MYSQL_UNIT) => {
                self.start();
                String::new()
            }
            (SYSTEMCTL, "restart" | "start") => {
                assert_eq!(args[1], MYSQL_UNIT);
                self.start();
                String::new()
            }
            (SYSTEMCTL, "show") => "/system.slice/mysql.service\n".into(),
            _ => bail!("unexpected {call}"),
        })
    }

    fn packages(&self, program: &str, args: &[&str], _: Hear) -> Result<(bool, String)> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        if !self.broken.get().is_empty() && call.contains(self.broken.get()) {
            return Ok((false, "E: planted".into()));
        }
        let new = args.contains(&MYSQL.package) && !args.contains(&"--download-only");
        if program == APT_GET && new && !self.packages.borrow().contains_key(MYSQL.package) {
            self.packages
                .borrow_mut()
                .insert(MYSQL.package.into(), "half-configured");
        }
        // The package's own script, the first time that dpkg comes to it.
        let waits = self.packages.borrow().get(MYSQL.package) == Some(&"half-configured");
        if waits && (new || args.contains(&"--configure")) {
            if self.data.borrow().is_empty() {
                self.data
                    .borrow_mut()
                    .extend(FIRST_DATA.iter().map(|name| name.to_string()));
                if self.cut.replace(false) {
                    bail!("killed");
                }
                self.root_has_a_password.set(true);
            }
            self.packages.borrow_mut().insert(MYSQL.package.into(), "installed");
            self.start();
        }
        Ok((true, String::new()))
    }
}

fn reason(result: Result<()>) -> JobProblem {
    result.unwrap_err().downcast().expect("a reason from the fixed list")
}

#[test]
fn only_its_own_packages_and_its_own_version_come_from_the_source() {
    let [key, pin, source, apt] = MYSQL.source_files("8.4", "resolute");
    assert!(key.1.starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----\n"));
    assert!(
        pin.1
            .contains("Package: *\nPin: origin repo.mysql.com\nPin-Priority: -1\n")
    );
    assert_eq!(
        source.1,
        "# Managed by the sokmo-agent package.\nTypes: deb\nURIs: https://repo.mysql.com/apt/ubuntu/\n\
         Suites: resolute\nComponents: mysql-8.4-lts\nArchitectures: amd64\n\
         Signed-By: /usr/share/keyrings/sokmo-mysql.asc\n"
    );
    assert!(
        apt.1
            .ends_with("Unattended-Upgrade::Origins-Pattern { \"origin=MySQL,codename=${distro_codename}\"; };\n")
    );
}

#[test]
fn a_new_installation_never_starts_without_its_settings() -> Result<()> {
    for version in ["9.7", "8.4"] {
        let server = Server::new();
        server.install(version)?;
        // The fake starts nothing without them, and nothing whose root has no password.
        assert!(server.runs.get());
        assert_eq!(server.component.get(), version == "9.7");
        assert_eq!(server.file(UNFINISHED), None);
        let package = server.position("install -y --no-remove --no-install-recommends mysql-community-server");
        for earlier in [
            MYSQL.pin_path,
            UNFINISHED,
            STATE,
            LISTEN,
            SETTINGS,
            "write /etc/systemd/system/mysql.service.d/50-sokmo.conf",
        ] {
            assert!(server.position(earlier) < package, "{earlier}");
        }
        assert!(server.position(MYSQL.pin_path) < server.position(MYSQL.source_path));
        assert!(server.position("remove /var/lib/sokmo/database-unfinished") > package);
        let rules = server.file("/etc/systemd/system/sokmo-sites.slice").unwrap();
        assert!(rules.contains("MemoryMax=2283M"), "{rules}");
        assert_eq!(other(&server)?, Some(DatabaseKind::Mysql));
        let unit = server
            .file("/etc/systemd/system/mysql.service.d/50-sokmo.conf")
            .unwrap();
        assert!(unit.ends_with("[Service]\nOOMScoreAdjust=-900\nEnvironment=MALLOC_ARENA_MAX=2\n"));
        assert!(!Program::drop_in_text(7937).contains("ARENA"));
    }
    Ok(())
}

#[test]
fn a_second_installation_changes_nothing() -> Result<()> {
    let server = Server::installed();
    let files = server.files.borrow().clone();
    server.install("9.7")?;
    assert_eq!(*server.files.borrow(), files);
    let calls = server.calls.borrow();
    let changes = |call: &&String| call.contains("apt-get") || call.contains("restart") || call.starts_with("write");
    let changed: Vec<_> = calls.iter().filter(changes).collect();
    assert!(changed.is_empty(), "{changed:?}");
    Ok(())
}

#[test]
fn every_refusal_comes_before_the_first_change() {
    use JobProblem::*;
    let with = |change: &dyn Fn(&Server)| {
        let server = Server::new();
        change(&server);
        server
    };
    let package = |name: &str, state| {
        with(&|server| {
            server.packages.borrow_mut().insert(name.into(), state);
        })
    };
    let there = |kind: &str, version: &str| {
        with(&|server| {
            let text = format!(r#"{{"kind":"{kind}","version":"{version}"}}"#);
            server.files.borrow_mut().insert(STATE.into(), text);
        })
    };
    for (server, problem) in [
        (with(&|server| server.processor.set("arm64\n")), NoPackagesForProcessor),
        (there("mariadb", "12.3"), OtherDatabaseProgram),
        (there("mysql", "8.4"), OtherDatabaseVersion),
        (package("mariadb-server", "installed"), OtherDatabaseProgram),
        (package("mysql-server-8.0", "installed"), ForeignDatabase),
        (package("mysql-community-server", "half-installed"), ForeignDatabase),
        (
            with(&|server| server.data.borrow_mut().extend(["shop".into()])),
            ForeignDatabase,
        ),
        (
            with(&|server| server.listens.set("LISTEN 0 80 127.0.0.1:3306 0.0.0.0:*\n")),
            ForeignDatabase,
        ),
        (with(&|server| server.memory.set(700)), ServerTooSmall),
        (
            with(&|server| {
                server.memory.set(957);
                let role = "/var/lib/sokmo/role.json";
                server.files.borrow_mut().insert(role.into(), "\"app_database\"".into());
            }),
            ServerTooSmall,
        ),
        (with(&|server| server.free.set(1 << 30)), DiskSpace),
    ] {
        let files = server.files.borrow().clone();
        assert_eq!(reason(server.install("9.7")), problem);
        assert_eq!(*server.files.borrow(), files, "{problem:?}");
    }
    // Left by a MySQL that somebody removed.
    package("mysql-server-8.0", "config-files").install("9.7").unwrap();
    assert!(supported(&Server::new(), DatabaseKind::Mariadb).is_err());
    assert!(supported(&Server::new(), DatabaseKind::Mysql).is_ok());

    let server = with(&|server| server.free.set(1 << 30));
    let mut space = None;
    let php = Php::new(&server, Duration::ZERO);
    install(&server, &php, DatabaseKind::Mysql, "9.7", &mut space).unwrap_err();
    assert_eq!(space.map(|space| space.free), Some(1 << 30));
}

#[test]
fn a_source_that_cannot_be_read_leaves_nothing_behind() {
    for (broken, problem) in [
        ("Error-Mode=any", JobProblem::PackageSource),
        ("apt-cache policy", JobProblem::PackageSource),
    ] {
        let server = Server::new();
        let files = server.files.borrow().clone();
        server.broken.set(broken);
        assert_eq!(reason(server.install("9.7")), problem);
        assert_eq!(*server.files.borrow(), files);
    }
    let server = Server::new();
    server.fingerprint.set("0000");
    assert_eq!(reason(server.install("9.7")), JobProblem::WrongKey);
    assert_eq!(server.file(MYSQL.key_path), None);
}

#[test]
fn an_installation_goes_on_after_a_cut_at_every_step() {
    let steps = {
        let server = Server::new();
        server.install("9.7").unwrap();
        let calls = server.calls.take();
        let unique: BTreeSet<String> = calls.into_iter().filter(|call| !call.contains('\n')).collect();
        unique
    };
    assert!(steps.len() > 30, "{steps:#?}");
    for step in steps {
        let server = Server::new();
        server.broken.set(String::leak(step.clone()));
        let _ = server.install("9.7");
        // Someone finishes the packages meanwhile, as unattended-upgrades does, or restarts the server.
        server.broken.set("");
        Php::new(&server, Duration::ZERO).repair().unwrap();
        server
            .install("9.7")
            .unwrap_or_else(|error| panic!("after {step}: {error:#}"));
        assert!(server.runs.get() && server.component.get(), "after {step}");
        assert_eq!(server.file(UNFINISHED), None);
    }
}

#[test]
fn a_try_that_installed_nothing_does_not_choose_the_version() -> Result<()> {
    let server = Server::new();
    server.broken.set("--download-only");
    assert_eq!(reason(server.install("9.7")), JobProblem::PackagesFailed);
    assert_eq!(state(&server)?.unwrap().version, "9.7");
    server.broken.set("");
    server.install("8.4")?;
    assert_eq!(ready(&server)?.unwrap().version, "8.4");

    let server = Server::new();
    server.cut.set(true);
    assert!(server.install("9.7").is_err());
    assert_eq!(reason(server.install("8.4")), JobProblem::OtherDatabaseVersion);
    Ok(())
}

#[test]
fn half_made_data_with_an_open_root_is_never_used() -> Result<()> {
    let server = Server::new();
    server.cut.set(true);
    assert!(server.install("9.7").is_err());
    assert!(!server.root_has_a_password.get() && !server.data.borrow().is_empty());
    // The package now finds data, and believes that all is done.
    Php::new(&server, Duration::ZERO).repair()?;
    assert_eq!(server.packages.borrow()[MYSQL.package], "installed");
    assert!(!server.runs.get());
    assert_eq!(other(&server)?, None, "no site may reach it");
    server.install("9.7")?;
    assert!(server.runs.get());
    server.position("first data");

    // `job finish` clears it before it finishes the packages, so the package makes it itself.
    let server = Server::new();
    server.cut.set(true);
    assert!(server.install("9.7").is_err());
    repair(&server)?;
    Php::new(&server, Duration::ZERO).repair()?;
    assert!(server.root_has_a_password.get() && !server.runs.get());

    // Data that MySQL does not make by itself is never removed.
    let server = Server::new();
    server.cut.set(true);
    assert!(server.install("9.7").is_err());
    server.data.borrow_mut().insert("shop".into());
    assert_eq!(reason(server.install("9.7")), JobProblem::ForeignDatabase);
    assert!(server.data.borrow().contains("shop"));

    // Once it is ready, nothing here can remove its data.
    let server = Server::installed();
    server.runs.set(false);
    server.install("9.7")?;
    assert!(!server.calls.borrow().iter().any(|call| call.contains("find ")));
    Ok(())
}

#[test]
fn the_settings_follow_the_memory_and_the_neighbours() {
    let row = |memory, postgres, sites| {
        let text = mysql_config::Settings::new(memory, postgres, sites).text();
        let value = |name: &str| {
            let line = text
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "));
            line.unwrap().to_owned()
        };
        let mib = |name: &str| value(name).parse::<u64>().unwrap() / 1024 / 1024;
        (
            mib("innodb_buffer_pool_size"),
            mib("innodb_redo_log_capacity"),
            mib("temptable_max_ram"),
            value("max_connections"),
            value("table_open_cache"),
            value("performance_schema"),
        )
    };
    let text = |text: &str| text.to_owned();
    for (memory, postgres, sites, expected) in [
        // Sites beside PostgreSQL.
        (1963, true, true, (128, 192, 16, text("100"), text("512"), text("OFF"))),
        (3915, true, true, (512, 512, 64, text("200"), text("2048"), text("OFF"))),
        (
            7937,
            true,
            true,
            (1280, 1024, 160, text("300"), text("4000"), text("ON")),
        ),
        // Sites whose PostgreSQL is somewhere else.
        (957, false, true, (128, 192, 16, text("100"), text("512"), text("OFF"))),
        (
            3915,
            false,
            true,
            (768, 768, 96, text("200"), text("3072"), text("OFF")),
        ),
        // Only databases.
        (
            1963,
            true,
            false,
            (512, 512, 64, text("150"), text("2048"), text("OFF")),
        ),
        (
            3915,
            true,
            false,
            (1280, 1024, 160, text("350"), text("4000"), text("OFF")),
        ),
    ] {
        assert_eq!(row(memory, postgres, sites), expected, "{memory} {postgres} {sites}");
    }
}

#[test]
fn a_new_agent_changes_settings_without_a_restart() -> Result<()> {
    let server = Server::installed();
    configure(&server)?;
    let quiet = server.calls.take();
    assert!(
        !quiet
            .iter()
            .any(|call| call.contains("SET GLOBAL") || call.contains(" restart "))
    );

    // An app has data here, and the server got smaller.
    server.apps.set(1);
    server.memory.set(1963);
    configure(&server)?;
    let calls = server.calls.take();
    assert!(
        calls
            .iter()
            .any(|call| call.contains("SET GLOBAL innodb_buffer_pool_size = 268435456;"))
    );
    assert!(!calls.iter().any(|call| call.contains(" restart ")));
    assert_eq!(pending(&server)?, Some(false));

    server.memory.set(7937);
    configure(&server)?;
    assert_eq!(
        pending(&server)?,
        Some(true),
        "MySQL measures itself only from its start on"
    );
    assert!(!server.calls.take().iter().any(|call| call.contains(" restart ")));
    restart(&server, DatabaseKind::Mysql)?;
    assert_eq!(pending(&server)?, Some(false));

    // Without an app nobody notices.
    server.apps.set(0);
    server.memory.set(3915);
    configure(&server)?;
    assert!(
        server
            .calls
            .take()
            .iter()
            .any(|call| call.contains(" restart mysql.service"))
    );
    assert_eq!(pending(&server)?, Some(false));

    // An address that another part of Sokmo wrote is what counts, whatever it is.
    let listen = server.file(LISTEN).unwrap().replace("127.0.0.1", "127.0.0.1,10.8.1.4");
    server.files.borrow_mut().insert(LISTEN.into(), listen);
    assert_eq!(pending(&server)?, Some(true));
    Ok(())
}

#[test]
fn refused_settings_are_taken_back() {
    let server = Server::installed();
    let before = server.file(SETTINGS);
    server.memory.set(1963);
    server.broken.set("--validate-config");
    assert!(configure(&server).is_err());
    assert_eq!(server.file(SETTINGS), before);
    assert!(server.runs.get());

    // Files that somebody broke, and MySQL did not start with them.
    server.broken.set("");
    server.runs.set(false);
    server.files.borrow_mut().insert(LISTEN.into(), "[mysqld]\n".into());
    assert!(configure(&server).is_err(), "somebody stopped it");
    server.down.set("activating\n");
    configure(&server).unwrap();
    assert!(server.runs.get());
}

#[test]
fn the_status_never_fails_because_of_one_program() -> Result<()> {
    let server = Server::installed();
    let stat = "anon 200000000\nfile 900000000\nshmem 1000\n";
    server.files.borrow_mut().insert(
        "/sys/fs/cgroup/system.slice/mysql.service/memory.stat".into(),
        stat.into(),
    );
    let ready = DatabaseProgram {
        kind: DatabaseKind::Mysql,
        version: "9.7.4".into(),
        running: true,
        memory_bytes: Some(200_001_000),
        memory_limit_bytes: Some((768 + 224) << 20),
        connections: Some(3),
        max_connections: Some(200),
    };
    assert_eq!(status(&server), std::slice::from_ref(&ready));

    let silent = DatabaseProgram {
        memory_limit_bytes: None,
        connections: None,
        max_connections: None,
        ..ready.clone()
    };
    server.broken.set("sql SELECT");
    assert_eq!(status(&server), std::slice::from_ref(&silent));
    server.broken.set("");
    server.runs.set(false);
    let down = DatabaseProgram {
        running: false,
        memory_bytes: None,
        ..silent
    };
    assert_eq!(status(&server), std::slice::from_ref(&down));

    // PostgreSQL does not answer at all here.
    let role = "/var/lib/sokmo/role.json";
    server.files.borrow_mut().insert(role.into(), "\"app_database\"".into());
    assert_eq!(status(&server), [down]);
    // It is not there before it is complete.
    server.files.borrow_mut().insert(UNFINISHED.into(), String::new());
    assert_eq!(status(&server), []);
    let answer = serde_json::to_string(&[ready])?;
    assert_eq!(serde_json::from_str::<Known<DatabaseProgram>>(&answer)?.len(), 1);
    Ok(())
}
