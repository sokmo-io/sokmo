use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use sokmo_engine::known::Known;

use super::*;
use crate::kept_answers::keep;
use crate::listen::Hear;
use crate::php::APT_GET;

const FIRST_DATA: &[&str] = &[
    "#innodb_redo",
    "#innodb_redo/#ib_redo10",
    "#innodb_redo/#ib_redo11_tmp",
    "#innodb_temp",
    "#innodb_temp/temp_1.ibt",
    "auto.cnf",
    "ibdata1",
    "mysql",
    "mysql.ibd",
    "mysql/general_log.CSM",
    "mysql/general_log.CSV",
    "mysql/general_log_213.sdi",
    "mysql/slow_log_214.sdi",
    "performance_schema",
    "performance_schema/accounts_145.sdi",
    "sys",
    "sys/sys_config.ibd",
    "undo_001",
];
const FIRST_MARIADB: &[&str] = &[
    "aria_log.00000001",
    "aria_log_control",
    "debian-12.3.flag",
    "ib_logfile0",
    "ibdata1",
    "mysql",
    "mysql/db.opt",
    "mysql/global_priv.MAD",
    "mysql/innodb_table_stats.ibd",
    "performance_schema",
    "performance_schema/db.opt",
    "sys",
    "sys/version.frm",
    "sys/x@0024statement_analysis.frm",
    "undo001",
];
const LISTEN: &str = "/etc/mysql/conf.d/sokmo-listen.cnf";
const SETTINGS: &str = "/etc/mysql/mysql.conf.d/sokmo.cnf";

/// What Ubuntu and the packages make. Nothing can be written to another folder before the agent makes it.
const FOLDERS: &[&str] = &[
    "/etc",
    "/etc/apt/apt.conf.d",
    "/etc/apt/preferences.d",
    "/etc/apt/sources.list.d",
    "/etc/systemd/system",
    "/run",
    "/usr/share/keyrings",
    "/var/lib/sokmo",
    "/var/lib/sokmo/sites",
];

/// Stands in for apt, dpkg, systemd, gpg and the program itself.
struct Server {
    /// The one that its packages have.
    program: Cell<&'static Program>,
    files: RefCell<HashMap<String, String>>,
    packages: RefCell<BTreeMap<String, &'static str>>,
    data: RefCell<BTreeSet<String>>,
    /// The path that is a link.
    linked: Cell<&'static str>,
    processor: Cell<&'static str>,
    memory: Cell<u64>,
    free: Cell<u64>,
    listens: Cell<&'static str>,
    fingerprint: Cell<&'static str>,
    /// Commands and changes of files with this text fail.
    broken: Cell<&'static str>,
    creation_timeout: Cell<bool>,
    /// The calls that did, as [`step`] names them.
    broke: RefCell<Vec<String>>,
    /// Only the call with exactly this name fails, and not each that has the text in it.
    exactly: Cell<bool>,
    /// The first failure ends the agent, so nothing after it happens either.
    dies: Cell<bool>,
    /// The installer goes on right after somebody looked at one of its marks.
    passes: Cell<bool>,
    /// It is done right after somebody looked at the last mark.
    finishes: Cell<bool>,
    /// PostgreSQL needs a restart for its new settings.
    postgres_waits: Cell<bool>,
    /// The process is killed while the package's script makes the first data.
    cut: Cell<bool>,
    /// The source with a newer version, which apt would take.
    elsewhere: Cell<&'static str>,
    /// Another source with the same version.
    also: Cell<&'static str>,
    runs: Cell<bool>,
    /// What systemd says while it does not run.
    down: Cell<&'static str>,
    root_has_a_password: Cell<bool>,
    /// Whether what the agent does right after the first start is done.
    component: Cell<bool>,
    apps: Cell<u32>,
    /// Databases by name, and the accounts of sites: user, address, mark, and whether it is locked.
    databases: RefCell<BTreeSet<String>>,
    accounts: RefCell<BTreeMap<(String, String), (String, bool)>>,
    /// Open connections of the site.
    open: RefCell<BTreeSet<u32>>,
    addresses: Cell<&'static str>,
    restarts: Cell<u32>,
    /// What MySQL uses now, from its last start.
    live: RefCell<BTreeMap<String, String>>,
    calls: RefCell<Vec<String>>,
    /// The folders that the agent made. The others are [`FOLDERS`].
    made: RefCell<BTreeSet<String>>,
    /// The user of each question to MySQL.
    users: RefCell<Vec<(String, String)>>,
    /// The site goes away right after the question for its columns, and another one gets its name.
    replaced: Cell<bool>,
    /// How many seconds each question to MySQL may take.
    limits: RefCell<Vec<u64>>,
    locks: tempfile::TempDir,
}

impl Server {
    fn new() -> Self {
        Self::with(&MYSQL)
    }

    fn with(program: &'static Program) -> Self {
        let files = [
            ("/usr/lib/os-release", "VERSION_CODENAME=noble\n"),
            ("/var/lib/sokmo/role.json", "\"app\""),
        ];
        Self {
            program: Cell::new(program),
            files: RefCell::new(files.map(|(path, text)| (path.into(), text.into())).into()),
            packages: RefCell::default(),
            data: RefCell::default(),
            linked: Cell::new(""),
            processor: Cell::new("amd64\n"),
            memory: Cell::new(3915),
            free: Cell::new(20 << 30),
            listens: Cell::new(""),
            fingerprint: Cell::new(program.fingerprint),
            broken: Cell::new(""),
            creation_timeout: Cell::new(false),
            broke: RefCell::default(),
            exactly: Cell::new(false),
            dies: Cell::new(false),
            passes: Cell::new(false),
            finishes: Cell::new(false),
            postgres_waits: Cell::new(false),
            cut: Cell::new(false),
            elsewhere: Cell::new(""),
            also: Cell::new(""),
            runs: Cell::new(false),
            down: Cell::new("inactive\n"),
            root_has_a_password: Cell::new(false),
            component: Cell::new(false),
            apps: Cell::new(0),
            databases: RefCell::default(),
            accounts: RefCell::default(),
            open: RefCell::default(),
            addresses: Cell::new("127.0.0.1 10.8.2.8 203.0.113.9"),
            restarts: Cell::new(0),
            live: RefCell::default(),
            calls: RefCell::default(),
            made: RefCell::default(),
            users: RefCell::default(),
            replaced: Cell::new(false),
            limits: RefCell::default(),
            locks: tempfile::tempdir().unwrap(),
        }
    }

    fn install(&self, version: &str) -> Result<()> {
        let php = Php::new(self, Duration::ZERO);
        install(self, &php, self.program.get().kind, version, &mut None)
    }

    fn installed() -> Self {
        Self::installed_with(&MYSQL)
    }

    fn installed_with(program: &'static Program) -> Self {
        let server = Self::with(program);
        server.install(program.kind.suggested()).unwrap();
        server.calls.take();
        server
    }

    /// As systemd does it, with the condition of the drop-in.
    fn start(&self) {
        let program = self.program.get();
        let text = self.file(&program.drop_in_path()).unwrap();
        assert!(text.contains(&format!("ConditionPathExists=!{UNFINISHED}\n")));
        if self.file(UNFINISHED).is_some() || self.data.borrow().is_empty() {
            return;
        }
        assert!(self.root_has_a_password.get(), "anybody could be root of the database");
        if text.contains("ExecStartPre=-+/usr/sbin/sokmo-agent database listen\n") {
            listen::refresh(self).unwrap();
        }
        let read = |path: &str| self.file(path).expect("its settings are there before its first start");
        let mut live = BTreeMap::new();
        for line in (read(program.listen) + &read(program.settings)).lines() {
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
            let version = self.file(self.program.get().source_path).unwrap();
            if self.mariadb() {
                let version = if version.contains("/11.8/") { "11.8" } else { "12.3" };
                let users = if self.component.get() { "1\t1" } else { "0\t2" };
                return format!("{version}\t{users}\n");
            }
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
        if sql == ONLY_ROOT {
            assert!(self.mariadb());
            self.component.set(true);
            return String::new();
        }
        if sql.starts_with("INSTALL COMPONENT") {
            assert!(!self.component.replace(true));
            return String::new();
        }
        if sql.starts_with("SELECT @@performance_schema") {
            let measures = u8::from(value("performance_schema") == "ON");
            if self.mariadb() {
                return format!(
                    "{measures}\t0\t0\t{}\t{}\t{}\t{}\t{}\t{}\t1\n",
                    value("tmpdir"),
                    value("aria_pagecache_buffer_size"),
                    value("bind_address"),
                    value("ssl_ca"),
                    value("ssl_cert"),
                    value("ssl_key")
                );
            }
            return format!(
                "{measures}\t0\tstderr\t{}\t{}\t0\t1\n",
                value("tmpdir"),
                value("bind_address")
            );
        }
        if let Some(answer) = self.sites(sql) {
            return answer;
        }
        if sql.contains("information_schema.tables") {
            return format!("{}\n", self.apps.get());
        }
        if sql.contains("Threads_connected") {
            let aria = if sql.contains("@@aria_pagecache_buffer_size") {
                format!("\t{}", value("aria_pagecache_buffer_size"))
            } else {
                String::new()
            };
            return format!(
                "{}\t{}{aria}\nThreads_connected\t4\n",
                value("innodb_buffer_pool_size"),
                value("max_connections")
            );
        }
        if let Some(names) = sql.strip_prefix("SELECT ").and_then(|sql| sql.strip_suffix(';')) {
            let names = names.split(", ").map(|name| value(name.trim_start_matches("@@")));
            return names.collect::<Vec<_>>().join("\t") + "\n";
        }
        drop(live);
        let reload = if self.mariadb() {
            "FLUSH SSL;"
        } else {
            "ALTER INSTANCE RELOAD TLS;"
        };
        for line in sql.lines().filter(|line| *line != reload) {
            let set = line.strip_prefix("SET GLOBAL ").and_then(|line| line.strip_suffix(';'));
            let (name, value) = set.and_then(|set| set.split_once(" = ")).expect(sql);
            self.live
                .borrow_mut()
                .insert(name.into(), value.trim_matches('\'').into());
        }
        String::new()
    }

    /// What MySQL does with the statements for a site, as far as these tests look at it.
    fn sites(&self, sql: &str) -> Option<String> {
        if sql.starts_with("SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = 'shop'") {
            return Some(u8::from(self.databases.borrow().contains("shop")).to_string());
        }
        let accounts = if self.mariadb() {
            "mysql.global_priv WHERE user = '"
        } else {
            "mysql.user WHERE user = '"
        };
        if let Some((_, rest)) = sql.split_once(accounts) {
            let name = rest.split('\'').next().unwrap();
            let database = self
                .databases
                .borrow()
                .contains(name)
                .then(|| "database\t\t\n".to_owned());
            let accounts = self.accounts.borrow();
            let accounts = accounts
                .iter()
                .filter(|((user, _), _)| user == name)
                .map(|((_, host), (mark, _))| format!("account\t{host}\t{mark}\n"));
            return Some(database.into_iter().chain(accounts).collect());
        }
        if sql.contains("FROM information_schema.columns") {
            if self.replaced.get() {
                for (mark, _) in self.accounts.borrow_mut().values_mut() {
                    *mark = mark.replace("owner-shop", "owner-b");
                }
            }
            let columns = [
                "id\tbigint",
                "uuid\tvarchar",
                "queue\tvarchar",
                "payload\tlongtext",
                "exception\tlongtext",
                "failed_at\ttimestamp",
            ];
            return Some(columns.map(|column| format!("failed_jobs\t{column}\n")).concat());
        }
        if sql.contains("SELECT JSON_OBJECT('error'") {
            return Some("{\"error\": \"Order 9 is gone\\nStack trace:\\n#0 main\"}\n".into());
        }
        if sql.contains("SELECT JSON_OBJECT('job_id'") {
            let (job, times, oldest) = if sql.contains("WHERE id BETWEEN 9 AND 9") {
                ("\"68ed8953-8ac5-4cd1-8df8-294d483a3d73\"", 1, 9)
            } else {
                ("null", 2, 4)
            };
            let row = format!(
                "{{\"job_id\": {job}, \"head\": \"Order 9 is gone\", \"rest\": \"\", \"name\": \"SendReceipt\",
                \"queue\": \"mail\", \"connection\": null, \"times\": {times}, \"first\": \"2026-12-01T08:00:00+00:00\",
                \"last\": \"2026-12-01T09:00:00+00:00\", \"oldest\": {oldest}, \"newest\": 9}}"
            );
            return Some(row.replace('\n', "") + "\n");
        }
        if sql.starts_with("SELECT id FROM information_schema.processlist") {
            return Some(self.open.borrow().iter().map(|id| format!("{id}\n")).collect());
        }
        if let Some(id) = sql.strip_prefix("KILL ") {
            self.open
                .borrow_mut()
                .remove(&id.trim_end_matches(';').parse().unwrap());
            return Some(String::new());
        }
        let sizes = if self.mariadb() {
            "SELECT schema_name, "
        } else {
            "SET SESSION information_schema_stats_expiry"
        };
        if sql.starts_with(sizes) {
            let names = self.databases.borrow();
            return Some(names.iter().map(|name| format!("{name}\t4096\n")).collect());
        }
        if !["CREATE USER", "ALTER USER", "DROP "]
            .iter()
            .any(|start| sql.starts_with(start))
        {
            return None;
        }
        for line in sql.lines() {
            let words: Vec<_> = line.split(['\'', '`']).collect();
            if line.starts_with("CREATE DATABASE") {
                self.databases.borrow_mut().insert(words[1].into());
            } else if line.starts_with("DROP DATABASE") {
                assert!(self.open.borrow().is_empty(), "MySQL would wait for them");
                self.databases.borrow_mut().remove(words[1]);
            } else if !line.starts_with("GRANT") {
                let account = (words[1].to_owned(), words[3].to_owned());
                let mut accounts = self.accounts.borrow_mut();
                if line.starts_with("CREATE USER") {
                    let mark = words[words.len() - 2].to_owned();
                    accounts.entry(account).or_insert((mark, true));
                } else if line.starts_with("DROP USER") {
                    accounts.remove(&account);
                } else {
                    accounts.get_mut(&account).unwrap().1 = line.contains("ACCOUNT LOCK");
                }
            }
        }
        Some(String::new())
    }

    fn grant_sql(&self, sql: &str) -> Result<()> {
        if !sql.starts_with("CREATE USER") || !sql.contains("CREATE DATABASE") {
            return Ok(());
        }
        if self.creation_timeout.get() {
            return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
        }
        let step = self.broken.get();
        if !step.is_empty()
            && let Some((done, _)) = sql.split_once(step)
        {
            if let Some((complete, _)) = done.rsplit_once('\n') {
                self.sites(complete).unwrap();
            }
            if step == "CREATE DATABASE" {
                self.runs.set(false);
            }
            bail!("Statement failed");
        }
        Ok(())
    }

    fn make_data(&self) {
        let names = if self.mariadb() { FIRST_MARIADB } else { FIRST_DATA };
        self.data.borrow_mut().extend(names.iter().map(|name| name.to_string()));
    }

    fn mariadb(&self) -> bool {
        self.program.get().kind == DatabaseKind::Mariadb
    }

    fn accounts(&self) -> Vec<String> {
        let accounts = self.accounts.borrow();
        let text = |((user, host), (_, locked)): (&(String, String), &(String, bool))| {
            format!("{user}@{host}{}", if *locked { " locked" } else { "" })
        };
        accounts.iter().map(text).collect()
    }

    /// Writes the call down, and lets it fail when a test wants that.
    fn call(&self, call: &str) -> Result<()> {
        self.calls.borrow_mut().push(call.to_owned());
        let broken = self.broken.get();
        let hit = if self.exactly.get() {
            step(call) == broken
        } else {
            !broken.is_empty() && call.contains(broken)
        };
        if hit {
            self.broke.borrow_mut().push(step(call).to_owned());
        } else if !self.dies.get() || self.broke.borrow().is_empty() {
            return Ok(());
        }
        bail!("broken {call}")
    }

    fn called(&self, text: &str) -> usize {
        self.calls.borrow().iter().filter(|call| call.contains(text)).count()
    }
}

impl Host for Server {
    fn now(&self) -> Result<u64> {
        Ok(1_798_531_200) // 29 Dec 2026, 08:00 UTC
    }

    fn send_certificate(&self, pem: &str) -> Result<()> {
        assert_eq!(pem, "the authority");
        self.call("send certificate")
    }

    fn lock_dir(&self) -> PathBuf {
        self.locks.path().into()
    }

    fn records(&self) -> Result<Vec<crate::registry::Record>> {
        self.entries()?.into_iter().map(|(_, record)| record).collect()
    }

    fn entries(&self) -> Result<Vec<(String, Result<crate::registry::Record>)>> {
        crate::tests::three_entries(self)
    }

    fn check_directory(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn exists(&self, path: &str) -> Result<bool> {
        let there = match path {
            path if path == self.program.get().server => !self.packages.borrow().is_empty(),
            path => self.files.borrow().contains_key(path),
        };
        if [UNFINISHED, STARTED].contains(&path) && self.passes.replace(false) {
            self.files.borrow_mut().insert(STARTED.into(), String::new());
            self.files.borrow_mut().remove(UNFINISHED);
        }
        if path == STARTED && self.finishes.replace(false) {
            self.files.borrow_mut().remove(STARTED);
        }
        Ok(there)
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.file(path))
    }

    fn config_start(&self, path: &str, _: u64) -> Result<Option<String>> {
        self.config(path)
    }

    fn hand_over(&self, address: IpAddr, port: u16, source: IpAddr, word: &str, _: Duration) -> Result<bool> {
        let call = format!("hand over {word} to {source} on {address} {port}");
        self.call(&call)?;
        Ok(self.apps.get() == 0)
    }

    fn names(&self, folder: &str) -> Result<Vec<String>> {
        let data = self.data.borrow();
        let inside = data.iter().filter_map(|path| match folder.strip_prefix(DATA)? {
            "" => Some(path.as_str()),
            folder => path.strip_prefix(&folder[1..])?.strip_prefix('/'),
        });
        Ok(inside.filter(|name| !name.contains('/')).map(str::to_owned).collect())
    }

    fn is_plain(&self, path: &str, folder: bool) -> Result<bool> {
        let name = path.strip_prefix(DATA).unwrap().trim_start_matches('/');
        assert_eq!(
            folder,
            name.is_empty() || self.program.get().first_data.folders.contains(&name),
            "{path}"
        );
        Ok(path != self.linked.get())
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        let verb = if content.is_some() { "write" } else { "remove" };
        self.call(&format!("{verb} {path}"))?;
        if path == self.program.get().drop_in_path() && self.file(UNFINISHED).is_some() {
            let lock = host::try_lock(self.locks.path().join("sokmo-configure.lock"))?;
            ensure!(lock.is_none(), "{verb} {path} without the configure lock");
        }
        // The count of every five minutes must not come between these two.
        if path.ends_with("/php-memory-left") || (path == STARTED && content.is_none()) {
            let lock = crate::host::try_lock(self.locks.path().join("sokmo-agent.lock"))?;
            ensure!(lock.is_none(), "{verb} {path} without the locks for sites");
        }
        let (folder, _) = path.rsplit_once('/').unwrap();
        ensure!(
            FOLDERS.contains(&folder) || self.made.borrow().contains(folder),
            "No such file or directory: {folder}"
        );
        match content {
            Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
            None => self.files.borrow_mut().remove(path),
        };
        Ok(())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        let text = std::str::from_utf8(data)?;
        if path == "/var/lib/sokmo/databases.json" && text.contains("\"Active\"") {
            self.call("save active grant")?;
        }
        Host::install(self, path, Some(text))
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let call = match program {
            "/usr/bin/timeout" if args.contains(&self.program.get().client) => {
                assert!(args.contains(&"--no-defaults") && args.contains(&"--protocol=socket"));
                for option in ["--skip-print-query-on-error", "--skip-ssl"] {
                    assert_eq!(args.contains(&option), self.mariadb());
                }
                self.limits.borrow_mut().push(args[1].parse()?);
                let user = args.iter().find_map(|arg| arg.strip_prefix("--user=")).unwrap();
                let sql = std::str::from_utf8(input)?;
                self.grant_sql(sql)?;
                self.users.borrow_mut().push((user.into(), sql.into()));
                format!("sql {sql}")
            }
            "/usr/bin/dash" if args[0] == "-ec" => "first data".into(),
            "/usr/bin/dash" => args[2..].join(" "),
            _ => format!("{program} {}", args.join(" ")),
        };
        self.call(&call)?;
        Ok(match (program, args[0]) {
            ("/usr/bin/openssl", "x509") => {
                let date = if input.starts_with(b"certificate for ") {
                    "Dec 29 08:00:00 2028 GMT"
                } else {
                    std::str::from_utf8(input)?
                };
                format!("notAfter={date}\n")
            }
            ("/usr/bin/timeout", _) if call.starts_with("sql ") => {
                ensure!(self.runs.get(), "MySQL does not run");
                self.sql(std::str::from_utf8(input)?)
            }
            ("/usr/bin/timeout", _) if args.contains(&"/usr/lib/postgresql/18/bin/postgres") => {
                "postgres (PostgreSQL) 18.1\n".into()
            }
            ("/usr/bin/timeout", _) if args.contains(&"--version") && self.mariadb() => {
                "/usr/sbin/mariadbd  Ver 12.3.4-MariaDB-ubu2404 for debian-linux-gnu on x86_64 (mariadb.org binary distribution)\n".into()
            }
            ("/usr/bin/timeout", _) if args.contains(&"--version") => {
                "/usr/sbin/mysqld  Ver 9.7.4 for Linux on x86_64 (MySQL Community Server - GPL)\n".into()
            }
            ("/usr/bin/gpg", _) => {
                assert_eq!(input, self.program.get().key.as_bytes());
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
            ("/usr/bin/ss", _) if self.runs.get() => {
                let bound = &self.live.borrow()["bind_address"];
                let lines = bound
                    .split(',')
                    .map(|address| format!("LISTEN 0 151 {address}:3306 0.0.0.0:*\n"));
                lines.collect()
            }
            ("/usr/bin/ss", _) => self.listens.get().into(),
            ("/usr/bin/cat", "/proc/meminfo") => format!("MemTotal: {} kB\n", self.memory.get() * 1024),
            ("/usr/bin/df", _) => format!("Avail\n{}\n", self.free.get()),
            ("/usr/bin/apt-cache", "policy") if args.len() == 1 => String::new(),
            ("/usr/bin/apt-cache", "policy") => {
                assert_eq!(args[1..], [self.program.get().package]);
                let source = self.file(self.program.get().source_path).unwrap();
                let find = |name: &str| source.lines().find_map(|line| line.strip_prefix(name)).unwrap();
                let (uri, suite, component) = (find("URIs: "), find("Suites: "), find("Components: "));
                let uri = uri.trim_end_matches('/');
                let also = match self.also.get() {
                    "" => String::new(),
                    line => format!("        500 {line} amd64 Packages\n"),
                };
                let ours = format!("     1:1.0-1 600\n        600 {uri} {suite}/{component} amd64 Packages\n{also}");
                let (candidate, first) = match self.elsewhere.get() {
                    "" => ("1:1.0-1", String::new()),
                    line => ("1:9.9-1", format!("     1:9.9-1 600\n        600 {line} amd64 Packages\n")),
                };
                format!("{}:\n  Installed: (none)\n  Candidate: {candidate}\n  Version table:\n{first}{ours}", args[1])
            }
            (PROFILES, _) => String::new(),
            ("/usr/bin/install", "-d") => {
                self.made.borrow_mut().insert(args[args.len() - 1].into());
                String::new()
            }
            ("/usr/bin/find", _) => {
                assert!(!self.runs.get() && args.last() == Some(&"-delete"));
                let named = |path: &str| args.contains(&format!("{DATA}/{path}").as_str());
                let mut data = self.data.borrow_mut();
                data.retain(|path| !named(path));
                let left = data.iter().filter_map(|path| path.split_once('/'));
                for (folder, _) in left {
                    ensure!(!named(folder), "Directory not empty");
                }
                drop(data);
                self.root_has_a_password.set(false);
                String::new()
            }
            ("/usr/bin/dash", "-ec") => {
                assert!(self.data.borrow().is_empty() && !self.runs.get());
                assert_eq!(args[1..], [self.program.get().first_data.script, "first-data", args[3]]);
                self.make_data();
                self.root_has_a_password.set(true);
                String::new()
            }
            ("/usr/bin/dash", _) => match args[2] {
                "pg-tls" => {
                    let text = format!("certificate for {}", args[5..].join(" "));
                    let old = self.file(&format!("/var/lib/sokmo/{}.pem", args[4]));
                    if let Some(old) = old.filter(|old| *old != text) {
                        let end = if old.contains("for") { String::new() } else { format!("notAfter={old}\n") };
                        self.files
                            .borrow_mut()
                            .insert(format!("/var/lib/sokmo/{}.old", args[4]), end);
                    }
                    self.files
                        .borrow_mut()
                        .insert("/var/lib/sokmo/pg-ca.pem".into(), "the authority".into());
                    self.files
                        .borrow_mut()
                        .insert(format!("/var/lib/sokmo/{}.pem", args[4]), text);
                    "done\n".into()
                }
                "mysql-tls" => {
                    let new = self.file("/var/lib/sokmo/mysql-server.pem");
                    let mut files = self.files.borrow_mut();
                    for name in ["ca.pem", "server.key"] {
                        files.insert(format!("{}/{name}", args[4]), "its copy".into());
                    }
                    let old = files.insert(format!("{}/server.pem", args[4]), new.clone().unwrap());
                    if old == new { "done \n" } else { "done new\n" }.into()
                }
                "mysql-check" => {
                    assert_eq!(self.live.borrow()["ssl_key"], "/etc/mysql/sokmo-tls/server.key");
                    assert!(self.file("/var/lib/sokmo/mysql-server.pem").unwrap().contains(args[3]));
                    String::new()
                }
                other => bail!("unexpected {other}"),
            },
            ("/usr/sbin/ip", "-json") => {
                let addresses = self.addresses.get().split(' ');
                let addresses: Vec<_> = addresses.map(|ip| serde_json::json!({ "local": ip })).collect();
                serde_json::json!([{ "ifname": "eth0", "addr_info": addresses }]).to_string()
            }
            ("/usr/bin/pg_lsclusters", _) if self.file(PG_STATS).is_some() => "18 main 5432 online postgres /data\n".into(),
            ("/usr/bin/pg_ctlcluster", _) => String::new(),
            ("/usr/sbin/runuser", _) if args.contains(&"pg-config") => {
                let path = format!("{}/{}", args[7], args[9]);
                match args[8] {
                    "read" => return Ok(self.file(&path).map(|text| format!("+{text}")).unwrap_or_default()),
                    "write" => self.files.borrow_mut().insert(path, String::from_utf8(input.to_vec())?),
                    _ => self.files.borrow_mut().remove(&path),
                };
                String::new()
            }
            ("/usr/sbin/runuser", _) if args.contains(&"pg-pair") => "ok\n".into(),
            ("/usr/sbin/runuser", _) if args.contains(&"-C") => "pg_stat_statements\n".into(),
            ("/usr/sbin/runuser", _) if call.contains("pending_restart") => {
                if self.postgres_waits.get() { "t\n" } else { "f\n" }.into()
            }
            ("/usr/sbin/runuser", "-u") => {
                assert_eq!(input, b"SHOW listen_addresses;");
                "localhost,10.8.2.8\n".into()
            }
            ("/usr/sbin/ufw", "status") => "Status: active\n".into(),
            ("/usr/sbin/ufw", _) => String::new(),
            (server, _) if server == self.program.get().server => {
                assert_eq!(args, self.program.get().check);
                String::new()
            }
            ("/usr/sbin/nft", _) | (SYSTEMCTL, "daemon-reload" | "disable") => String::new(),
            (SYSTEMCTL, "is-active") => if self.runs.get() { "active\n" } else { self.down.get() }.into(),
            (SYSTEMCTL, "is-enabled") => "enabled\n".into(),
            (SYSTEMCTL, "enable") if args.contains(&self.program.get().unit) => {
                self.start();
                String::new()
            }
            (SYSTEMCTL, "enable") if args[1..] == ["--now", "sokmo-openings.timer"] => String::new(),
            (SYSTEMCTL, "reset-failed") => String::new(),
            (SYSTEMCTL, "restart" | "start") => {
                assert_eq!(args[1], self.program.get().unit);
                // One that starts already is only waited for.
                let waits = args[0] == "start" && !self.runs.get() && self.down.get() == "activating\n";
                let before = self.calls.borrow().iter().rev().nth(1).cloned();
                let cleared = before == Some(format!("/usr/bin/systemctl reset-failed {}", args[1]));
                assert!(cleared || waits, "{before:?}");
                self.restarts.set(self.restarts.get() + 1);
                self.start();
                String::new()
            }
            (SYSTEMCTL, "show") => format!("/system.slice/{}\n", args.last().unwrap()),
            ("/usr/bin/timeout", _) if args.contains(&"/usr/bin/pg_lsclusters") && self.file(PG_STATS).is_some() => {
                "18 main 5432 down postgres /data\n".into()
            }
            _ => bail!("unexpected {call}"),
        })
    }

    fn packages(&self, program: &str, args: &[&str], _: Hear) -> Result<(bool, String)> {
        let call = format!("{program} {}", args.join(" "));
        let lock = host::try_lock(self.locks.path().join("sokmo-configure.lock"))?;
        ensure!(lock.is_some(), "configure cannot run during {call}");
        drop(lock);
        if self.call(&call).is_err() {
            return Ok((false, "E: planted".into()));
        }
        let package = self.program.get().package;
        let new = args.contains(&package) && !args.contains(&"--download-only");
        if program == APT_GET && new && !self.packages.borrow().contains_key(package) {
            self.packages.borrow_mut().insert(package.into(), "half-configured");
        }
        // The package's own script, the first time that dpkg comes to it.
        let waits = self.packages.borrow().get(package) == Some(&"half-configured");
        if waits && (new || args.contains(&"--configure")) {
            if self.data.borrow().is_empty() {
                self.make_data();
                if self.cut.replace(false) {
                    bail!("killed");
                }
                self.root_has_a_password.set(true);
            }
            self.packages.borrow_mut().insert(package.into(), "installed");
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
        assert!(unit.contains(DATABASE_LIMIT));
        assert!(unit.ends_with(&format!(
            "[Service]\n{DATABASE_PAUSES}{STOP_CLEARS_TRIES}OOMScoreAdjust=-900\nEnvironment=MALLOC_ARENA_MAX=2\n"
        )));
        // The package's own rule has no try after a mistake in the files.
        assert!(!unit.contains("\nRestart=") && !unit.contains("RestartPreventExitStatus"));
        assert!(server.position("reset-failed mysql.service") < server.position("enable --now mysql.service"));
        assert!(!drop_in_text(7937, false).contains("ARENA"));
        assert!(
            !unit.contains("network-online") && drop_in_text(7937, true).contains("\nAfter=network-online.target\n")
        );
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
fn a_cut_right_after_the_installation_leaves_word_to_share_the_memory() {
    let server = Server::new();
    server.install("9.7").unwrap();
    let mark = "/var/lib/sokmo/php-memory-left";
    let calls = server.calls.borrow();
    let at = |text: String| calls.iter().position(|call| *call == text);
    let first = at(format!("write {mark}"));
    assert!(first.is_some() && first < at(format!("remove {STARTED}")), "{calls:#?}");
    assert_eq!(server.file(mark), None, "all is done");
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
    assert!(supported(&Server::new(), DatabaseKind::Postgresql).is_err());
    assert!(supported(&Server::new(), DatabaseKind::Mariadb).is_ok());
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

/// A call without the folder of the key, which has another name each time.
fn step(call: &str) -> &str {
    call.split_once(" --homedir ").map_or(call, |(start, _)| start)
}

#[test]
fn an_installation_goes_on_after_a_cut_at_every_step() {
    for program in [&MYSQL, &MARIADB] {
        let version = program.kind.suggested();
        let steps = {
            let server = Server::with(program);
            server.install(version).unwrap();
            let calls = server.calls.take();
            let unique: BTreeSet<String> = calls
                .iter()
                .map(|call| step(call).to_owned())
                .filter(|call| !call.contains('\n'))
                .collect();
            unique
        };
        assert!(steps.len() > 30, "{steps:#?}");
        for mark in [UNFINISHED, STARTED] {
            for verb in ["write", "remove"] {
                assert!(steps.contains(&format!("{verb} {mark}")), "{steps:#?}");
            }
        }
        // One step fails and the agent takes back what it can, or the power fails there.
        for (step, dies) in steps.iter().flat_map(|step| [(step, false), (step, true)]) {
            let server = Server::with(program);
            server.exactly.set(true);
            server.broken.set(String::leak(step.clone()));
            server.dies.set(dies);
            let _ = server.install(version);
            assert_eq!(server.broke.borrow().first(), Some(step));
            if !(server.runs.get() && server.component.get()) {
                assert_eq!(other(&server).unwrap(), None, "after {step}");
            }
            // Someone finishes the packages meanwhile, as unattended-upgrades does, or restarts the server.
            server.exactly.set(false);
            server.broken.set("");
            server.dies.set(false);
            Php::new(&server, Duration::ZERO).repair().unwrap();
            server
                .install(version)
                .unwrap_or_else(|error| panic!("after {step}: {error:#}"));
            assert!(server.runs.get() && server.component.get(), "after {step}");
            assert_eq!((server.file(UNFINISHED), server.file(STARTED)), (None, None));
            assert_eq!(other(&server).unwrap(), Some(program.kind), "after {step}");
        }
    }
}

/// The power fails after the first start, or the program does not take the last statements.
#[test]
fn a_program_is_not_there_for_sites_before_it_is_finished() -> Result<()> {
    for (program, last) in [
        (&MARIADB, "DROP USER IF EXISTS 'mysql'"),
        (&MYSQL, "INSTALL COMPONENT"),
        (&MYSQL, "enable --now"),
    ] {
        let version = program.kind.suggested();
        let server = Server::with(program);
        server.broken.set(last);
        assert!(server.install(version).is_err());
        assert_eq!(server.runs.get(), last != "enable --now");
        assert!(!server.component.get());
        assert_eq!(other(&server)?, None, "{last}");
        assert!(programs(&server)?.is_empty());
        assert_eq!(there(&server)?, Some(program.kind));

        // The next run of the agent does the same, and the data stays.
        let data = server.data.borrow().clone();
        let _locks = host::site_locks(&server)?;
        assert!(configure(&server).is_err());
        assert_eq!(other(&server)?, None);
        server.broken.set("");
        configure(&server)?;
        assert!(server.runs.get() && server.component.get());
        assert_eq!(other(&server)?, Some(program.kind));
        assert_eq!(server.file(STARTED), None);
        assert_eq!(*server.data.borrow(), data);
        let rules = server.file("/etc/systemd/system/sokmo-sites.slice").unwrap();
        assert!(
            rules.contains("MemoryMax=2283M") || program.kind == DatabaseKind::Mariadb,
            "{rules}"
        );
    }
    Ok(())
}

/// Two sources of the same maker, such as one that was left from an earlier setup.
#[test]
fn a_package_of_another_version_is_never_installed() -> Result<()> {
    for (program, version, elsewhere) in [
        (&MARIADB, "11.8", "https://deb.mariadb.org/12.3/ubuntu noble/main"),
        (&MARIADB, "11.8", "http://archive.ubuntu.com/ubuntu noble/universe"),
        (&MYSQL, "8.4", "http://repo.mysql.com/apt/ubuntu noble/mysql-9.7-lts"),
    ] {
        let server = Server::with(program);
        server.elsewhere.set(elsewhere);
        let files = server.files.borrow().clone();
        assert_eq!(reason(server.install(version)), JobProblem::PackageSource);
        assert_eq!(*server.files.borrow(), files, "{elsewhere}");
        assert_eq!(server.called(" install -y"), 0);
        server.elsewhere.set("");
        server.install(version)?;
    }
    Ok(())
}

/// Nobody knows from which of the two apt would take it.
#[test]
fn a_package_that_another_source_has_too_is_never_installed() -> Result<()> {
    for (program, also) in [
        (&MARIADB, "https://mirror.example.com/mariadb/12.3/ubuntu noble/main"),
        (&MARIADB, "https://deb.mariadb.org/12.3/ubuntu jammy/main"),
        (&MYSQL, "https://mirror.example.com/apt/ubuntu noble/mysql-9.7-lts"),
        (&MARIADB, "file:/srv/packages noble/main"),
        (&MYSQL, "copy:/srv/packages ./"),
    ] {
        let version = program.kind.suggested();
        let server = Server::with(program);
        server.also.set(also);
        let files = server.files.borrow().clone();
        assert_eq!(reason(server.install(version)), JobProblem::PackageSource, "{also}");
        assert_eq!(*server.files.borrow(), files, "{also}");
        // The same source twice, as when somebody wrote it down before Sokmo.
        let ours = server.program.get().source_files(version, "noble")[2].1.clone();
        let uri = ours.lines().find_map(|line| line.strip_prefix("URIs: ")).unwrap();
        let component = ours.lines().find_map(|line| line.strip_prefix("Components: ")).unwrap();
        let twice = format!("{} noble/{component}", uri.trim_end_matches('/'));
        server.also.set(String::leak(twice));
        server.install(version)?;
    }
    Ok(())
}

const NIGHTLY: &str = "/etc/apt/apt.conf.d/51-sokmo-keep-database";

/// As the setup of a server writes it.
fn nightly(families: &[&str]) -> String {
    let title = "// Managed by Sokmo. The database that was here before Sokmo stays as it is.\n";
    let line = |family: &&str| format!("Unattended-Upgrade::Package-Blacklist:: \"^{family}\";\n");
    title.to_owned() + &families.iter().map(line).collect::<String>()
}

#[test]
fn a_database_of_sokmo_gets_its_nightly_updates_also_where_an_old_one_got_none() -> Result<()> {
    for (program, family) in [(&MYSQL, "mysql"), (&MARIADB, "mariadb")] {
        let version = program.kind.suggested();
        let with = |server: &Server, families: &[&str]| {
            server.files.borrow_mut().insert(NIGHTLY.into(), nightly(families));
        };
        let server = Server::with(program);
        with(&server, &[family, "percona", "postgresql"]);
        // Nothing of Sokmo is there after this, so the old rule stays.
        for broken in ["apt-cache policy", "--download-only"] {
            server.broken.set(broken);
            assert!(server.install(version).is_err());
            assert_eq!(
                server.file(NIGHTLY),
                Some(nightly(&[family, "percona", "postgresql"])),
                "{broken}"
            );
        }
        server.broken.set("");
        server.install(version)?;
        assert_eq!(server.file(NIGHTLY), Some(nightly(&["percona", "postgresql"])));

        // An older agent left it, and the panel asks for the same installation again.
        with(&server, &[family, "postgresql"]);
        server.calls.take();
        server.install(version)?;
        assert_eq!(server.called("apt-get"), 0);
        assert_eq!(server.file(NIGHTLY), Some(nightly(&["postgresql"])));
        with(&server, &[family, "postgresql"]);
        configure(&server)?;
        assert_eq!(server.file(NIGHTLY), Some(nightly(&["postgresql"])));
        with(&server, &[family]);
        configure(&server)?;
        assert_eq!(server.file(NIGHTLY), None);
        configure(&server)?;
        assert_eq!(server.file(NIGHTLY), None);
    }
    Ok(())
}

/// Agents before 0.17.0 wrote nothing down between the first start and this last step.
#[test]
fn a_new_agent_adds_what_an_older_one_left_out() -> Result<()> {
    let server = Server::installed();
    server.component.set(false);
    configure(&server)?;
    assert!(server.component.get());
    server.calls.take();
    configure(&server)?;
    assert_eq!(server.called("INSTALL COMPONENT"), 0);

    // MySQL 8.4 has the functions itself.
    let server = Server::new();
    server.install("8.4")?;
    server.calls.take();
    configure(&server)?;
    assert_eq!((server.called("component"), server.component.get()), (0, false));
    Ok(())
}

/// `database status` waits for no lock, so the installer goes on while it reads.
#[test]
fn a_look_between_two_steps_finds_no_program_that_is_not_finished() -> Result<()> {
    for program in [&MYSQL, &MARIADB] {
        let server = Server::with(program);
        server.broken.set("--download-only");
        assert!(server.install(program.kind.suggested()).is_err());
        assert!(server.file(UNFINISHED).is_some());
        server.passes.set(true);
        assert_eq!(other(&server)?, None);
        assert!(!server.passes.get() && server.file(STARTED).is_some());
        assert_eq!(other(&server)?, None);
    }
    Ok(())
}

#[test]
fn a_refused_switch_leaves_the_files_of_the_first_try() -> Result<()> {
    for (first, second) in [(&MYSQL, &MARIADB), (&MARIADB, &MYSQL)] {
        let server = Server::with(first);
        server.broken.set("--download-only");
        assert!(server.install(first.kind.suggested()).is_err());
        let files = server.files.borrow().clone();
        assert!(files.contains_key(&first.drop_in_path()));
        server.program.set(second);
        server.fingerprint.set(second.fingerprint);
        server.broken.set("apt-cache policy");
        assert_eq!(
            reason(server.install(second.kind.suggested())),
            JobProblem::PackageSource
        );
        assert_eq!(*server.files.borrow(), files, "{:?}", second.kind);

        // One file can no longer be written, not even as it was. All others come back.
        let stuck = second.apt_path;
        server.broken.set(stuck);
        let error = server.install(second.kind.suggested()).unwrap_err();
        assert!(format!("{error:#}").contains(stuck), "{error:#}");
        assert_eq!(*server.files.borrow(), files, "{:?}", second.kind);
    }
    Ok(())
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

/// The panel offers nothing that [`refuse`] would not take.
#[test]
fn the_status_names_an_installation_that_binds_the_server() -> Result<()> {
    let said = |server: &Server| answer(server).unwrap();
    for program in [&MYSQL, &MARIADB] {
        let (kind, version) = (program.kind, program.kind.suggested());
        let half = serde_json::json!([{ "kind": kind, "version": version, "unfinished": true }]);
        // Without a package the next try is free.
        let server = Server::with(program);
        assert_eq!(said(&server), serde_json::json!([]));
        server.broken.set("--download-only");
        assert!(server.install(version).is_err());
        assert_eq!(said(&server), serde_json::json!([]), "{kind:?}");
        // The power fails after the packages.
        server.broken.set("");
        server.cut.set(true);
        assert!(server.install(version).is_err());
        assert_eq!(said(&server), half, "{kind:?}");
        keep(&format!("database-status.unfinished-{}", kind.key()), &told(&server)?);
        // An older panel leaves it out, and takes it for nothing that is ready.
        let old: Known<DatabaseProgram> = serde_json::from_value(half.clone())?;
        assert_eq!((old.len(), old.skipped()), (0, 1));

        // It runs, and the last step is missing.
        let server = Server::with(program);
        server.install(version)?;
        assert_eq!(said(&server)[0]["running"], true, "{kind:?}");
        keep(&format!("database-status.{}", kind.key()), &told(&server)?);
        server.files.borrow_mut().insert(STARTED.into(), String::new());
        assert_eq!(said(&server), half, "{kind:?}");
    }
    Ok(())
}

fn programs(server: &Server) -> Result<Vec<DatabaseProgram>> {
    Ok(status(server, ready(server)?))
}

fn answer(server: &Server) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(told(server)?)?)
}

/// The nightly updates and the memory are part of the installation. The panel gives the program to sites
/// when the status has it.
#[test]
fn an_installation_is_unfinished_until_its_last_steps_are_done() -> Result<()> {
    for program in [&MYSQL, &MARIADB] {
        let (kind, version) = (program.kind, program.kind.suggested());
        for (last, dies) in [
            (KEPT_FROM_UPDATES, false),
            (KEPT_FROM_UPDATES, true),
            ("/etc/systemd/system/sokmo-sites.slice", false),
            ("/etc/systemd/system/sokmo-sites.slice", true),
        ] {
            let server = Server::with(program);
            let rule = format!("Unattended-Upgrade::Package-Blacklist:: \"^{}\";\n", kind.key());
            server.files.borrow_mut().insert(KEPT_FROM_UPDATES.into(), rule);
            server.broken.set(last);
            server.dies.set(dies);
            assert!(server.install(version).is_err());
            assert!(server.runs.get() && server.component.get(), "{last}");
            server.broken.set("");
            server.dies.set(false);
            assert_eq!(
                answer(&server)?,
                serde_json::json!([{ "kind": kind, "version": version, "unfinished": true }]),
                "{last}"
            );
            server.install(version)?;
            assert_eq!(answer(&server)?[0]["running"], true, "{last}");
            assert_eq!(server.file(KEPT_FROM_UPDATES), None);
            let slice = server.file("/etc/systemd/system/sokmo-sites.slice").unwrap();
            assert_eq!(
                slice,
                Server::installed_with(program)
                    .file("/etc/systemd/system/sokmo-sites.slice")
                    .unwrap()
            );
        }
    }
    Ok(())
}

/// Only a server with this file has PostgreSQL here.
const PG_STATS: &str = "/usr/lib/postgresql/18/lib/pg_stat_statements.so";

const SHARE: &str = "/etc/postgresql/18/main/conf.d/50-sokmo.conf";
const OLD_SHARE: &str = "shared_buffers = 979MB\n";

fn beside_postgresql(program: &'static Program) -> Server {
    let server = Server::with(program);
    for (path, text) in [
        ("/var/lib/sokmo/role.json", "\"app_database\""),
        (PG_STATS, ""),
        (SHARE, OLD_SHARE),
    ] {
        server.files.borrow_mut().insert(path.into(), text.into());
    }
    server
}

/// PostgreSQL would keep the memory that the new program counts on.
#[test]
fn an_installation_waits_until_postgresql_took_its_new_share() -> Result<()> {
    for program in [&MYSQL, &MARIADB] {
        let version = program.kind.suggested();
        let server = beside_postgresql(program);
        server.broken.set("pg_ctlcluster 18 main reload");
        let error = format!("{:#}", server.install(version).unwrap_err());
        assert!(error.contains("PostgreSQL did not take its new settings"), "{error}");
        assert_eq!(server.file(SHARE).as_deref(), Some(OLD_SHARE));
        assert!(server.file(STARTED).is_some());
        assert_eq!(other(&server)?, None);

        server.broken.set("");
        server.install(version)?;
        assert_ne!(server.file(SHARE).as_deref(), Some(OLD_SHARE));
        assert_eq!(other(&server)?, Some(program.kind));

        // It took them, and a person can choose the moment of the restart.
        let server = beside_postgresql(program);
        server.postgres_waits.set(true);
        server.broken.set("pg_ctlcluster 18 main restart");
        server.install(version)?;
        assert_eq!(server.broke.borrow().len(), 1);
        assert_eq!(other(&server)?, Some(program.kind));
    }
    Ok(())
}

/// The file alone says nothing about what PostgreSQL has read.
#[test]
fn a_new_try_asks_postgresql_again_after_a_cut_before_its_reload() -> Result<()> {
    let server = beside_postgresql(&MARIADB);
    server.broken.set("pg_ctlcluster 18 main reload");
    server.dies.set(true);
    assert!(server.install("12.3").is_err());
    assert_ne!(server.file(SHARE).as_deref(), Some(OLD_SHARE));

    server.dies.set(false);
    assert!(server.install("12.3").is_err());
    assert_eq!(other(&server)?, None);
    server.broken.set("");
    server.install("12.3")?;
    assert_eq!(other(&server)?, Some(DatabaseKind::Mariadb));
    Ok(())
}

#[test]
fn a_disk_that_nobody_can_measure_is_no_failure_of_apt() -> Result<()> {
    let server = beside_postgresql(&MYSQL);
    server.broken.set("df -B1 --output=size");
    let error = format!("{:#}", server.install("9.7").unwrap_err());
    assert!(error.contains("PostgreSQL did not take its new settings"), "{error}");
    assert_eq!(other(&server)?, None);
    Ok(())
}

/// The last step can be done between two looks.
#[test]
fn a_program_that_gets_ready_during_the_answer_is_still_in_it() -> Result<()> {
    let server = Server::installed_with(&MARIADB);
    server.files.borrow_mut().insert(STARTED.into(), String::new());
    server.finishes.set(true);
    let half = serde_json::json!([{ "kind": "mariadb", "version": "12.3", "unfinished": true }]);
    assert_eq!(answer(&server)?, half);
    assert_eq!(answer(&server)?[0]["running"], true);
    Ok(())
}

/// An answer without the entry means that every program is possible.
#[test]
fn the_status_fails_when_nobody_can_say_what_is_unfinished() -> Result<()> {
    let server = Server::new();
    server.cut.set(true);
    assert!(server.install("9.7").is_err());
    server.broken.set("dpkg-query");
    assert!(answer(&server).is_err());
    // One that is complete needs no look at the packages.
    let server = Server::installed();
    server.broken.set("dpkg-query");
    assert_eq!(answer(&server)?[0]["running"], true);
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

    // Data that MySQL does not make by itself is never removed. The last one is no UTF-8.
    for name in [
        "shop",
        "shop.sql",
        "old.data",
        "#mine",
        "mysql.sql",
        "caf\u{fffd}.sql",
        "mysql/shop.sql",
        "mysql/general_log.CSV.gz",
        "sys/shop.ibd",
        "performance_schema/shop.sql",
        "#innodb_redo/shop",
        "#innodb_temp/shop.sql",
        // Nearly a name of MySQL.
        "mysql/general_log_backup.CSV",
        "mysql/general_log_backup.sdi",
        "mysql/slow_log_213.CSV",
        "mysql/shop_213.sdi",
        "performance_schema/shop.sdi",
        "performance_schema/Shop copy_12.sdi",
        "performance_schema/shop_backup_12.sdi",
        "performance_schema/accounts_backup_12.sdi",
        "performance_schema/_12.sdi",
        "#innodb_redo/#ib_redo_backup",
        "#innodb_redo/#ib_redo",
        "#innodb_temp/temp_shop.ibt",
    ] {
        let server = Server::new();
        server.cut.set(true);
        assert!(server.install("9.7").is_err());
        server.data.borrow_mut().insert(name.into());
        let data = server.data.borrow().clone();
        assert_eq!(reason(repair(&server)), JobProblem::ForeignDatabase, "{name}");
        assert_eq!(reason(server.install("9.7")), JobProblem::ForeignDatabase, "{name}");
        assert_eq!(*server.data.borrow(), data, "{name}");
        let path = in_the_way(&server, server.program.get().kind)?.unwrap();
        assert_eq!(path, format!("/var/lib/mysql/{name}"));
    }
    for name in [
        "mysql/general_log.CSM",
        "mysql/general_log_213.sdi",
        "mysql/slow_log.CSV",
        // MySQL cuts the name of the table after 16 characters.
        "performance_schema/events_waits_cur_83.sdi",
        "performance_schema/file_summary_by__100.sdi",
        "performance_schema/global_variable__197.sdi",
        "performance_schema/temporary_accoun_167.sdi",
        "#innodb_redo/#ib_redo0",
        "#innodb_redo/#ib_redo31_tmp",
        "#innodb_temp/temp_10.ibt",
        "sys/sys_config.ibd",
    ] {
        let server = Server::new();
        server.cut.set(true);
        assert!(server.install("9.7").is_err());
        server.data.borrow_mut().insert(name.into());
        assert_eq!(in_the_way(&server, server.program.get().kind)?, None, "{name}");
        server.install("9.7")?;
    }
    // Behind a link is something that a person put elsewhere.
    for path in [DATA, "/var/lib/mysql/sys", "/var/lib/mysql/ibdata1"] {
        let server = Server::new();
        server.cut.set(true);
        assert!(server.install("9.7").is_err());
        server.linked.set(path);
        let data = server.data.borrow().clone();
        assert_eq!(reason(server.install("9.7")), JobProblem::ForeignDatabase, "{path}");
        assert_eq!(*server.data.borrow(), data, "{path}");
        assert_eq!(in_the_way(&server, server.program.get().kind)?.as_deref(), Some(path));
    }
    // Nobody can find a file by a name with a `?` in it, or by half of it.
    let long = format!("/var/lib/mysql/{}.sql", "a".repeat(250));
    assert_eq!(shown(&long), long);
    assert_eq!(shown("caf\u{e9} 'x'\\xff"), "caf\u{e9} 'x'\\xff");
    assert_eq!(shown("a\u{202e}b\u{1b}[2J\n"), "a\\u{202e}b\\u{1b}[2J\\n");

    // Once it is ready, nothing here can remove its data.
    let server = Server::installed();
    server.runs.set(false);
    server.install("9.7")?;
    assert!(!server.calls.borrow().iter().any(|call| call.contains("find ")));
    Ok(())
}

/// With the real program: a folder can become a link after the agent looked at it.
#[test]
fn the_first_data_is_never_removed_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let (data, saved) = (path("data"), path("saved"));
    for folder in [&data, &saved, &path("data/mysql")] {
        std::fs::create_dir(folder).unwrap();
    }
    for file in [
        "data/#ib_16384_0.dblwr",
        "data/mysql/slow_log.CSV",
        "data/mysql/shop.sql",
        "saved/sys_config.ibd",
    ] {
        std::fs::write(path(file), "x").unwrap();
    }
    std::os::unix::fs::symlink(&saved, path("data/sys")).unwrap();
    let remove = |names: &[&str]| {
        let paths: Vec<_> = names.iter().map(|name| path(name)).collect();
        let args = removal(&data, &paths);
        std::process::Command::new("/usr/bin/find").args(args).output().unwrap()
    };
    let there = |name: &str| std::fs::symlink_metadata(path(name)).is_ok();
    remove(&[
        "data/sys/sys_config.ibd",
        "data/#ib_16384_0.dblwr",
        "data/mysql/slow_log.CSV",
    ]);
    assert!(there("saved/sys_config.ibd") && there("data/mysql/shop.sql"));
    assert!(!there("data/#ib_16384_0.dblwr") && !there("data/mysql/slow_log.CSV"));
    // Nor a folder that got something else meanwhile.
    remove(&["data/mysql"]);
    assert!(there("data/mysql/shop.sql"));

    std::os::unix::fs::symlink(&data, path("link")).unwrap();
    let (link, inside) = (path("link"), [path("link/mysql/shop.sql")]);
    std::process::Command::new("/usr/bin/find")
        .args(removal(&link, &inside))
        .output()
        .unwrap();
    assert!(there("data/mysql/shop.sql"));
}

#[test]
fn the_settings_follow_the_memory_and_the_neighbours() {
    let row = |memory, postgres, sites| {
        let text = mysql_config::Settings::new(DatabaseKind::Mysql, memory, postgres, sites, false).text();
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
    server.files.borrow_mut().insert(LISTEN.into(), "[mysqld]\n".into());
    server.down.set("failed\n");
    configure(&server).unwrap();
    assert!(server.runs.get());
}

/// Each start can repair data, and `configure` runs by itself, for example before a deploy.
#[test]
fn configure_gives_no_new_tries_to_mysql_that_ended_them() {
    let server = Server::installed();
    server.runs.set(false);
    server.calls.take();
    server.down.set("failed\n");
    assert!(configure(&server).is_err());
    let calls = server.calls.take();
    for verb in ["reset-failed", " start ", " restart "] {
        assert!(!calls.iter().any(|call| call.contains(verb)), "{verb}: {calls:?}");
    }

    // One that starts slowly is waited for, and the try counts.
    server.down.set("activating\n");
    configure(&server).unwrap();
    assert!(!server.calls.take().iter().any(|call| call.contains("reset-failed")));
}

#[test]
fn a_drop_in_that_systemd_never_loaded_is_loaded_by_the_next_run() -> Result<()> {
    let server = Server::installed();
    configure(&server)?;
    let reloads = |server: &Server| {
        let calls = server.calls.take();
        calls.iter().filter(|call| call.contains("daemon-reload")).count()
    };
    server.calls.take();
    configure(&server)?;
    assert_eq!(reloads(&server), 0);
    let mark = "/var/lib/sokmo/systemd-loading";
    server.files.borrow_mut().insert(mark.into(), String::new());
    configure(&server)?;
    assert_eq!(reloads(&server), 1);
    assert!(server.file(mark).is_none());
    Ok(())
}

#[test]
fn the_status_counts_only_the_four_panel_services_and_needs_every_reading() -> Result<()> {
    let server = Server::installed();
    let put = |path: &str, text: &str| server.files.borrow_mut().insert(path.into(), text.into());
    put("/var/lib/sokmo/role.json", r#""app_database""#);
    put(PG_STATS, "");
    assert_eq!(answer(&server)?[0]["kind"], "postgresql");
    assert!(answer(&server)?[0].get("panel_memory_bytes").is_none());

    let stat = |unit: &str| format!("/sys/fs/cgroup/system.slice/sokmo-{unit}.service/memory.stat");
    for (unit, megabytes) in [
        ("web", 5),
        ("worker", 11),
        ("maintenance", 23),
        ("background", 41),
        ("agent", 47),
    ] {
        put(
            &stat(unit),
            &format!("anon {megabytes}000000\nfile 9000000\nshmem 1000\n"),
        );
    }
    server.calls.take();
    let reports = answer(&server)?;
    assert_eq!(reports[0]["panel_memory_bytes"], 80_004_000);
    assert!(reports[1].get("panel_memory_bytes").is_none());
    keep("database-status.panel", &told(&server)?);
    assert!(!server.calls.take().iter().any(|call| call.contains("sokmo-web")));
    put(&stat("maintenance"), "anon 10\n");
    let mut without = reports;
    without[0].as_object_mut().unwrap().remove("panel_memory_bytes");
    assert_eq!(answer(&server)?, without);
    Ok(())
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
        panel_memory_bytes: None,
        memory_limit_bytes: Some((768 + 224) << 20),
        connections: Some(3),
        max_connections: Some(200),
    };
    assert_eq!(programs(&server)?, std::slice::from_ref(&ready));

    let silent = DatabaseProgram {
        memory_limit_bytes: None,
        connections: None,
        max_connections: None,
        ..ready.clone()
    };
    server.broken.set("sql SELECT");
    assert_eq!(programs(&server)?, std::slice::from_ref(&silent));
    server.broken.set("");
    server.runs.set(false);
    let down = DatabaseProgram {
        running: false,
        memory_bytes: None,
        ..silent
    };
    assert_eq!(programs(&server)?, std::slice::from_ref(&down));

    // PostgreSQL does not answer at all here.
    let role = "/var/lib/sokmo/role.json";
    server.files.borrow_mut().insert(role.into(), "\"app_database\"".into());
    assert_eq!(programs(&server)?, [down]);
    // It is not there before it is complete.
    server.files.borrow_mut().insert(UNFINISHED.into(), String::new());
    assert_eq!(programs(&server)?, []);
    // Nor after its first start, before the rest is done.
    server.files.borrow_mut().remove(UNFINISHED);
    server.files.borrow_mut().insert(STARTED.into(), String::new());
    assert_eq!(programs(&server)?, []);
    let answer = serde_json::to_string(&[ready])?;
    assert_eq!(serde_json::from_str::<Known<DatabaseProgram>>(&answer)?.len(), 1);
    Ok(())
}

fn database_server() -> Server {
    let server = Server::installed();
    server
        .files
        .borrow_mut()
        .insert("/var/lib/sokmo/role.json".into(), "\"database\"".into());
    server
}

const PASSWORD: &str = "OnlyAnExample0123456789abcdefghi";

fn site(name: &str) -> serde_json::Value {
    serde_json::json!({ "name": name, "owner": format!("owner-{name}"), "kind": "mysql" })
}

fn grant(name: &str, source: &str, address: &str, public: bool) -> serde_json::Value {
    serde_json::json!({ "operation": "grant", "site": site(name), "password": PASSWORD,
        "source": source, "address": address, "public": public })
}

fn remote(server: &Server, body: &serde_json::Value) -> Result<()> {
    crate::remote_db::execute(server, body.to_string().as_bytes())
}

fn revoke(name: &str, drop_database: bool) -> serde_json::Value {
    serde_json::json!({ "operation": "revoke", "site": site(name), "drop_database": drop_database, "copies": [] })
}

const NEAR: &str = "10.8.1.4";
const HERE: &str = "10.8.2.8";

fn failed_grant(step: &'static str, left: bool) {
    let answers = [&MYSQL, &MARIADB].map(|program| {
        let server = Server::installed_with(program);
        let mut body = grant("shop", NEAR, HERE, false);
        body["site"]["kind"] = program.kind.key().into();
        server.broken.set(step);
        let error = remote(&server, &body).unwrap_err();
        let answer = format!("{error:?}");
        assert!(!answer.contains(PASSWORD) && !answer.contains("IDENTIFIED"));
        assert_eq!(server.called("DROP DATABASE"), 0);
        if step != "CREATE DATABASE" {
            assert_eq!(server.databases.borrow().contains("shop"), left);
        }
        answer.contains(sokmo_engine::agent::DATABASE_LEFT)
    });
    assert_eq!(answers, [left; 2], "{step} in MySQL and MariaDB");
}

#[test]
fn failed_grant_creating_accounts_before_the_database() {
    failed_grant("CREATE USER", false);
    failed_grant("CREATE USER IF NOT EXISTS 'shop'@'localhost'", false);
    failed_grant("IF NOT EXISTS `shop`", false);
}

#[test]
fn failed_grant_checking_the_certificate_before_creation() {
    for program in [&MYSQL, &MARIADB] {
        let server = Server::installed_with(program);
        let mut body = grant("shop", "203.0.113.4", "203.0.113.9", true);
        body["site"]["kind"] = program.kind.key().into();
        server.broken.set("mysql-check");
        let error = remote(&server, &body).unwrap_err();
        assert!(error.to_string().contains("TLS verification failed"));
        assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
        assert!(server.databases.borrow().is_empty());
    }
}

#[test]
fn failed_grant_when_the_server_stops_during_creation() {
    failed_grant("CREATE DATABASE", true);
}

#[test]
fn failed_grant_when_creation_times_out() {
    for program in [&MYSQL, &MARIADB] {
        let server = Server::installed_with(program);
        let mut body = grant("shop", NEAR, HERE, false);
        body["site"]["kind"] = program.kind.key().into();
        server.creation_timeout.set(true);
        let error = remote(&server, &body).unwrap_err();
        assert_eq!(error.to_string(), sokmo_engine::agent::DATABASE_LEFT);
    }
}

#[test]
fn failed_grant_sending_the_certificate() {
    for program in [&MYSQL, &MARIADB] {
        let server = Server::installed_with(program);
        let mut body = grant("shop", "203.0.113.4", "203.0.113.9", true);
        body["site"]["kind"] = program.kind.key().into();
        server.broken.set("send certificate");
        let error = remote(&server, &body).unwrap_err();
        assert_eq!(error.to_string(), sokmo_engine::agent::DATABASE_LEFT);
        assert!(server.databases.borrow().contains("shop"));
        assert_eq!(server.called("delete allow"), 0);
    }
}

#[test]
fn failed_grant_giving_the_app_access() {
    failed_grant("GRANT ALL ON", true);
}

#[test]
fn failed_grant_giving_the_reader_access() {
    failed_grant("GRANT SELECT, SHOW VIEW", true);
}

#[test]
fn failed_grant_unlocking_the_reader() {
    failed_grant("ALTER USER 'shop'@'localhost'", true);
}

#[test]
fn failed_grant_setting_the_app_password() {
    failed_grant("ALTER USER 'shop'@'10.8.1.4'", true);
}

#[test]
fn failed_grant_saving_access_or_opening_the_firewall() {
    failed_grant("save active grant", true);
    failed_grant("ufw allow", true);
}

#[test]
fn failed_grant_for_a_foreign_database_even_on_retry() {
    for program in [&MYSQL, &MARIADB] {
        let server = Server::installed_with(program);
        let mut body = grant("shop", NEAR, HERE, false);
        body["site"]["kind"] = program.kind.key().into();
        server.broken.set("CREATE USER");
        assert!(remote(&server, &body).is_err());
        server.broken.set("");
        server.databases.borrow_mut().insert("shop".into());
        let error = remote(&server, &body).unwrap_err();
        assert!(error.to_string().contains("already has a database or a user"));
        assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
    }
}

#[test]
fn failed_grant_for_a_new_password_on_a_live_site() {
    for (step, left) in [("ALTER USER 'shop'@'10.8.1.4'", true), ("mysql.", false)] {
        let server = database_server();
        let body = grant("shop", NEAR, HERE, false);
        remote(&server, &body).unwrap();
        server.broken.set(step);
        let error = format!("{:?}", remote(&server, &body).unwrap_err());
        assert_eq!(
            error.contains(sokmo_engine::agent::DATABASE_LEFT),
            left,
            "{step}: {error}"
        );
        assert_eq!(server.called("DROP DATABASE") + server.called("delete allow"), 0);
    }
}

#[test]
fn failed_grant_for_a_foreign_account_on_a_live_site() {
    for program in [&MYSQL, &MARIADB] {
        let server = Server::installed_with(program);
        let mut body = grant("shop", NEAR, HERE, false);
        body["site"]["kind"] = program.kind.key().into();
        remote(&server, &body).unwrap();
        server.accounts.borrow_mut().clear();
        let error = remote(&server, &body).unwrap_err();
        assert!(format!("{error:?}").contains("already has a database or a user"));
        assert!(!format!("{error:?}").contains(sokmo_engine::agent::DATABASE_LEFT));
    }
}

#[test]
fn a_database_server_opens_mysql_for_one_address_and_closes_it_again() -> Result<()> {
    let server = database_server();
    remote(&server, &grant("shop", NEAR, HERE, false))?;
    // Nobody had a database yet, so it restarts by itself.
    assert_eq!(server.restarts.get(), 1);
    assert_eq!(server.live.borrow()["bind_address"], "127.0.0.1,10.8.2.8");
    assert_eq!(server.accounts(), ["shop@10.8.1.4", "shop@localhost"]);
    server.position("ufw allow from 10.8.1.4 to any port 3306 proto tcp comment MySQL (Sokmo)");
    let unit = server
        .file("/etc/systemd/system/mysql.service.d/50-sokmo.conf")
        .unwrap();
    assert!(unit.contains("After=network-online.target"));

    // Again, and another site from the same server: no restart and no second rule for the end.
    remote(&server, &grant("shop", NEAR, HERE, false))?;
    remote(&server, &grant("blog", NEAR, HERE, false))?;
    assert_eq!(server.restarts.get(), 1);
    server.limits.take();
    remote(&server, &serde_json::json!({ "operation": "sizes" }))?;
    // PostgreSQL has its turn after a MySQL that does not answer.
    let limits = server.limits.take();
    assert!(limits.len() == 1 && limits[0] <= 15, "{limits:?}");
    let state = server.file("/var/lib/sokmo/databases.json").unwrap();
    assert!(state.contains("\"kind\":\"mysql\"") && !state.contains(PASSWORD));
    let calls = server.calls.borrow().clone();
    assert!(
        !calls
            .iter()
            .any(|call| !call.starts_with("sql ") && call.contains(PASSWORD))
    );
    assert!(!calls.iter().any(|call| call.contains("psql") || call.contains("pg_")));

    server.open.borrow_mut().extend([7, 8]);
    for _ in 0..2 {
        remote(&server, &revoke("shop", false))?;
    }
    assert_eq!(server.called("delete allow"), 0, "the other site still comes this way");
    assert!(server.open.borrow().is_empty());
    assert_eq!(
        server.accounts()[2..],
        ["shop@10.8.1.4 locked", "shop@localhost locked"]
    );
    assert!(server.databases.borrow().contains("shop"));
    let status = serde_json::json!({ "operation": "status", "site": site("shop"), "queue": false });
    assert!(remote(&server, &status).is_err());

    // It comes back from another server: the account for the old address goes.
    remote(&server, &grant("shop", "10.8.1.5", HERE, false))?;
    assert_eq!(server.accounts()[2..], ["shop@10.8.1.5", "shop@localhost"]);

    for name in ["shop", "blog"] {
        remote(&server, &revoke(name, true))?;
    }
    assert!(server.databases.borrow().is_empty() && server.accounts().is_empty());
    assert_eq!(server.called("--force delete allow from 10.8.1.4 to any port 3306"), 1);
    assert_eq!(server.called("--force delete allow from 10.8.1.5 to any port 3306"), 1);
    assert_eq!(server.file("/var/lib/sokmo/databases.json").unwrap(), "[]");
    assert_eq!(server.live.borrow()["bind_address"], "127.0.0.1");

    // The panel tries the private network first. What is left of that does not stop the next address.
    remote(&server, &grant("shop", NEAR, HERE, false))?;
    remote(&server, &revoke("shop", false))?;
    remote(&server, &grant("shop", "203.0.113.4", "203.0.113.9", true))?;
    assert_eq!(server.live.borrow()["bind_address"], "127.0.0.1,203.0.113.9");
    Ok(())
}

#[test]
fn the_failed_jobs_are_read_as_the_site_and_only_for_its_owner() -> Result<()> {
    use sokmo_engine::agent::DatabaseIdentity;
    use sokmo_engine::failures::{Answer, Ask};

    let server = database_server();
    remote(&server, &grant("shop", NEAR, HERE, false))?;
    server.calls.take();
    server.limits.take();
    let shop: DatabaseIdentity = serde_json::from_value(site("shop"))?;
    for (name, ask) in [
        ("db-failures", Ask::Together {}),
        ("db-failures.each", Ask::Each { oldest: 9, newest: 9 }),
        ("db-failures.error", Ask::Error { id: 9 }),
    ] {
        let answer = sites::report(&server, &shop, sites::Look::Failures(ask))?;
        let answer: Answer = serde_json::from_str(&answer.replace('\n', ""))?;
        assert!(answer.ready, "{name}");
        keep(name, &answer);
        // The same question through the command for a database server.
        remote(
            &server,
            &serde_json::json!({ "operation": "failures", "site": site("shop"), "ask": ask }),
        )?;
    }
    // Only the site's own account reads its tables, and it reads nothing else.
    let users = server.users.take();
    assert!(users.iter().any(|(_, sql)| sql.contains(".`failed_jobs`")), "{users:?}");
    for (user, sql) in &users {
        let site = sql.contains(".`failed_jobs`");
        assert_eq!(user, if site { "shop" } else { "root" }, "{sql}");
    }
    // Those of the site stand between two for the mark, and end before the panel stops waiting.
    let limits = server.limits.take();
    assert!(
        limits.len() == 24 && limits.chunks(4).all(|limits| limits[1..3] == [12, 12]),
        "{limits:?}"
    );
    assert!(
        !server
            .calls
            .borrow()
            .iter()
            .any(|call| call.contains("DELETE") || call.contains("UPDATE"))
    );

    let other = serde_json::json!({ "name": "shop", "owner": "somebody-else", "kind": "mysql" });
    let ask = serde_json::json!({ "operation": "failures", "site": other, "ask": { "together": {} } });
    server.calls.take();
    assert!(remote(&server, &ask).is_err());
    assert!(
        sites::report(
            &server,
            &serde_json::from_value(other)?,
            sites::Look::Failures(Ask::Together {})
        )
        .is_err()
    );
    assert_eq!(server.called("failed_jobs"), 0);

    // Its database is gone by now, and the rows are those of the next site with this name.
    server.replaced.set(true);
    let error = sites::report(&server, &shop, sites::Look::Failures(Ask::Together {})).unwrap_err();
    assert_eq!(error.to_string(), "Unknown database");
    assert_eq!(server.called(".`failed_jobs`"), 1);
    Ok(())
}

fn opening(operation: &str, kind: &str, source: &str, address: &str, public: bool) -> serde_json::Value {
    serde_json::json!({ "operation": operation, "kind": kind, "source": source, "address": address, "public": public })
}

#[test]
fn a_port_opens_for_one_address_and_nobody_can_sign_in() -> Result<()> {
    const STATE: &str = "/var/lib/sokmo/openings.json";
    for (kind, port) in [
        ("mysql", "3306 proto tcp comment MySQL"),
        ("postgresql", "5432 proto tcp comment PostgreSQL"),
    ] {
        let server = database_server();
        remote(&server, &opening("open", kind, NEAR, HERE, false))?;
        let rule = format!("allow from {NEAR} to any port {port} (Sokmo)");
        let saved = server.position("write /var/lib/sokmo/openings.json");
        let timer = server.position("enable --now sokmo-openings.timer");
        assert!(saved < timer && timer < server.position(&format!("ufw {rule}")));
        assert!(server.accounts().is_empty() && server.databases.borrow().is_empty());
        assert_eq!(server.restarts.get(), u32::from(kind == "mysql"));

        // Again, and twice the end. The program keeps its address for the site that comes next.
        remote(&server, &opening("open", kind, NEAR, HERE, false))?;
        for _ in 0..2 {
            remote(&server, &opening("close", kind, NEAR, HERE, false))?;
        }
        assert_eq!(server.called(&format!("--force delete {rule}")), 1);
        assert_eq!(server.file(STATE).unwrap(), "[]");
        assert!(server.called("disable --now sokmo-openings.timer") > 0);
        assert_eq!(server.restarts.get(), u32::from(kind == "mysql"));
    }
    let server = database_server();
    remote(&server, &opening("close", "mysql", NEAR, HERE, false))?;
    assert_eq!(server.called("ufw"), 0, "nothing was open");
    for (kind, source, address, public) in [
        ("mysql", "127.0.0.1", HERE, true),
        ("mysql", NEAR, "127.0.0.1", true),
        ("mysql", "0.0.0.0", HERE, true),
        ("mysql", HERE, HERE, true),
        ("mysql", NEAR, "10.8.2.9", false),
        ("postgresql", NEAR, "10.8.2.9", false),
        ("mysql", "203.0.113.4", HERE, false),
        ("mysql", "10.8.1.0/24", HERE, false),
        ("mariadb", NEAR, HERE, false),
        ("sqlite", NEAR, HERE, false),
    ] {
        assert!(
            remote(&server, &opening("open", kind, source, address, public)).is_err(),
            "{kind} {source} {address}"
        );
    }
    assert!(server.called("ufw allow") == 0 && server.file(STATE).is_none());
    server.apps.set(1);
    let error = remote(&server, &opening("open", "mysql", NEAR, HERE, false)).unwrap_err();
    assert!(
        error.to_string().starts_with("Restart MySQL on the database server"),
        "{error}"
    );
    assert!(server.called("ufw allow") == 0 && server.file(STATE).is_none());
    Ok(())
}

#[test]
fn a_new_installation_ends_what_was_open_at_the_purge() -> Result<()> {
    use crate::openings::{configure, expire};
    const TIMER: &str = "/etc/systemd/system/sokmo-openings.timer";

    let server = database_server();
    configure(&server)?;
    assert_eq!(server.called("sokmo-openings.timer"), 0, "nothing is open");

    remote(&server, &opening("open", "mysql", NEAR, HERE, false))?;
    for path in [TIMER, "/etc/systemd/system/sokmo-openings.service"] {
        Host::install(&server, path, None)?;
    }
    let before = server.called("enable --now sokmo-openings.timer");
    configure(&server)?;
    assert!(server.file(TIMER).is_some());
    assert_eq!(server.called("enable --now sokmo-openings.timer"), before + 1);

    expire(&server, u64::MAX)?;
    assert_eq!(server.called(&format!("--force delete allow from {NEAR}")), 1);
    assert_eq!(server.file("/var/lib/sokmo/openings.json").unwrap(), "[]");
    let before = server.called("enable --now sokmo-openings.timer");
    configure(&server)?;
    assert_eq!(server.called("enable --now sokmo-openings.timer"), before);
    Ok(())
}

#[test]
fn a_word_is_handed_over_on_a_port_that_closes_again() -> Result<()> {
    const WORD: &str = "0123456789abcdef0123456789ABCDEF";
    let prove = |source: &str, address: &str, port: u16, word: &str| serde_json::json!({ "operation": "prove", "source": source, "address": address, "port": port, "word": word });
    let rule = "allow from 10.8.1.4 to any port 61234 proto tcp comment Test (Sokmo)";
    let server = database_server();
    remote(&server, &prove(NEAR, HERE, 61234, WORD))?;
    let handed = server.position(&format!("hand over {WORD} to {NEAR} on {HERE} 61234"));
    assert!(server.position("write /var/lib/sokmo/openings.json") < server.position(&format!("ufw {rule}")));
    assert!(server.position(&format!("ufw {rule}")) < handed);
    assert!(handed < server.position(&format!("--force delete {rule}")));
    assert_eq!(server.file("/var/lib/sokmo/openings.json").unwrap(), "[]");
    assert_eq!(server.restarts.get(), 0, "no database has a part in it");

    // Nobody came, or the port was taken: it is closed all the same.
    for (apps, broken) in [(1, ""), (0, "hand over")] {
        let server = database_server();
        server.apps.set(apps);
        server.broken.set(broken);
        assert!(remote(&server, &prove(NEAR, HERE, 61234, WORD)).is_err());
        assert_eq!(server.called(&format!("--force delete {rule}")), 1);
    }
    let server = database_server();
    for (source, address, port, word) in [
        ("203.0.113.4", HERE, 61234, WORD),
        (NEAR, "10.8.2.9", 61234, WORD),
        (NEAR, HERE, 22, WORD),
        (NEAR, HERE, 3306, WORD),
        (NEAR, HERE, 61234, "short"),
        (NEAR, HERE, 61234, "0123456789abcdef 123456789ABCDEF"),
    ] {
        assert!(remote(&server, &prove(source, address, port, word)).is_err());
    }
    assert_eq!(server.called("ufw allow"), 0);
    Ok(())
}

#[test]
fn an_open_port_ends_by_itself_but_never_under_a_site() -> Result<()> {
    use crate::openings;
    let kind = DatabaseKind::Mysql;
    let (near, here) = (NEAR.parse()?, HERE.parse()?);
    let server = database_server();
    let deleted = || server.called("ufw --force delete");
    openings::open(&server, kind, near, here, false, 1000)?;
    openings::expire(&server, 1599)?;
    assert_eq!((deleted(), server.called("disable --now")), (0, 0));
    // A rule that does not go is tried again.
    server.broken.set("ufw --force delete");
    assert!(openings::expire(&server, 1600).is_err());
    server.broken.set("");
    let before = deleted();
    openings::expire(&server, 1660)?;
    assert_eq!((deleted() - before, server.called("disable --now")), (1, 1));

    // The clock was set back.
    openings::open(&server, kind, near, here, false, 9000)?;
    openings::expire(&server, 1000)?;
    assert_eq!(deleted() - before, 2);

    // A site that comes the same way keeps it, and the other program has a rule of its own.
    openings::open(&server, kind, near, here, false, 1000)?;
    openings::open(&server, DatabaseKind::Postgresql, near, here, false, 1000)?;
    remote(&server, &grant("shop", NEAR, HERE, false))?;
    openings::expire(&server, 1600)?;
    assert_eq!(server.called("delete allow from 10.8.1.4 to any port 5432"), 1);
    assert_eq!(deleted() - before, 3);
    remote(&server, &revoke("shop", true))?;
    assert_eq!(deleted() - before, 4);
    Ok(())
}

#[test]
fn mysql_never_restarts_under_other_apps() -> Result<()> {
    let server = database_server();
    server.apps.set(1);
    let body = grant("shop", NEAR, HERE, false);
    for _ in 0..2 {
        let error = remote(&server, &body).unwrap_err().to_string();
        assert!(
            error.starts_with("Restart MySQL on the database server to bind its private address"),
            "{error}"
        );
    }
    assert_eq!((server.restarts.get(), pending(&server)?), (0, Some(true)));
    assert!(server.accounts().is_empty() && server.called("ufw allow") == 0);
    restart(&server, DatabaseKind::Mysql)?;
    remote(&server, &body)?;
    assert_eq!((server.restarts.get(), server.accounts().len()), (1, 2));

    // Another setting that waits for a restart does not stop a new password.
    server.live.borrow_mut().insert("tmpdir".into(), "/tmp".into());
    assert_eq!(pending(&server)?, Some(true));
    remote(&server, &body)?;
    server.live.borrow_mut().insert("tmpdir".into(), "/var/tmp".into());

    // A new agent keeps the address, and forgets one that the server no longer has.
    configure(&server)?;
    assert_eq!((server.restarts.get(), pending(&server)?), (1, Some(false)));
    server.addresses.set("127.0.0.1");
    configure(&server)?;
    assert!(server.file(LISTEN).unwrap().contains("bind_address = 127.0.0.1\n"));
    server.addresses.set("127.0.0.1 10.8.2.8");
    configure(&server)?;
    assert_eq!(pending(&server)?, Some(false));

    // The same before each start, so MySQL starts without an address that is gone, and has it again later.
    let unit = || {
        server
            .file("/etc/systemd/system/mysql.service.d/50-sokmo.conf")
            .unwrap()
    };
    assert!(unit().contains("ExecStartPre=-+/usr/sbin/sokmo-agent database listen\n"));
    for (there, listens) in [("127.0.0.1", "127.0.0.1"), ("127.0.0.1 10.8.2.8", "127.0.0.1,10.8.2.8")] {
        server.addresses.set(there);
        listen::refresh(&server)?;
        assert!(
            server
                .file(LISTEN)
                .unwrap()
                .contains(&format!("bind_address = {listens}\n"))
        );
        configure(&server)?;
        assert!(unit().contains("database listen"));
    }
    Ok(())
}

/// The private network of the server came up after MySQL.
#[test]
fn mysql_without_an_address_that_came_later_waits_for_a_restart() -> Result<()> {
    let server = database_server();
    remote(&server, &grant("shop", NEAR, HERE, false))?;
    server.apps.set(1);
    assert!(listen::missing(&server, DatabaseKind::Mysql)?.is_empty());

    server.addresses.set("127.0.0.1");
    server.start();
    assert_eq!(server.live.borrow()["bind_address"], "127.0.0.1");
    // A restart does not help before the address is there.
    assert_eq!(
        (listen::missing(&server, DatabaseKind::Mysql)?, pending(&server)?),
        (vec![], Some(false))
    );

    server.addresses.set("127.0.0.1 10.8.2.8");
    let before = server.restarts.get();
    assert_eq!(
        (listen::missing(&server, DatabaseKind::Mysql)?, pending(&server)?),
        (vec![HERE.parse::<IpAddr>()?], Some(true))
    );
    assert_eq!(server.restarts.get(), before);
    restart(&server, DatabaseKind::Mysql)?;
    assert_eq!(
        (listen::missing(&server, DatabaseKind::Mysql)?, pending(&server)?),
        (vec![], Some(false))
    );
    assert_eq!(server.live.borrow()["bind_address"], "127.0.0.1,10.8.2.8");

    // One that goes while MySQL runs is no reason to restart it.
    server.addresses.set("127.0.0.1");
    assert_eq!(pending(&server)?, Some(false));
    Ok(())
}

#[test]
fn database_certificates_renew_after_two_failed_attempts_without_a_restart() -> Result<()> {
    for (program, reload) in [(&MYSQL, "ALTER INSTANCE RELOAD TLS"), (&MARIADB, "FLUSH SSL")] {
        let server = Server::installed_with(program);
        Host::install(&server, "/var/lib/sokmo/role.json", Some("\"database\""))?;
        let mut request = grant("shop", "203.0.113.4", "203.0.113.9", true);
        request["site"]["kind"] = program.kind.key().into();
        remote(&server, &request)?;
        server.apps.set(1);
        let before = server.restarts.get();
        let clean = serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"failures":[]});
        server.save("/var/lib/sokmo/tuning.json", &serde_json::to_vec(&clean)?)?;
        let old = "Jan 28 08:00:00 2027 GMT";
        Host::install(&server, "/var/lib/sokmo/mysql-server.pem", Some(old))?;
        server
            .files
            .borrow_mut()
            .insert("/etc/mysql/sokmo-tls/server.pem".into(), old.into());
        server.calls.take();
        server.broken.set("pg-tls");
        for _ in 0..2 {
            let failure = configure(&server).unwrap_err();
            assert!(failure.to_string().contains("Could not issue the database certificate"));
            let errors = system::tuning_errors(&server);
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].contains(program.kind.name()) && errors[0].contains("28 Jan 2027, 08:00 UTC"));
        }
        server.broken.set("");
        configure(&server)?;
        assert_eq!(server.called("pg-tls"), 3);
        assert_eq!(server.called(reload), 1);
        assert_eq!(server.restarts.get(), before);
        assert!(system::tuning_errors(&server).is_empty());

        // The program's copy is gone, and the server lost its public address.
        for lost in ["127.0.0.1 203.0.113.9", "127.0.0.1"] {
            server.addresses.set(lost);
            server
                .files
                .borrow_mut()
                .remove("/etc/mysql/sokmo-tls/server.pem")
                .unwrap();
            Host::install(&server, "/var/lib/sokmo/mysql-server.pem", Some(old))?;
            assert_eq!(system::tuning_errors(&server).len(), 1);
            configure(&server)?;
            assert!(system::tuning_errors(&server).is_empty(), "{lost}");
            assert!(
                server
                    .file(server.program.get().listen)
                    .unwrap()
                    .contains("sokmo-tls/server.pem")
            );
            assert_eq!(server.restarts.get(), before);
        }
        // Nobody uses it, so it may restart at once: not without the certificate.
        server.addresses.set("127.0.0.1 203.0.113.9");
        server.apps.set(0);
        configure(&server)?;
        let before = server.restarts.get();
        let copy = server.files.borrow_mut().remove("/etc/mysql/sokmo-tls/server.pem");
        assert!(copy.is_some());
        configure(&server)?;
        assert_eq!(server.restarts.get(), before);
        // Nor when it cannot be made.
        let copy = server.files.borrow_mut().remove("/etc/mysql/sokmo-tls/server.pem");
        assert!(copy.is_some());
        server.broken.set("pg-tls");
        assert!(configure(&server).is_err());
        assert_eq!(server.restarts.get(), before);
        server.broken.set("");
        configure(&server)?;
        assert_eq!(server.restarts.get(), before);
    }
    Ok(())
}

#[test]
fn many_sites_on_one_lost_address_are_one_name_in_the_certificate() -> Result<()> {
    let server = Server::installed_with(&MYSQL);
    for name in ["shop", "blog"] {
        remote(&server, &grant(name, "203.0.113.4", "203.0.113.9", true))?;
    }
    server.addresses.set("127.0.0.1");
    server.calls.take();
    configure(&server)?;
    let calls = server.calls.borrow();
    let made = calls.iter().find(|call| call.contains("pg-tls")).unwrap();
    assert_eq!(made.matches("203.0.113.9").count(), 1, "{made}");
    Ok(())
}

#[test]
fn public_access_to_mysql_needs_tls_with_our_authority() -> Result<()> {
    let server = database_server();
    let body = grant("shop", "203.0.113.4", "203.0.113.9", true);
    remote(&server, &body)?;
    assert_eq!(
        server.called("REQUIRE SSL WITH MAX_USER_CONNECTIONS 31 ACCOUNT UNLOCK"),
        1
    );
    let listen = server.file(LISTEN).unwrap();
    assert!(listen.ends_with("ssl_ca = /etc/mysql/sokmo-tls/ca.pem\nssl_cert = /etc/mysql/sokmo-tls/server.pem\nssl_key = /etc/mysql/sokmo-tls/server.key\n"));
    assert!(server.position("mysql-check 203.0.113.9") < server.position("ufw allow from 203.0.113.4"));
    let certificate = serde_json::json!({ "operation": "certificate", "site": site("shop") });
    remote(&server, &certificate)?;

    // A new certificate comes without a restart.
    let before = server.restarts.get();
    server.addresses.set("127.0.0.1 10.8.2.8 203.0.113.9");
    server.files.borrow_mut().remove("/etc/mysql/sokmo-tls/server.pem");
    remote(&server, &certificate)?;
    assert!(server.called("ALTER INSTANCE RELOAD TLS") > 0);
    assert_eq!(server.restarts.get(), before);

    server.apps.set(1);
    remote(&server, &revoke("shop", true))?;
    assert!(server.file(LISTEN).unwrap().contains("bind_address = 127.0.0.1\n"));
    assert_eq!((server.restarts.get(), pending(&server)?), (before, Some(true)));
    assert!(remote(&server, &certificate).is_err());
    Ok(())
}

#[test]
fn a_grant_that_cannot_work_leaves_nothing_open() -> Result<()> {
    let server = database_server();
    // Behind the translation of a cloud, the server does not know its public address.
    let error = remote(&server, &grant("shop", "203.0.113.4", "203.0.113.20", true)).unwrap_err();
    assert!(error.to_string().contains("does not have this address"));
    assert!(server.accounts().is_empty() && server.called("ufw allow") == 0);
    assert!(server.file(LISTEN).unwrap().contains("bind_address = 127.0.0.1\n"));
    remote(&server, &revoke("shop", true))?;

    server.databases.borrow_mut().insert("shop".into());
    let body = grant("shop", NEAR, HERE, false);
    assert!(
        remote(&server, &body)
            .unwrap_err()
            .to_string()
            .contains("not of this site")
    );
    assert!(server.databases.borrow().contains("shop"));
    server.databases.borrow_mut().clear();

    server.broken.set("ufw allow");
    assert!(remote(&server, &body).is_err());
    assert_eq!(server.accounts(), ["shop@10.8.1.4 locked", "shop@localhost locked"]);
    assert_eq!(server.called("delete allow from 10.8.1.4"), 1);
    server.broken.set("");
    remote(&server, &body)?;
    assert_eq!(server.accounts(), ["shop@10.8.1.4", "shop@localhost"]);

    // A live site keeps its way in when a new password fails.
    server.broken.set("proto tcp comment");
    let new = "AnotherExample0123456789abcdefgh";
    let mut change = body.clone();
    change["password"] = new.into();
    assert!(remote(&server, &change).is_err());
    assert_eq!(server.accounts(), ["shop@10.8.1.4", "shop@localhost"]);
    assert_eq!(server.called(new), 0, "the app has the old one");
    // A new one is closed, also when that works only later.
    let blog = grant("blog", "10.8.1.5", HERE, false);
    assert!(remote(&server, &blog).is_err());
    assert!(server.accounts().contains(&"blog@10.8.1.5 locked".into()));
    server.broken.set("");
    remote(&server, &blog)?;
    assert!(server.accounts().contains(&"blog@10.8.1.5".into()));

    let login = serde_json::json!({ "operation": "add_login", "site": site("shop"),
        "login": { "name": "shop_report", "access": "read", "password": PASSWORD } });
    let error = remote(&server, &login).unwrap_err().to_string();
    assert_eq!(error, "Sokmo cannot make logins for people in MySQL yet.");
    Ok(())
}

#[test]
fn a_site_gets_its_database_on_its_own_server_and_takes_it_along() -> Result<()> {
    let server = Server::installed();
    let record = |server: &Server| {
        let text = server.file(&crate::registry::path(1)).unwrap();
        crate::registry::Record::decode(&text, None).unwrap()
    };
    let new = crate::registry::Record {
        site: crate::tests::spec(1),
        user: "site_1".into(),
        uid: 1234,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    };
    let request = serde_json::json!({ "password": PASSWORD, "kind": "mysql" }).to_string();

    // It is not ours, so not even the record changes.
    server.databases.borrow_mut().insert("site_1".into());
    assert!(crate::create_database(&server, &new, request.as_bytes()).is_err());
    assert_eq!(server.file(&crate::registry::path(1)), None);
    server.databases.borrow_mut().clear();

    // Cut off before MySQL did anything: the record knows it already.
    server.broken.set("CREATE USER");
    assert!(crate::create_database(&server, &new, request.as_bytes()).is_err());
    assert_eq!(record(&server).site.database_kind, DatabaseKind::Mysql);
    server.broken.set("");
    for _ in 0..2 {
        crate::create_database(&server, &record(&server), request.as_bytes())?;
    }
    assert_eq!(server.accounts(), ["site_1@127.0.0.1", "site_1@localhost"]);
    assert_eq!(server.restarts.get(), 0);

    let postgres = serde_json::json!({ "password": PASSWORD }).to_string();
    let error = crate::create_database(&server, &record(&server), postgres.as_bytes()).unwrap_err();
    assert_eq!(error.to_string(), "The site has its database in MySQL");
    sites::revoke(&server, &record(&server).site.database_identity(), true)?;
    assert!(server.accounts().is_empty() && server.databases.borrow().is_empty());
    Ok(())
}

/// The files for MySQL on a server with 4 GB, as the agent wrote them before it knew MariaDB.
#[test]
fn mysql_gets_the_same_files_as_before() {
    let server = Server::installed();
    let mut text = String::new();
    for path in [
        MYSQL.pin_path,
        MYSQL.source_path,
        MYSQL.apt_path,
        "/etc/systemd/system/mysql.service.d/50-sokmo.conf",
        LISTEN,
        SETTINGS,
        STATE,
    ] {
        text += &format!("== {path}\n{}\n", server.file(path).unwrap());
    }
    assert_eq!(text, include_str!("mysql-files.txt"));
}

#[test]
fn mariadb_comes_from_its_own_source_with_settings_that_it_knows() {
    let [key, pin, source, apt] = MARIADB.source_files("12.3", "resolute");
    assert!(key.1.starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----\n"));
    // Ubuntu has packages with these names and sometimes this version too, and the maker has other versions.
    assert_eq!(
        pin.1,
        "Package: libmariadb3 mariadb-* mysql-common\nPin: release o=Ubuntu\nPin-Priority: 500\n\n\
         Package: libmariadb3 mariadb-* mysql-common\nPin: version 1:12.3.*\nPin-Priority: 600\n\n\
         Package: galera-4\nPin: origin deb.mariadb.org\nPin-Priority: 600\n\n\
         Package: *\nPin: origin deb.mariadb.org\nPin-Priority: -1\n"
    );
    assert_eq!(
        source.1,
        "# Managed by the sokmo-agent package.\nTypes: deb\nURIs: https://deb.mariadb.org/12.3/ubuntu/\n\
         Suites: resolute\nComponents: main\nSigned-By: /usr/share/keyrings/sokmo-mariadb.asc\n"
    );
    assert!(apt.1.contains("\"origin=MariaDB,codename=${distro_codename}\""));

    for version in ["12.3", "11.8"] {
        let server = Server::with(&MARIADB);
        // MySQL has nothing for this processor.
        server.processor.set("arm64\n");
        server.install(version).unwrap();
        assert!(server.runs.get() && server.component.get());
        assert_eq!(other(&server).unwrap(), Some(DatabaseKind::Mariadb));
        let package = server.position("install -y --no-remove --no-install-recommends mariadb-server");
        for earlier in [MARIADB.pin_path, UNFINISHED, STATE, MARIADB.listen, MARIADB.settings] {
            assert!(server.position(earlier) < package, "{earlier}");
        }
        assert!(!server.files.borrow().keys().any(|path| path.contains("sokmo-mysql")));
        assert!(!server.calls.borrow().iter().any(|call| call.contains("COMPONENT")));
        assert_eq!(
            server.file(MARIADB.listen).unwrap(),
            "# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\n\
             bind_address = 127.0.0.1\nskip_name_resolve = ON\n"
        );
        assert_eq!(
            server.file(MARIADB.settings).unwrap(),
            "# Managed by Sokmo. Edits are overwritten by the next agent.\n[mysqld]\n\
             innodb_buffer_pool_size = 805306368\ninnodb_log_file_size = 805306368\nkey_buffer_size = 8388608\n\
             max_connections = 200\ntable_open_cache = 3072\ntable_definition_cache = 2000\n\
             aria_pagecache_buffer_size = 100663296\nperformance_schema = OFF\ntmpdir = /var/tmp\n\
             local_infile = OFF\nskip_log_bin\n"
        );
        // Twice does nothing.
        server.calls.take();
        server.install(version).unwrap();
        assert!(!server.calls.borrow().iter().any(|call| call.contains("apt-get")));
    }
}

#[test]
fn a_profile_of_ubuntu_does_not_stop_mariadb() -> Result<()> {
    let file = |server: &Server, path: &str| server.files.borrow_mut().insert(path.into(), String::new());
    // Its package was removed, but not its settings.
    let server = Server::with(&MARIADB);
    file(&server, PROFILE);
    let error = server.install("12.3").unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&JobProblem::ForeignDatabase));
    assert_eq!(in_the_way(&server, DatabaseKind::Mariadb)?.as_deref(), Some(PROFILE));
    assert_eq!(server.file(MARIADB.source_path), None);
    // MySQL has another one.
    let mysql = Server::new();
    file(&mysql, PROFILE);
    file(&mysql, PROFILES);
    mysql.install("9.7")?;
    assert!(!mysql.calls.borrow().iter().any(|call| call.contains(PROFILES)));

    // The file is gone, and the kernel has it still.
    server.files.borrow_mut().remove(PROFILE);
    file(&server, PROFILES);
    server.install("12.3")?;
    assert!(server.position(&format!("{PROFILES} --remove")) < server.position("install -y --no-remove"));

    // Somebody brings the file back later. MariaDB runs with it, and once it is down nothing takes it away.
    file(&server, PROFILE);
    server.calls.take();
    server.install("12.3")?;
    server.runs.set(false);
    assert_eq!(reason(server.install("12.3")), JobProblem::ForeignDatabase);
    assert_eq!(in_the_way(&server, DatabaseKind::Mariadb)?.as_deref(), Some(PROFILE));
    assert_eq!((server.called(PROFILES), server.called("apt-get")), (0, 0));
    Ok(())
}

#[test]
fn mysql_and_mariadb_are_never_on_one_server() -> Result<()> {
    use JobProblem::*;
    let with = |change: &dyn Fn(&Server)| {
        let server = Server::with(&MARIADB);
        change(&server);
        server
    };
    let package = |name: &str| {
        with(&|server| {
            server.packages.borrow_mut().insert(name.into(), "installed");
        })
    };
    let there = |kind: &str, version: &str| {
        with(&|server| {
            let text = format!(r#"{{"kind":"{kind}","version":"{version}"}}"#);
            server.files.borrow_mut().insert(STATE.into(), text);
        })
    };
    for (server, problem) in [
        (there("mysql", "9.7"), OtherDatabaseProgram),
        (there("mariadb", "11.8"), OtherDatabaseVersion),
        (package("mysql-community-server"), OtherDatabaseProgram),
        (package("mysql-server-8.0"), OtherDatabaseProgram),
        // The one of Ubuntu, or one that a person installed.
        (package("mariadb-server"), ForeignDatabase),
        (
            with(&|server| server.processor.set("riscv64\n")),
            NoPackagesForProcessor,
        ),
    ] {
        let files = server.files.borrow().clone();
        assert_eq!(reason(server.install("12.3")), problem);
        assert_eq!(*server.files.borrow(), files, "{problem:?}");
    }

    // A try that ended before its first package binds the server to nothing, in both directions. And
    // nothing of it stays, because its files would be read by the other program.
    for (first, second) in [(&MYSQL, &MARIADB), (&MARIADB, &MYSQL)] {
        let server = Server::with(first);
        server.broken.set("--download-only");
        assert_eq!(
            reason(server.install(first.kind.suggested())),
            JobProblem::PackagesFailed
        );
        assert!(server.file(first.settings).is_some());
        server.broken.set("");
        server.program.set(second);
        server.fingerprint.set(second.fingerprint);
        server.install(second.kind.suggested())?;
        assert_eq!(other(&server)?, Some(second.kind));
        let drop_in = first.drop_in_path();
        for path in [
            first.key_path,
            first.source_path,
            first.pin_path,
            first.apt_path,
            first.listen,
            first.settings,
            &drop_in,
        ] {
            assert_eq!(server.file(path), None, "{path}");
        }
    }
    Ok(())
}

/// The power can fail after the files of the source are there, and before it is written down whose they are.
#[test]
fn a_source_that_nobody_wrote_down_does_not_stay_beside_the_other_program() -> Result<()> {
    for (first, second) in [(&MYSQL, &MARIADB), (&MARIADB, &MYSQL)] {
        let server = Server::with(second);
        let left = first.source_files(first.kind.suggested(), "noble");
        for (path, text) in &left {
            server.files.borrow_mut().insert((*path).into(), text.clone());
        }
        server.install(second.kind.suggested())?;
        for (path, _) in &left {
            assert_eq!(server.file(path), None, "{path}");
        }
    }
    Ok(())
}

#[test]
fn half_made_data_of_mariadb_is_made_again_and_nothing_else_is_removed() -> Result<()> {
    let cut = || {
        let server = Server::with(&MARIADB);
        server.cut.set(true);
        assert!(server.install("12.3").is_err());
        server
    };
    let server = cut();
    Php::new(&server, Duration::ZERO).repair()?;
    assert!(!server.runs.get());
    assert_eq!(other(&server)?, None, "no site may reach it");
    server.install("12.3")?;
    assert!(server.runs.get());
    server.position("first data");

    for name in [
        "shop",
        "mysql/shop.frm",
        "mysql/user.CSV",
        "sys/shop.frm",
        "debian-10.11.flag",
        "auto.cnf",
    ] {
        let server = cut();
        server.data.borrow_mut().insert(name.into());
        let data = server.data.borrow().clone();
        assert_eq!(reason(server.install("12.3")), JobProblem::ForeignDatabase, "{name}");
        assert_eq!(*server.data.borrow(), data, "{name}");
        assert_eq!(
            in_the_way(&server, server.program.get().kind)?.unwrap(),
            format!("/var/lib/mysql/{name}")
        );
    }
    Ok(())
}

/// Memory for each of its caches, or a server gets more programs than it can hold.
#[test]
fn the_memory_of_mariadb_has_room_for_all_its_caches() -> Result<()> {
    for role in ["app", "app_database", "database"] {
        for memory in [1963, 3915, 7937, 15990, 64000] {
            let server = Server::with(&MARIADB);
            let file = "/var/lib/sokmo/role.json".to_owned();
            server.files.borrow_mut().insert(file, format!("\"{role}\""));
            server.files.borrow_mut().insert(PG_STATS.into(), String::new());
            server.memory.set(memory);
            server.install("12.3")?;
            let settings = server.file(MARIADB.settings).unwrap();
            let caches: u64 = [
                "innodb_buffer_pool_size",
                "aria_pagecache_buffer_size",
                "key_buffer_size",
            ]
            .map(|name| {
                let line = settings.lines().find_map(|line| line.strip_prefix(name));
                line.unwrap().trim_start_matches(" = ").parse::<u64>().unwrap()
            })
            .iter()
            .sum();
            let most = beside(&server)?.unwrap().memory_limit_bytes.unwrap();
            // It held 224 MB after a busy time, with caches of 152.
            assert!(
                caches + (72 << 20) <= most,
                "{role} {memory}: {} of {}",
                caches >> 20,
                most >> 20
            );
        }
    }
    Ok(())
}

#[test]
fn mariadb_changes_settings_without_a_restart_where_it_can() -> Result<()> {
    let server = Server::installed_with(&MARIADB);
    configure(&server)?;
    let restarts = || server.restarts.get();
    assert_eq!((restarts(), pending(&server)?), (0, Some(false)));

    server.apps.set(1);
    server.memory.set(1963);
    configure(&server)?;
    server.position("SET GLOBAL innodb_buffer_pool_size = 268435456;");
    // It reads the size for temporary tables on the disk only when it starts.
    assert_eq!((restarts(), pending(&server)?), (0, Some(true)));
    let most = || Ok::<_, anyhow::Error>(beside(&server)?.unwrap().memory_limit_bytes.unwrap() >> 20);
    assert_eq!(most()?, 256 + 128 - 16 + 96);
    restart(&server, DatabaseKind::Mariadb)?;
    assert_eq!(most()?, 256 + 128 - 16 + 32);
    assert_eq!((restarts(), pending(&server)?), (1, Some(false)));
    assert!(restart(&server, DatabaseKind::Mysql).is_err());

    let before = server.file(MARIADB.settings);
    server.memory.set(3915);
    server.broken.set("--verbose --help");
    assert!(configure(&server).is_err());
    assert_eq!(server.file(MARIADB.settings), before);
    server.broken.set("");

    let status = beside(&server)?.unwrap();
    assert_eq!(
        (status.kind, status.version.as_str()),
        (DatabaseKind::Mariadb, "12.3.4")
    );
    Ok(())
}

fn in_mariadb(mut body: serde_json::Value) -> serde_json::Value {
    body["site"]["kind"] = "mariadb".into();
    body
}

#[test]
fn a_database_server_opens_mariadb_for_one_address_and_closes_it_again() -> Result<()> {
    let server = Server::installed_with(&MARIADB);
    let role = "/var/lib/sokmo/role.json";
    server.files.borrow_mut().insert(role.into(), "\"database\"".into());
    assert!(
        remote(&server, &grant("shop", NEAR, HERE, false)).is_err(),
        "it is no MySQL"
    );

    let body = in_mariadb(grant("shop", NEAR, HERE, false));
    for _ in 0..2 {
        remote(&server, &body)?;
    }
    assert_eq!(server.restarts.get(), 1);
    assert_eq!(server.accounts(), ["shop@10.8.1.4", "shop@localhost"]);
    server.position("ufw allow from 10.8.1.4 to any port 3306 proto tcp comment MariaDB (Sokmo)");
    // MariaDB could write the statement down, so the password is in none.
    assert_eq!(server.called(PASSWORD), 0);
    assert!(
        server
            .file(&MARIADB.drop_in_path())
            .unwrap()
            .contains("database listen")
    );

    server.addresses.set("127.0.0.1");
    listen::refresh(&server)?;
    let listen = server.file(MARIADB.listen).unwrap();
    assert!(listen.contains("bind_address = 127.0.0.1\n"));
    server.addresses.set("127.0.0.1 10.8.2.8 203.0.113.9");
    remote(&server, &serde_json::json!({ "operation": "sizes" }))?;
    remote(&server, &in_mariadb(revoke("shop", true)))?;
    assert!(server.databases.borrow().is_empty() && server.accounts().is_empty());
    Ok(())
}

/// MariaDB learns the names of the files with the certificate only when it starts.
#[test]
fn public_access_to_mariadb_waits_for_a_start_with_the_certificate() -> Result<()> {
    let server = Server::installed_with(&MARIADB);
    let role = "/var/lib/sokmo/role.json";
    server.files.borrow_mut().insert(role.into(), "\"database\"".into());
    server.apps.set(1);
    let body = in_mariadb(grant("shop", "203.0.113.4", "203.0.113.9", true));
    let error = remote(&server, &body).unwrap_err().to_string();
    assert!(
        error.starts_with("Restart MariaDB on the database server to bind its public address"),
        "{error}"
    );
    assert!(server.accounts().is_empty() && server.called("ufw allow") == 0);
    restart(&server, DatabaseKind::Mariadb)?;
    remote(&server, &body)?;
    assert_eq!(
        server.called("REQUIRE SSL WITH MAX_USER_CONNECTIONS 31 ACCOUNT UNLOCK"),
        1
    );
    assert_eq!((server.restarts.get(), pending(&server)?), (1, Some(false)));

    // A new certificate comes without a restart.
    let certificate = in_mariadb(serde_json::json!({ "operation": "certificate", "site": site("shop") }));
    server.files.borrow_mut().remove("/etc/mysql/sokmo-tls/server.pem");
    remote(&server, &certificate)?;
    assert!(server.called("sql FLUSH SSL;") > 0);
    assert_eq!((server.called("RELOAD TLS"), server.restarts.get()), (0, 1));

    // One that listens there already, but began without a certificate, or with a part from somewhere else.
    for name in ["ssl_cert", "ssl_ca", "ssl_key"] {
        server.live.borrow_mut().insert(name.into(), "/etc/ssl/own.pem".into());
        let error = remote(&server, &body).unwrap_err().to_string();
        assert!(error.starts_with("Restart MariaDB on the database server"), "{error}");
        restart(&server, DatabaseKind::Mariadb)?;
        remote(&server, &body)?;
    }
    Ok(())
}

/// There may be no site, account or ownership mark left to ask about.
#[test]
fn database_exists_reads_only_the_catalogue_of_the_right_program() -> Result<()> {
    struct Catalogue(DatabaseKind, &'static str);

    impl Host for Catalogue {
        fn config(&self, path: &str) -> Result<Option<String>> {
            assert_eq!(path, STATE);
            Ok(Some(serde_json::json!({"kind":self.0, "version":"1"}).to_string()))
        }

        fn exists(&self, _: &str) -> Result<bool> {
            Ok(false)
        }

        fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!(program, "/usr/bin/timeout");
            let sql = std::str::from_utf8(input)?;
            assert!(sql.starts_with("SELECT COUNT(*)"));
            if self.0 == DatabaseKind::Postgresql {
                assert!(sql.contains("FROM pg_database WHERE datname = 'shop_before_20261223_040506'"));
            } else {
                assert!(args.contains(&Program::of(self.0)?.client));
                assert!(sql.contains("FROM information_schema.schemata WHERE schema_name = 'shop'"));
            }
            Ok(self.1.into())
        }
    }

    for kind in DatabaseKind::ALL {
        let name = if kind == DatabaseKind::Postgresql {
            "shop_before_20261223_040506"
        } else {
            "shop"
        };
        let request = serde_json::to_vec(&serde_json::json!({"kind":kind,"name":name}))?;
        let absent = exists(&Catalogue(kind, "0\n"), &request)?;
        assert!(!absent);
        keep("database-exists", &absent);
        assert!(exists(&Catalogue(kind, "1\n"), &request)?);
        for bad in ["", "0\n1", "unknown"] {
            assert!(exists(&Catalogue(kind, bad), &request).is_err());
        }
    }
    // The command takes its question before the check that nothing else gets input.
    let error = execute(&["exists"], b"{}").unwrap_err();
    assert_eq!(error.to_string(), "Invalid request");
    let mysql = Catalogue(DatabaseKind::Mysql, "0");
    assert!(exists(&mysql, br#"{"kind":"mariadb","name":"shop"}"#).is_err());
    for name in ["", "shop'", &"a".repeat(64)] {
        let request = serde_json::to_vec(&serde_json::json!({"kind":"postgresql","name":name}))?;
        assert!(exists(&mysql, &request).is_err());
    }
    Ok(())
}

#[test]
fn damaged_neighbour_does_not_hide_other_database_sizes() -> Result<()> {
    let server = Server::installed();
    crate::tests::three_records(&server)?;
    Host::install(&server, &crate::registry::path(2), Some("test-content"))?;
    server
        .databases
        .borrow_mut()
        .extend(["site_1".to_owned(), "site_3".to_owned()]);
    let text = sites::local_sizes(&server)?;
    assert!(text.lines().any(|line| line == "site_1|4096"));
    assert!(text.lines().any(|line| line == "site_3|4096"));
    assert!(text.contains("site 2") && text.contains("2.json") && !text.contains("test-content"));
    assert_eq!(text.lines().filter(|line| line.contains('|')).count(), 2);
    let warning: serde_json::Value = serde_json::from_str(text.lines().last().unwrap())?;
    assert!(warning["record_errors"][0].as_str().unwrap().contains("2.json"));
    assert_eq!(server.called("'site_2'"), 0);
    crate::tests::three_records(&server)?;
    Host::install(&server, &crate::registry::arrival_path(2), Some("{"))?;
    server.databases.borrow_mut().insert("site_2".into());
    let text = sites::local_sizes(&server)?;
    assert!(text.contains("2.arrival") && text.contains("site_2|4096"));
    assert_eq!(server.called("'site_2'"), 1);
    Ok(())
}

#[test]
fn mysql_leaves_panel_memory_beside_postgresql() -> Result<()> {
    let server = beside_postgresql(&MYSQL);
    Host::install(&server, "/etc/systemd/system/sokmo-web.service", Some("[Service]"))?;
    server.memory.set(1463);
    assert_eq!(reason(server.install("9.7")), JobProblem::ServerTooSmall);
    server.memory.set(3915);
    let text = settings(&server, &MYSQL)?.text();
    assert!(text.contains("max_connections = 150\n"), "{text}");
    Ok(())
}
