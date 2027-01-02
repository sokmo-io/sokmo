//! With recorded answers and small scripts in the place of the programs. A real one is in `real.rs`,
//! and a whole server is what `scripts/test-agent-mysql.sh backups` is for.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;

use flate2::{Compression, write::GzEncoder};
use sokmo_engine::job::JobStep;

use super::super::restore::tests::{Storage, download, seal, status};
use super::super::script::DUMP;
use super::*;

mod keep;

const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
const ACCOUNT: &str = "019b4d3c7a007c3e9b1a0123456789ab";
const COPY: &str = "sokmo_restore_019b4d3c7a007c3e9b1a0123456789ab";
const OLD: &str = "sokmo_restore_019b4d3c7a007c3e9b1a0123456789ac";

struct Server {
    /// Every statement, with the account that asked it.
    asked: RefCell<Vec<(String, String)>>,
    version: &'static str,
    free: Cell<u64>,
    live: Option<u64>,
    refuse_copy: bool,
    refuse_login: bool,
    refuse_query: Option<&'static str>,
    /// What a job before left.
    left: RefCell<String>,
    /// The connections that are still open, one answer each time.
    open: RefCell<Vec<&'static str>>,
    counts: &'static str,
    write_timeout: Option<&'static str>,
    refuse_change: bool,
    /// The copies of the site that are there, and the marks of those that are complete.
    copies: String,
    /// The events of the copy, with their names in hex.
    events_on: &'static str,
    defaults: &'static str,
}

impl Server {
    fn kind(&self) -> DatabaseKind {
        if self.version.contains("MariaDB") {
            DatabaseKind::Mariadb
        } else {
            DatabaseKind::Mysql
        }
    }

    fn site(&self) -> DatabaseIdentity {
        DatabaseIdentity {
            name: "shop".into(),
            owner: "owner-1".into(),
            kind: self.kind(),
        }
    }

    fn job<'a>(&'a self, database: &'a DatabaseIdentity) -> Mysql<'a, Self> {
        Mysql {
            host: self,
            bin: "/usr/bin",
            id: ID,
            database,
        }
    }
}

impl Host for Server {
    fn config(&self, path: &str) -> Result<Option<String>> {
        assert_eq!(path, "/var/lib/sokmo/database.json");
        Ok(Some(format!(r#"{{"kind":"{}","version":"1"}}"#, self.kind().key())))
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        if program == "/usr/bin/df" {
            assert_eq!(args.last(), Some(&"/var/lib/mysql"));
            return Ok(format!("Avail\n{}\n", self.free.get()));
        }
        let client = format!("/usr/bin/{}", self.kind().key());
        assert_eq!((program, args[2]), ("/usr/bin/timeout", client.as_str()));
        assert!(args.contains(&"--no-defaults") && args.contains(&"--protocol=socket"));
        let user = args.iter().find_map(|arg| arg.strip_prefix("--user=")).unwrap();
        let sql = String::from_utf8(input.to_vec()).unwrap();
        self.asked.borrow_mut().push((user.to_owned(), sql.clone()));
        ensure!(!self.refuse_copy || !sql.contains("CREATE USER"), "account refused");
        if sql.contains("SUM(file_size)") || sql.contains("schemata s") {
            assert_eq!(args[1], "60");
        }
        ensure!(
            !self.refuse_query.is_some_and(|query| sql.contains(query)),
            "query timed out"
        );
        match sql.as_str() {
            "SELECT 1;" => {
                assert_eq!(user, ACCOUNT);
                let asked = self.asked.borrow();
                let made = |copy: &&str| {
                    asked
                        .iter()
                        .any(|(_, sql)| sql.contains(&format!("CREATE DATABASE `{copy}`")))
                };
                let copy = args.iter().find_map(|arg| arg.strip_prefix("--database=")).unwrap();
                assert!(made(&copy), "{copy}");
                assert_eq!(args[1], "15");
                ensure!(!self.refuse_login, "login refused");
                Ok("1\n".into())
            }
            "SELECT @@GLOBAL.net_write_timeout;" => Ok(self.write_timeout.context("read failed")?.into()),
            "SET GLOBAL net_write_timeout = 21600;" => {
                ensure!(!self.refuse_change, "change failed");
                Ok(String::new())
            }
            _ => Ok(self.answer(&sql)),
        }
    }

    fn session_poll_interval(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

impl Server {
    fn answer(&self, sql: &str) -> String {
        if sql.starts_with("SELECT 'account'") {
            self.left.borrow().clone()
        } else if sql.starts_with("SELECT 'copy'") {
            self.copies.clone()
        } else if sql.starts_with("SELECT default_character_set_name") {
            self.defaults.into()
        } else if sql.contains("FROM information_schema.events") {
            self.events_on.into()
        } else if sql == "SELECT @@GLOBAL.max_allowed_packet;" {
            "3145728\n".into()
        } else if sql.starts_with("CREATE") || sql.starts_with("DROP") || sql.starts_with("ALTER") {
            if sql.starts_with("DROP") {
                self.left.borrow_mut().clear();
            }
            String::new()
        } else if sql.starts_with("KILL") {
            String::new()
        } else if sql.contains("processlist") {
            self.open.borrow_mut().pop().unwrap_or_default().to_owned()
        } else if sql.contains("VERSION()") {
            format!("{}\n", self.version)
        } else if sql.contains("engine <> 'InnoDB' ORDER BY") {
            "searches\nold\u{202e}log\n".into()
        } else if sql.contains("schemata s") {
            self.live.map(|size| format!("shop\t{size}\n")).unwrap_or_default()
        } else if sql.starts_with("SELECT COUNT(*) FROM information_schema.schemata") {
            "0".into()
        } else if sql.contains("CONCAT('SELECT COUNT(*)") {
            format!("SELECT COUNT(*) FROM `{COPY}`.`orders`;\n")
        } else if match self.kind() {
            DatabaseKind::Mariadb => sql.starts_with("SELECT COUNT(*) FROM `"),
            _ => sql.contains("innodb_parallel_read_threads"),
        } {
            self.counts.into()
        } else if sql.contains(match self.kind() {
            DatabaseKind::Mariadb => "FROM information_schema.innodb_sys_tablespaces",
            _ => "information_schema.innodb_tablespaces",
        }) {
            "114688\n".into()
        } else {
            panic!("unexpected {sql}")
        }
    }
}

fn server() -> Server {
    Server {
        asked: RefCell::default(),
        version: "9.7.4",
        free: Cell::new(1 << 40),
        live: Some(1 << 30),
        refuse_copy: false,
        refuse_login: false,
        refuse_query: None,
        left: RefCell::default(),
        open: RefCell::default(),
        counts: "3\n",
        write_timeout: Some("60\n"),
        refuse_change: false,
        copies: String::new(),
        events_on: "off\t7469636B\n",
        defaults: "utf8mb4\tutf8mb4_unicode_ci\n",
    }
}

fn mariadb() -> Server {
    Server {
        version: "12.3.4-MariaDB-ubu2404",
        ..server()
    }
}

/// The parts that are not in every dump of MariaDB are in `real.rs`.
fn mariadb_dump() -> String {
    DUMP.replace(
        "-- MySQL dump 10.13  Distrib 9.7.4, for Linux (x86_64)",
        "/*M!999999\\- enable the sandbox mode */ \n-- MariaDB dump 10.20-12.3.4-MariaDB, for debian-linux-gnu (x86_64)",
    )
    .replace("Server version\t9.7.4", "Server version\t12.3.4-MariaDB-ubu2404")
}

pub fn packed(text: impl AsRef<[u8]>) -> Vec<u8> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::new(3));
    packed.write_all(text.as_ref()).unwrap();
    packed.finish().unwrap()
}

/// Reads an object as the job does. `mysql` is a shell script in the place of the client.
fn read(server: &Server, object: Vec<u8>, key: &str, mysql: &str) -> (Option<JobProblem>, JobStatus, String) {
    read_as(server, object, key, mysql, None)
}

fn read_as(
    server: &Server,
    object: Vec<u8>,
    key: &str,
    mysql: &str,
    keep_as: Option<&str>,
) -> (Option<JobProblem>, JobStatus, String) {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join(server.kind().key());
    sokmo_engine::runner::write_program(
        &program,
        format!("#!/bin/sh\nPATH=/bin:/usr/bin\ncd {}\n{mysql}\n", dir.path().display()),
    )
    .unwrap();
    let bytes = object.len();
    let storage = Storage::new(object, []);
    let download = download(&storage.url, bytes, key);
    let mut status = JobStatus {
        database: server.kind(),
        ..status(ID)
    };
    let site = server.site();
    let mysql = Mysql {
        host: server,
        bin: dir.path().to_str().unwrap(),
        id: ID,
        database: &site,
    };
    let mut steps = Vec::new();
    let problem = mysql
        .restore(&mut status, &download, keep_as, &mut |status| {
            steps.push(status.step);
            Ok(())
        })
        .unwrap();
    if problem.is_none() {
        assert_eq!(
            steps,
            [JobStep::RestoringData, JobStep::BuildingIndexes, JobStep::CountingRows]
        );
    }
    if let Ok(args) = fs::read_to_string(dir.path().join("args")) {
        assert!(args.lines().any(|arg| arg == format!("--user={ACCOUNT}")), "{args}");
    }
    let read = fs::read_to_string(dir.path().join("read")).unwrap_or_default();
    (problem, status, read)
}

fn try_text(server: &Server, text: &str, mysql: &str) -> (Option<JobProblem>, JobStatus, String) {
    let (object, key) = seal(&packed(text));
    read(server, object, &key, mysql)
}

const READ: &str = "printf '%s\\n' \"$@\" >args; cat >read";

fn all(server: &Server, user: &str) -> String {
    let asked = server.asked.borrow();
    asked
        .iter()
        .filter(|(who, _)| who == user)
        .map(|(_, sql)| sql.as_str())
        .collect()
}

#[test]
fn the_copy_size_asks_for_fresh_sizes_of_tables_outside_innodb() {
    for server in [server(), mariadb()] {
        let mysql = Mysql {
            host: &server,
            bin: "/usr/bin",
            id: ID,
            database: &server.site(),
        };
        mysql.count(COPY, 1).unwrap().unwrap();
        let asked = server.asked.borrow();
        let (_, sql) = asked.iter().find(|(_, sql)| sql.contains("SUM(file_size)")).unwrap();
        assert!(sql.contains("SUM(data_length + index_length)"), "{sql}");
        assert!(
            sql.contains(&format!(
                "table_schema = '{COPY}' AND engine NOT IN ('InnoDB', 'MEMORY')"
            )),
            "{sql}"
        );
        if server.kind() == DatabaseKind::Mysql {
            assert!(
                sql.starts_with("SET SESSION information_schema_stats_expiry = 0;"),
                "{sql}"
            );
        } else {
            assert!(!sql.contains("information_schema_stats_expiry"), "{sql}");
        }
    }
}

#[test]
fn a_test_reads_the_backup_with_an_account_that_has_only_the_copy() {
    let server = server();
    let (problem, status, read) = try_text(&server, DUMP, READ);
    assert_eq!(problem, None);
    assert_eq!(status.release.as_deref(), Some("9.7.4"));
    let restored = status.restored.unwrap();
    assert_eq!((restored.tables, restored.rows, restored.bytes), (1, 3, 114_688));
    assert!(read.contains("INSERT INTO `orders`") && read.ends_with("-- Dump completed on 2026-12-24  5:00:01\n"));
    assert!(!read.contains("EVENT"));

    let root = all(&server, "root");
    assert!(root.contains(&format!("CREATE DATABASE `{COPY}`")));
    assert!(root.contains(&format!(
        "CREATE USER '{ACCOUNT}'@'localhost' IDENTIFIED WITH auth_socket AS 'root' COMMENT 'sokmo:job'"
    )));
    let grants: Vec<_> = root.split(';').filter(|sql| sql.contains("GRANT")).collect();
    assert_eq!(grants.len(), 1);
    assert!(grants[0].contains(&format!(
        r"ON `{}`.* TO '{ACCOUNT}'@'localhost'",
        COPY.replace('_', "\\_")
    )));
    for right in ["ALL", "EVENT", "*.*", "GRANT OPTION", "shop"] {
        assert!(!grants[0].contains(right), "{right}");
    }
    // Root never reads what came with the backup, and nothing touches the site's database.
    assert!(!root.contains("COUNT(*)") && all(&server, ACCOUNT).contains("COUNT(*)"));
    assert!(!root.contains("`shop`"));
}

#[test]
fn cleanup_requires_the_marked_account_of_that_copy() {
    for server in [server(), mariadb()] {
        server
            .left
            .replace(format!("copy\t{OLD}\naccount\t{ACCOUNT}\ncopy\t{COPY}\n"));
        clean(&server, server.kind()).unwrap();
        let root = all(&server, "root");
        let mark = if server.kind() == DatabaseKind::Mariadb {
            "JSON_VALUE(priv, '$.authentication_string') = 'sokmo:job'"
        } else {
            "JSON_UNQUOTE(JSON_EXTRACT(user_attributes, '$.metadata.comment')) = 'sokmo:job'"
        };
        assert!(root.contains(mark));
        assert!(!root.contains(OLD));
        assert!(root.contains(&format!("DROP DATABASE IF EXISTS `{COPY}`")));
        assert!(root.contains(&format!("DROP USER IF EXISTS '{ACCOUNT}'@'localhost'")));
    }
}

#[test]
fn an_old_copy_without_an_account_does_not_stop_a_backup() {
    for server in [server(), mariadb()] {
        server.left.replace(format!("copy\t{OLD}\naccount\t{ACCOUNT}\n"));
        server.job(&server.site()).prepare().unwrap();
        let root = all(&server, "root");
        assert!(!root.contains(OLD));
        assert!(root.contains(&format!("DROP DATABASE IF EXISTS `{COPY}`")));
        assert!(root.find("DROP USER").unwrap() < root.find("CREATE USER").unwrap());
    }
}

#[test]
fn the_account_and_grant_come_before_the_copy() {
    for server in [server(), mariadb()] {
        server.job(&server.site()).make_copy().unwrap();
        let root = all(&server, "root");
        let mark = if server.kind() == DatabaseKind::Mariadb {
            "OR unix_socket AS 'sokmo:job'"
        } else {
            "COMMENT 'sokmo:job'"
        };
        let grant = root.find("GRANT SELECT").unwrap();
        assert!(root.find(&format!("CREATE USER '{ACCOUNT}'@'localhost'")).unwrap() < grant);
        assert!(root.find(mark).unwrap() < grant);
        assert!(grant < root.find(&format!("CREATE DATABASE `{COPY}`")).unwrap());
        assert!(root.contains(&format!(
            "ON `{}`.* TO '{ACCOUNT}'@'localhost'",
            COPY.replace('_', "\\_")
        )));
    }
}

#[test]
fn a_job_never_claims_an_existing_database_with_its_id() {
    for server in [server(), mariadb()] {
        server.left.replace(format!("copy\t{COPY}\n"));
        let site = server.site();
        let mysql = server.job(&site);
        let error = mysql.make_copy().unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&JobProblem::ForeignDatabase));
        assert!(mysql.prepare().is_err());
        clean(&server, server.kind()).unwrap();
        let root = all(&server, "root");
        assert!(!root.contains("CREATE USER") && !root.contains("CREATE DATABASE") && !root.contains("DROP"));
    }
}

#[test]
fn a_restore_test_reports_a_foreign_database_before_reading_into_it() {
    let server = server();
    server.left.replace(format!("copy\t{COPY}\n"));
    let (problem, _, read) = try_text(&server, DUMP, READ);
    assert_eq!(problem, Some(JobProblem::ForeignDatabase));
    assert!(read.is_empty());
}

#[test]
fn what_a_test_made_is_removed_after_its_connections() {
    let server = server();
    server.left.replace(format!("account\t{ACCOUNT}\ncopy\t{COPY}\n"));
    server.open.replace(vec!["", "17\n"]);
    clean(&server, DatabaseKind::Mysql).unwrap();
    let asked = all(&server, "root");
    let at = |text: &str| asked.find(text).unwrap_or_else(|| panic!("no {text}"));
    assert!(at("ACCOUNT LOCK") < at("KILL 17;"));
    assert!(at("KILL 17;") < at(&format!("DROP DATABASE IF EXISTS `{COPY}`")));
    assert!(at("DROP DATABASE") < at(&format!("DROP USER IF EXISTS '{ACCOUNT}'@'localhost'")));

    // Nothing to do, and names that are not from a job.
    for left in [
        "",
        "copy\tsokmo_restore_mine\naccount\tshop\ncopy\tshop\n",
        "copy\tsokmo_restore_019b4d3c7a007c3e9b1a0123456789a`\n",
    ] {
        server.asked.borrow_mut().clear();
        server.left.replace(left.into());
        clean(&server, DatabaseKind::Mysql).unwrap();
        assert_eq!(server.asked.borrow().len(), 1, "{left}");
    }
}

#[test]
fn a_test_says_why_a_backup_does_not_come_back() {
    let server = server();
    let said = |script: &str| try_text(&server, DUMP, script).0;
    let refused =
        "cat >/dev/null; echo \"ERROR 1044 (42000) at line 9: Access denied to database 'other'\" >&2; exit 1";
    assert_eq!(said(refused), Some(JobProblem::RestoreFailed));
    // It can end long before the last byte.
    assert_eq!(said("exit 1"), Some(JobProblem::RestoreFailed));
    let full = "cat >/dev/null; echo \"ERROR 1114 (HY000) at line 9: The table 'orders' is full\" >&2; exit 1";
    assert_eq!(said(full), Some(JobProblem::RestoreFailed));
    server.free.set((1 << 30) + RESERVE);
    let small = Server {
        live: Some(1),
        ..self::server()
    };
    small.free.set(2 * RESERVE - 1);
    let (problem, status, _) = try_text(&small, DUMP, full);
    assert_eq!(problem, Some(JobProblem::DiskSpace));
    assert_eq!(status.space.unwrap().free, 2 * RESERVE - 1);

    // A table that did not come back.
    let less = Server {
        counts: "",
        ..self::server()
    };
    assert_eq!(try_text(&less, DUMP, READ).0, Some(JobProblem::RestoreIncomplete));
}

#[test]
fn a_file_that_is_no_whole_dump_of_mysql_is_damaged() {
    let server = server();
    let damaged = Some(JobProblem::BackupDamaged);
    assert_eq!(try_text(&server, "PGDMP", READ).0, damaged);
    // Whole for gzip and age, but mysqldump did not end.
    let cut = &DUMP[..DUMP.find("-- Dump completed on").unwrap()];
    assert_eq!(try_text(&server, cut, READ).0, damaged);
    let packed = packed(DUMP);
    for part in [&packed[..packed.len() - 1], &packed[..40], b"not gzip"] {
        let (object, key) = seal(part);
        assert_eq!(read(&server, object, &key, READ).0, damaged);
    }
    let (object, key) = seal(&packed);
    let short = object[..object.len() - 1].to_vec();
    assert_eq!(read(&server, short, &key, READ).0, damaged);
    assert_eq!(
        read(&server, object, &"0a".repeat(16), READ).0,
        Some(JobProblem::BackupKey)
    );
}

#[test]
fn nothing_is_made_for_a_newer_backup_or_without_room() {
    let old = Server {
        version: "8.4.13",
        ..server()
    };
    let (problem, status, _) = try_text(&old, DUMP, READ);
    assert_eq!(problem, Some(JobProblem::OlderPostgres));
    assert_eq!(status.release.as_deref(), Some("9.7.4"));
    assert!(!all(&old, "root").contains("CREATE"));

    let full = server();
    full.free.set(1 << 30);
    let (problem, status, _) = try_text(&full, DUMP, READ);
    assert_eq!(problem, Some(JobProblem::DiskSpace));
    assert_eq!(status.space.unwrap().needed, (1 << 30) + RESERVE);
    assert!(!all(&full, "root").contains("CREATE"));

    // An older one comes back, and so does one of another small version.
    assert_eq!(try_text(&server(), &DUMP.replace("9.7.4", "8.4.13"), READ).0, None);
    assert_eq!(try_text(&server(), &DUMP.replace("9.7.4", "9.7.9"), READ).0, None);
}

#[test]
fn a_dump_reads_with_an_account_that_can_change_nothing() {
    let server = server();
    let site = server.site();
    let mysql = Mysql {
        host: &server,
        bin: "/usr/bin",
        id: ID,
        database: &site,
    };
    let source = mysql.prepare().unwrap();
    assert_eq!(source.release, "9.7.4");
    // The app chose these names.
    assert_eq!(source.unsteady, ["searches", "old?log"]);
    let root = all(&server, "root");
    assert!(root.contains(&format!(
        "GRANT SELECT, SHOW VIEW, EXECUTE, TRIGGER, EVENT ON `shop`.* TO '{ACCOUNT}'@'localhost';"
    )));
    assert_eq!(root.matches("GRANT").count(), 2);

    let command = mysql.dump().unwrap();
    assert_eq!(command.get_program(), "/usr/bin/mysqldump");
    assert!(!all(&server, "root").contains("net_write_timeout"));
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(args[0], "--no-defaults");
    assert_eq!(args.last(), Some(&"shop"));
    assert!(args.contains(&format!("--user={ACCOUNT}").as_str()));
    for option in [
        "--single-transaction",
        "--skip-lock-tables",
        "--quick",
        "--routines",
        "--triggers",
        "--events",
        "--set-gtid-purged=OFF",
        "--no-tablespaces",
    ] {
        assert!(args.contains(&option), "{option}");
    }
    assert!(!args.iter().any(|arg| arg.contains("password")));

    let command = mysql.client(COPY).unwrap();
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert!(args.contains(&"--binary-mode") && args.contains(&"--local-infile=0"));
    assert!(args.contains(&format!("--database={COPY}").as_str()) && !args.contains(&"--force"));
}

#[test]
fn a_test_with_mariadb_uses_its_own_words() {
    let server = mariadb();
    let (problem, status, read) = try_text(&server, &mariadb_dump(), READ);
    assert_eq!(problem, None);
    assert_eq!(status.release.as_deref(), Some("12.3.4"));
    let restored = status.restored.unwrap();
    assert_eq!((restored.tables, restored.rows, restored.bytes), (1, 3, 114_688));
    assert!(read.contains("INSERT INTO `orders`") && !read.contains("EVENT"));
    let root = all(&server, "root");
    assert!(root.contains(&format!(
        "CREATE USER '{ACCOUNT}'@'localhost' IDENTIFIED VIA unix_socket AS 'root' OR unix_socket AS 'sokmo:job';"
    )));
    assert!(root.contains("mysql.global_priv") && !root.contains("user_attributes"));

    // A backup of one never goes to the other.
    let damaged = Some(JobProblem::BackupDamaged);
    assert_eq!(try_text(&server, DUMP, READ).0, damaged);
    assert_eq!(try_text(&self::server(), &mariadb_dump(), READ).0, damaged);
    let old = Server {
        version: "11.8.10-MariaDB-ubu2404",
        ..mariadb()
    };
    assert_eq!(try_text(&old, &mariadb_dump(), READ).0, Some(JobProblem::OlderPostgres));
}

#[test]
fn a_dump_of_mariadb_has_the_old_rows_and_no_right_on_the_whole_server() {
    let server = mariadb();
    let site = server.site();
    let mysql = Mysql {
        host: &server,
        bin: "/usr/bin",
        id: ID,
        database: &site,
    };
    assert_eq!(mysql.prepare().unwrap().release, "12.3.4");
    let root = all(&server, "root");
    assert_eq!((root.matches("GRANT").count(), root.matches("*.*").count()), (1, 0));
    assert!(root.contains("EVENT, SHOW CREATE ROUTINE ON `shop`.* TO"));

    let command = mysql.dump().unwrap();
    assert_eq!(command.get_program(), "/usr/bin/mariadb-dump");
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!((args[0], args.last()), ("--no-defaults", Some(&"shop")));
    assert!(args.contains(&"--dump-history") && args.contains(&"--single-transaction"));
    assert!(args.contains(&"--skip-ssl"));
    assert!(!args.iter().any(|arg| arg.contains("gtid") || arg.contains("password")));

    let command = mysql.client(COPY).unwrap();
    assert_eq!(command.get_program(), "/usr/bin/mariadb");
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    for option in [
        "--sandbox",
        "--skip-ssl",
        "--binary-mode",
        "--skip-print-query-on-error",
        "--comments",
        "--local-infile=0",
    ] {
        assert!(args.contains(&option), "{option}");
    }
}

#[test]
fn mariadb_checks_the_wait_before_the_dump_even_when_it_cannot_change_it() {
    let read = "SELECT @@GLOBAL.net_write_timeout;";
    let raise = "SET GLOBAL net_write_timeout = 21600;";
    for (write_timeout, refuse_change, expected) in [
        (Some("60\n"), false, vec![read, raise]),
        (Some("21600"), false, vec![read]),
        (Some("86400"), false, vec![read]),
        (None, false, vec![read]),
        (Some("unknown"), false, vec![read]),
        (Some("2"), true, vec![read, raise]),
    ] {
        let server = Server {
            write_timeout,
            refuse_change,
            ..mariadb()
        };
        let dir = tempfile::tempdir().unwrap();
        let mysql = Mysql {
            host: &server,
            bin: dir.path().to_str().unwrap(),
            id: ID,
            database: &server.site(),
        };
        sokmo_engine::runner::write_program(dir.path().join("mariadb-dump"), "#!/bin/sh\necho started\n").unwrap();
        let mut command = mysql.dump().unwrap();
        let asked = server.asked.borrow();
        let calls: Vec<_> = asked.iter().map(|(who, sql)| (who.as_str(), sql.as_str())).collect();
        assert_eq!(calls, expected.into_iter().map(|sql| ("root", sql)).collect::<Vec<_>>());
        assert_eq!(command.output().unwrap().stdout, b"started\n");
    }
}

#[test]
fn restore_problems_with_unreadable_sizes_say_nothing_about_the_backup() {
    struct Unreadable;
    impl Host for Unreadable {
        fn config(&self, _: &str) -> Result<Option<String>> {
            Ok(None)
        }

        fn run(&self, _: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            Ok("shop\tunknown".into())
        }
    }
    for server in [server(), mariadb()] {
        let database = server.site();
        let mysql = Mysql {
            host: &Unreadable,
            bin: "/usr/bin",
            id: ID,
            database: &database,
        };
        let error = mysql.short_of(1).unwrap_err();
        assert_eq!(
            serde_json::to_value(error.downcast_ref::<JobProblem>()).unwrap(),
            "database_unreadable"
        );
    }
}

#[test]
fn restore_problems_signing_in_to_the_copy_are_about_setup() {
    for mut server in [server(), mariadb()] {
        server.refuse_login = true;
        let error = server.job(&server.site()).make_copy().unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseSetupFailed));
    }
}

#[test]
fn restore_problems_making_the_account_are_about_setup() {
    for mut server in [server(), mariadb()] {
        server.refuse_copy = true;
        let error = server.job(&server.site()).make_copy().unwrap_err();
        assert_eq!(
            serde_json::to_value(error.downcast_ref::<JobProblem>()).unwrap(),
            "database_setup_failed"
        );
    }
}

#[test]
fn restore_problems_recheck_a_missing_size_once() {
    for mut server in [server(), mariadb()] {
        server.live = None;
        let error = server.job(&server.site()).short_of(1).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseMissing));
        assert_eq!(
            all(&server, "root")
                .matches("SELECT COUNT(*) FROM information_schema.schemata")
                .count(),
            1
        );
    }
}

#[test]
fn mysql_copy_queries_can_fail_after_import() {
    for mut server in [server(), mariadb()] {
        for sql in ["SELECT CONCAT", "orders", "SUM(file_size)"] {
            server.refuse_query = Some(sql);
            let error = server.job(&server.site()).count(COPY, 1).unwrap_err();
            assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseUnavailable), "{sql}");
        }
        server.refuse_query = None;
        assert_eq!(
            server.job(&server.site()).count(COPY, 2).unwrap(),
            Err(JobProblem::RestoreIncomplete)
        );
    }
}
