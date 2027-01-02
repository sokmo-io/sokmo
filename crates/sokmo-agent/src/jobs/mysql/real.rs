//! With a real MySQL or MariaDB, which `scripts/test-mysql-versions.sh` starts: its root is the current
//! user, over the socket that the programs know. `SOKMO_TEST_MYSQL_BIN` has the folder of the programs,
//! `SOKMO_TEST_MYSQL_DATA` the one of the data, and `SOKMO_TEST_DUMPS` one for the backups that another
//! version reads. The tests change nothing in a server whose data is in another folder.

use std::cell::RefCell;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use flate2::read::GzDecoder;

use super::super::dump_script;
use super::super::restore::tests::{Storage, download, seal, status};
use super::tests::packed;
use super::*;
use crate::host::System;

mod beside;

const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
const SHOP: &str = "sokmo_test_shop";
const OTHER: &str = "sokmo_test_other";
const TABLES: [&str; 3] = ["accounts", "odd `name", "orders"];

/// The same on every server, so that a backup of one version can be compared with another one.
const DATA: &str = r"
CREATE TABLE accounts (id INT PRIMARY KEY, name VARCHAR(40) NOT NULL, balance DECIMAL(12,2) NOT NULL,
    twice DECIMAL(13,2) AS (balance * 2) STORED, settings JSON, KEY by_name (name));
CREATE TABLE orders (id BIGINT PRIMARY KEY AUTO_INCREMENT, account_id INT NOT NULL, at DATETIME NOT NULL,
    FOREIGN KEY (account_id) REFERENCES accounts (id));
CREATE TABLE `odd ``name` (id INT PRIMARY KEY, data BLOB, note TEXT);
INSERT INTO accounts (id, name, balance, settings)
    WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 900)
    SELECT i, CONCAT('Zoë 🎁 ', i), i / 7, JSON_OBJECT('city', '京都', 'n', i) FROM n;
INSERT INTO orders (account_id, at)
    WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 900)
    SELECT i, '2026-12-24 05:00:00' + INTERVAL i MINUTE FROM n;
INSERT INTO `odd ``name` VALUES (1, UNHEX('000102090A0D1A22275C7F80C3A9FF'), '-- Dump completed\nDELIMITER ;;\n\\! x'),
    (2, NULL, '');
CREATE VIEW rich AS SELECT id, name FROM accounts WHERE balance > 100;
CREATE TRIGGER counts AFTER INSERT ON orders FOR EACH ROW UPDATE accounts SET balance = balance + 1 WHERE id = NEW.account_id;
CREATE FUNCTION two() RETURNS INT DETERMINISTIC RETURN 2;
CREATE PROCEDURE hello() SELECT two();
CREATE VIEW asks AS SELECT id, two() AS two FROM accounts;
CREATE EVENT tick ON SCHEDULE EVERY 1 DAY STARTS '2036-01-01 00:00:00' DO DELETE FROM orders WHERE id = 1;
";

/// Only MariaDB has these: a table that keeps its old rows, and numbers of their own.
const MORE_OF_MARIADB: &str = r"
CREATE TABLE prices (id INT PRIMARY KEY, price INT NOT NULL) WITH SYSTEM VERSIONING;
INSERT INTO prices VALUES (1, 10), (2, 20);
UPDATE prices SET price = price + 1;
CREATE SEQUENCE numbers START WITH 7;
CREATE TABLE places (id UUID PRIMARY KEY DEFAULT UUID(), ip INET6);
INSERT INTO places (ip) VALUES ('2001:db8::1');
";

/// The programs of one version in the place of those in `/usr/bin`, and what the last one got.
struct Real(String, RefCell<Vec<String>>);

/// Runs `timeout` as the agent does, and gives back what the client says about an error.
fn said(args: &[String], sql: &str) -> String {
    let mut child = Command::new("/usr/bin/timeout")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(!out.status.success() && error.contains("nowhere"), "{error}");
    error
}

impl Real {
    fn new() -> Self {
        Self(
            std::env::var("SOKMO_TEST_MYSQL_BIN").expect("SOKMO_TEST_MYSQL_BIN"),
            RefCell::default(),
        )
    }

    fn kind(&self) -> DatabaseKind {
        if PathBuf::from(&self.0).join("mariadb").exists() {
            DatabaseKind::Mariadb
        } else {
            DatabaseKind::Mysql
        }
    }
}

impl Host for Real {
    fn config(&self, path: &str) -> Result<Option<String>> {
        assert_eq!(path, "/var/lib/sokmo/database.json");
        Ok(Some(format!(r#"{{"kind":"{}","version":"1"}}"#, self.kind().key())))
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        match program {
            "/usr/bin/df" => Ok(format!("Avail\n{}\n", u64::MAX / 2)),
            "/usr/bin/timeout" => {
                let (usual, client) = (
                    format!("/usr/bin/{}", self.kind().key()),
                    format!("{}/{}", self.0, self.kind().key()),
                );
                let args: Vec<_> = args
                    .iter()
                    .map(|arg| if **arg == usual { &client } else { *arg })
                    .collect();
                self.1.replace(args.iter().map(|arg| arg.to_string()).collect());
                System.run(program, &args, input, allowed)
            }
            _ => anyhow::bail!("unexpected {program}"),
        }
    }
}

struct Fixture {
    host: Real,
    site: DatabaseIdentity,
    /// A server runs one job at a time.
    _alone: MutexGuard<'static, ()>,
}

/// Whether the script made this server for the tests. Any other one can hold the data of somebody.
fn made_for_tests(host: &Real) -> bool {
    let made = std::env::var("SOKMO_TEST_MYSQL_DATA").unwrap_or_default();
    let here = ask(host, "SELECT @@datadir;").unwrap();
    !made.is_empty() && here.trim().trim_end_matches('/') == made
}

impl Fixture {
    fn new() -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let host = Real::new();
        assert!(made_for_tests(&host), "this server was not made for the tests");
        let kind = host.kind();
        let more = if kind == DatabaseKind::Mariadb {
            MORE_OF_MARIADB
        } else {
            ""
        };
        let fixture = Self {
            host,
            site: DatabaseIdentity {
                name: SHOP.into(),
                owner: "owner-1".into(),
                kind,
            },
            _alone: ALONE.lock().unwrap_or_else(PoisonError::into_inner),
        };
        clean(&fixture.host, kind).unwrap();
        fixture.sql(&format!(
            "DROP DATABASE IF EXISTS {SHOP};
             DROP DATABASE IF EXISTS {OTHER};
             CREATE DATABASE {OTHER};
             CREATE TABLE {OTHER}.kept (id INT PRIMARY KEY);
             INSERT INTO {OTHER}.kept VALUES (7);
             CREATE DATABASE {SHOP} CHARACTER SET utf8mb4;
             USE {SHOP};
             {DATA}{more}"
        ));
        fixture
    }

    fn sql(&self, sql: &str) -> String {
        ask(&self.host, sql).unwrap().trim().to_owned()
    }

    fn mysql(&self) -> Mysql<'_, Real> {
        Mysql {
            host: &self.host,
            bin: &self.host.0,
            id: ID,
            database: &self.site,
        }
    }

    fn version(&self) -> String {
        version(self.site.kind, &self.sql("SELECT VERSION();")).unwrap()
    }

    /// What a backup job sends, before it is encrypted.
    fn back_up(&self) -> Vec<u8> {
        let mysql = self.mysql();
        let source = mysql.prepare().unwrap();
        assert_eq!((source.release, source.unsteady), (self.version(), vec![]));
        let mut packed = Vec::new();
        assert_eq!(
            dump_script(mysql.dump().unwrap(), &mut packed, |_| Ok(())).unwrap(),
            None
        );
        clean(&self.host, self.site.kind).unwrap();
        packed
    }

    /// Reads a backup as the job does. Returns also what the copy held, before the job removed it.
    fn read(&self, dump: &[u8]) -> (Option<JobProblem>, JobStatus, Option<Vec<String>>) {
        let (object, key) = seal(dump);
        let storage = Storage::new(object.clone(), []);
        let download = download(&storage.url, object.len(), &key);
        let (mut status, mut copy) = (status(ID), None);
        let problem = self
            .mysql()
            .restore(&mut status, &download, None, &mut |status| {
                if status.step == JobStep::CountingRows {
                    copy = Some(self.contents(&temporary(ID)));
                }
                Ok(())
            })
            .unwrap();
        if problem.is_some() {
            clean(&self.host, self.site.kind).unwrap();
        }
        (problem, status, copy)
    }

    /// The rows and the sum of each table, and what else the database has. Events are not in it: a test
    /// leaves them out.
    fn contents(&self, database: &str) -> Vec<String> {
        let mut found: Vec<_> = TABLES
            .iter()
            .map(|table| {
                let table = format!("`{database}`.`{}`", table.replace('`', "``"));
                let rows = self.sql(&format!("SELECT COUNT(*) FROM {table};"));
                let sum = self.sql(&format!("CHECKSUM TABLE {table};"));
                format!("{rows} rows, {}", sum.rsplit('\t').next().unwrap())
            })
            .collect();
        let others = self.sql(&format!(
            "SELECT CONCAT(table_type, ' ', table_name) FROM information_schema.tables WHERE table_schema = '{database}'
             UNION ALL SELECT CONCAT('TRIGGER ', trigger_name) FROM information_schema.triggers WHERE trigger_schema = '{database}'
             UNION ALL SELECT CONCAT(routine_type, ' ', routine_name) FROM information_schema.routines WHERE routine_schema = '{database}'
             UNION ALL SELECT CONCAT(constraint_type, ' ', table_name) FROM information_schema.table_constraints
                 WHERE constraint_schema = '{database}' AND constraint_type <> 'CHECK'
             ORDER BY 1;"
        ));
        found.extend(others.lines().map(Into::into));
        if self.site.kind == DatabaseKind::Mariadb {
            for sql in [
                format!(
                    "SELECT id, price, ROW_START, ROW_END FROM {database}.prices FOR SYSTEM_TIME ALL ORDER BY 1, 2;"
                ),
                format!("SELECT * FROM {database}.places;"),
                format!("SELECT next_not_cached_value FROM {database}.numbers;"),
            ] {
                found.push(self.sql(&sql));
            }
        }
        found
    }

    /// Every database and account of a job, and the rows of the other site.
    fn left(&self) -> (String, String) {
        (
            self.sql(
                "SELECT (SELECT COUNT(*) FROM mysql.user WHERE user REGEXP '^[0-9a-f]{32}$')
                    + (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name LIKE 'sokmo\\_restore\\_%');",
            ),
            self.sql(&format!("SELECT GROUP_CONCAT(id) FROM {OTHER}.kept;")),
        )
    }
}

fn untouched() -> (String, String) {
    ("0".into(), "7".into())
}

fn text(dump: &[u8]) -> String {
    let mut text = Vec::new();
    GzDecoder::new(dump).read_to_end(&mut text).unwrap();
    // The bytes in it are no text, and every one of them has to stay.
    text.into_iter().map(char::from).collect()
}

fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|byte| byte as u8).collect()
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_backup_comes_back_with_every_row() {
    let fixture = Fixture::new();
    let live = fixture.contents(SHOP);
    let dump = fixture.back_up();
    // The test leaves the event out, but the backup has it.
    assert!(text(&dump).contains("EVENT `tick`"));
    // Nor does it name who made the view, the routines, the trigger and the event.
    assert!(!text(&dump).contains("DEFINER="));

    let (problem, status, copy) = fixture.read(&dump);
    assert_eq!(problem, None);
    assert_eq!(copy.as_ref(), Some(&live));
    let restored = status.restored.unwrap();
    if fixture.site.kind == DatabaseKind::Mariadb {
        assert_eq!((restored.tables, restored.rows), (5, 1805));
    } else {
        assert_eq!((restored.tables, restored.rows), (3, 1802));
    }
    assert!(restored.bytes > 0);
    assert_eq!(status.release, Some(fixture.version()));
    assert_eq!(fixture.contents(SHOP), live);
    assert_eq!(fixture.left(), untouched());
}

/// A server with `ANSI_QUOTES` writes the account in double quotes, and a role of MariaDB has no host.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn accounts_in_double_quotes_and_roles_stay_out_of_a_backup() {
    let fixture = Fixture::new();
    fixture.sql(&format!(
        r#"USE {SHOP};
           SET SESSION sql_mode = 'ANSI_QUOTES';
           CREATE TRIGGER "ansi_counts" BEFORE INSERT ON "orders" FOR EACH ROW SET @seen = 1;
           CREATE FUNCTION "ansi_one"() RETURNS INT DETERMINISTIC RETURN 1;
           CREATE PROCEDURE "ansi_hello"() SELECT 1;
           CREATE EVENT "ansi_tick" ON SCHEDULE EVERY 1 DAY STARTS '2036-01-01 00:00:00' DO SET @seen = 1;
           CREATE VIEW "ansi_rich" AS SELECT "id" FROM "accounts";"#
    ));
    let of_a_role = fixture.site.kind == DatabaseKind::Mariadb;
    if of_a_role {
        fixture.sql(&format!(
            "USE {SHOP};
             CREATE OR REPLACE ROLE sokmo_test_role;
             GRANT ALL ON {SHOP}.* TO sokmo_test_role;
             CREATE DEFINER = sokmo_test_role TRIGGER role_counts BEFORE DELETE ON orders FOR EACH ROW SET @seen = 1;
             CREATE DEFINER = sokmo_test_role FUNCTION role_one() RETURNS INT DETERMINISTIC RETURN 1;
             CREATE DEFINER = sokmo_test_role PROCEDURE role_hello() SELECT 1;
             CREATE DEFINER = sokmo_test_role EVENT role_tick ON SCHEDULE EVERY 1 DAY STARTS '2036-01-01 00:00:00' DO SET @seen = 1;
             CREATE DEFINER = sokmo_test_role VIEW role_rich AS SELECT id FROM accounts;"
        ));
    }
    let live = fixture.contents(SHOP);
    let dump = fixture.back_up();
    if of_a_role {
        // The restore must work where the role is not known.
        fixture.sql("DROP ROLE sokmo_test_role;");
    }
    let text = text(&dump);
    let named: Vec<_> = text.lines().filter(|line| line.contains("DEFINER=")).collect();
    assert_eq!(named, [""; 0]);
    assert!(text.contains("ansi_tick") && text.contains("role_tick") == of_a_role);

    let (problem, _, copy) = fixture.read(&dump);
    assert_eq!(problem, None);
    assert_eq!(copy, Some(live));
    assert_eq!(fixture.left(), untouched());
}

/// What was made before the database got another character set comes with `ALTER DATABASE` around it.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_backup_after_a_change_of_the_character_set_names_no_database() {
    let fixture = Fixture::new();
    fixture.sql(&format!(
        "USE {SHOP};
         CREATE EVENT tock ON SCHEDULE EVERY 1 DAY STARTS '2036-01-01 00:00:00' DO SET @seen = 1;
         ALTER DATABASE {SHOP} CHARACTER SET latin1;"
    ));
    let live = fixture.contents(SHOP);
    let dump = fixture.back_up();
    let text = text(&dump);
    let altered: Vec<_> = text.lines().filter(|line| line.starts_with("ALTER DATABASE")).collect();
    // Before and after the trigger, the function, the procedure and each of the two events.
    assert_eq!(altered.len(), 10, "{altered:?}");
    assert!(altered.iter().all(|line| !line.contains(SHOP)), "{altered:?}");

    let (problem, _, copy) = fixture.read(&dump);
    assert_eq!(problem, None);
    assert_eq!(copy, Some(live));
    assert_eq!(fixture.left(), untouched());
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_backup_that_reaches_for_another_database_is_refused() {
    let fixture = Fixture::new();
    let live = fixture.contents(SHOP);
    let dump = text(&fixture.back_up());
    let first = dump.find("DROP TABLE IF EXISTS").unwrap();
    let with = |harm: &str| packed(bytes(&format!("{}{harm}\n{}", &dump[..first], &dump[first..])));
    // The place where it stands is no reason to refuse it.
    assert_eq!(fixture.read(&with("SELECT 1;")).0, None);
    for harm in [
        format!("INSERT INTO {OTHER}.kept VALUES (8);"),
        format!("DELETE FROM {SHOP}.orders;"),
        format!("USE {OTHER};"),
        format!("DROP DATABASE {OTHER};"),
        "SELECT * FROM mysql.user;".into(),
        "CREATE DATABASE sokmo_test_new;".into(),
    ] {
        assert_eq!(fixture.read(&with(&harm)).0, Some(JobProblem::RestoreFailed), "{harm}");
        assert_eq!(fixture.left(), untouched(), "{harm}");
        assert_eq!(fixture.contents(SHOP), live, "{harm}");
    }
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn cleanup_keeps_a_database_without_a_marked_job_account() {
    let fixture = Fixture::new();
    let kept = temporary("019b4d3c-7a00-7c3e-9b1a-0123456789ac");
    fixture.mysql().make_copy().unwrap();
    fixture.sql(&format!("CREATE DATABASE `{kept}`;"));

    clean(&fixture.host, fixture.site.kind).unwrap();
    let remaining = fixture.sql(&format!(
        "SELECT schema_name FROM information_schema.schemata WHERE schema_name IN ('{kept}', '{}');",
        temporary(ID)
    ));
    fixture.sql(&format!("DROP DATABASE IF EXISTS `{kept}`;"));
    assert_eq!(remaining, kept);
    assert_eq!(fixture.left(), untouched());
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_account_of_a_backup_reads_one_database_and_changes_nothing() {
    let fixture = Fixture::new();
    fixture.mysql().prepare().unwrap();
    let ask = |sql: String| ask_as(&fixture.host, &account(ID), &sql, "60", &[]);
    assert_eq!(
        ask(format!("SELECT COUNT(*) FROM {SHOP}.orders;")).unwrap().trim(),
        "900"
    );
    for sql in [
        format!("SELECT * FROM {OTHER}.kept;"),
        format!("DELETE FROM {SHOP}.orders;"),
        format!("CREATE TABLE {SHOP}.mine (id INT);"),
        "SELECT * FROM mysql.user;".into(),
    ] {
        assert!(ask(sql.clone()).is_err(), "{sql}");
    }
    clean(&fixture.host, fixture.site.kind).unwrap();
    assert_eq!(fixture.left(), untouched());
}

#[test]
#[ignore = "needs a real MySQL"]
fn mysql_counts_myisam_bytes_with_and_without_innodb() {
    let fixture = Fixture::new();
    if fixture.site.kind != DatabaseKind::Mysql {
        return;
    }
    let (mysql, copy) = (fixture.mysql(), temporary(ID));
    mysql.make_copy().unwrap();
    let size = format!(
        "SELECT data_length + index_length FROM information_schema.tables
         WHERE table_schema = '{copy}' AND table_name = 'searches';"
    );
    // Let MySQL cache the size before the rows arrive.
    fixture.sql(&format!(
        "CREATE TABLE {copy}.searches (id INT PRIMARY KEY, term TEXT) ENGINE = MyISAM;
         {size}
         INSERT INTO {copy}.searches VALUES (1, REPEAT('a', 60000)), (2, REPEAT('b', 60000));"
    ));
    let restored = mysql.count(&temporary(ID), 1).unwrap().unwrap();
    let myisam: u64 = fixture
        .sql(&format!("SET SESSION information_schema_stats_expiry = 0; {size}"))
        .parse()
        .unwrap();
    assert!(myisam > 120_000);
    assert_eq!((restored.tables, restored.rows, restored.bytes), (1, 2, myisam));

    // A table in memory has rows and takes no disk.
    fixture.sql(&format!(
        "CREATE TABLE {copy}.sessions (id INT PRIMARY KEY) ENGINE = MEMORY;
         INSERT INTO {copy}.sessions VALUES (1);
         CREATE TABLE {copy}.orders (id INT PRIMARY KEY) ENGINE = InnoDB;
         INSERT INTO {copy}.orders VALUES (1);"
    ));
    let innodb: u64 = fixture
        .sql(&format!(
            "SELECT file_size FROM information_schema.innodb_tablespaces WHERE name = '{copy}/orders';"
        ))
        .parse()
        .unwrap();
    assert!(innodb > 0);
    let restored = mysql.count(&temporary(ID), 3).unwrap().unwrap();
    assert_eq!(
        (restored.tables, restored.rows, restored.bytes),
        (3, 4, myisam + innodb)
    );
    clean(&fixture.host, fixture.site.kind).unwrap();
    assert_eq!(fixture.left(), untouched());
}

/// MariaDB has a list of files only for the tables of InnoDB.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_size_counts_the_tables_of_every_engine() {
    let fixture = Fixture::new();
    if fixture.site.kind != DatabaseKind::Mariadb {
        return;
    }
    let (mysql, copy) = (fixture.mysql(), temporary(ID));
    mysql.make_copy().unwrap();
    for engine in ["Aria", "MyISAM"] {
        fixture.sql(&format!(
            "CREATE OR REPLACE TABLE {copy}.searches (id INT PRIMARY KEY, term TEXT) ENGINE = {engine};
             INSERT INTO {copy}.searches VALUES (1, REPEAT('a', 60000)), (2, REPEAT('b', 60000));"
        ));
        let restored = mysql.count(&temporary(ID), 1).unwrap().unwrap();
        assert_eq!((restored.tables, restored.rows), (1, 2));
        assert!(
            (120_000..1_000_000).contains(&restored.bytes),
            "{engine}: {}",
            restored.bytes
        );
    }
    clean(&fixture.host, fixture.site.kind).unwrap();
    assert_eq!(fixture.left(), untouched());
}

/// Reads the backups that the versions before it left, and leaves its own.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_backup_of_an_older_version_comes_back_and_one_of_a_newer_version_does_not() {
    let fixture = Fixture::new();
    let here = fixture.version();
    let folder = PathBuf::from(std::env::var("SOKMO_TEST_DUMPS").expect("SOKMO_TEST_DUMPS"));
    // What each database held, because the moments of old rows and made names differ from run to run.
    let contents = |of: &str| folder.join(format!("{of}.json"));
    fs::write(contents(&here), serde_json::to_vec(&fixture.contents(SHOP)).unwrap()).unwrap();
    fs::write(folder.join(&here), fixture.back_up()).unwrap();
    for entry in fs::read_dir(&folder).unwrap() {
        let entry = entry.unwrap();
        let of = entry.file_name().into_string().unwrap();
        if of.ends_with(".json") {
            continue;
        }
        let (problem, status, copy) = fixture.read(&fs::read(entry.path()).unwrap());
        println!("{here} with a backup of {of}: {problem:?}");
        if main_version(&of) > main_version(&here) {
            assert_eq!((problem, copy), (Some(JobProblem::OlderPostgres), None));
        } else {
            assert_eq!(problem, None);
            let held: Vec<String> = serde_json::from_slice(&fs::read(contents(&of)).unwrap()).unwrap();
            assert_eq!(copy, Some(held), "{of}");
        }
        assert_eq!(status.release, Some(of));
        assert_eq!(fixture.left(), untouched());
    }
}

/// The statements for the database of a site, and who comes in with them.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_site_gets_its_database_and_loses_it_again() {
    use crate::database::sites;

    const PASSWORD: &str = "OnlyAnExample0123456789abcdefghi";
    let fixture = Fixture::new();
    let site = |name: &str, owner: &str| DatabaseIdentity {
        name: name.into(),
        owner: owner.into(),
        kind: fixture.site.kind,
    };
    let (own, foreign) = (site("sokmo_test_new", "owner-2"), site("sokmo_test_new", "owner-3"));
    let source = "203.0.113.7".parse().unwrap();
    let found = |site: &DatabaseIdentity| {
        use sokmo_engine::mysql::{Found, find_sql};
        let answer = fixture.sql(&find_sql(site.kind, &site.name).unwrap());
        assert!(!answer.contains('*'), "a hash left the server");
        Found::read(&answer, &site.owner)
    };
    use sokmo_engine::mysql::Found;
    assert_eq!(found(&own), Found::Nothing);
    let make = |encrypted: bool| {
        let sql = sokmo_engine::mysql::create_sql(own.kind, &own.name, PASSWORD, &own.owner, source, encrypted, &[]);
        fixture.sql(&sql.unwrap());
    };
    make(false);
    make(true);
    assert_eq!(found(&own), Found::Own(vec!["203.0.113.7".into(), "localhost".into()]));
    assert_eq!(found(&foreign), Found::Foreign);
    // One with a password that a person made is nobody's.
    fixture.sql("DROP USER IF EXISTS sokmo_test_person; CREATE USER sokmo_test_person IDENTIFIED BY 'Example1';");
    assert_eq!(found(&site("sokmo_test_person", "owner-2")), Found::Foreign);
    fixture.sql("DROP USER sokmo_test_person;");

    // The program that reads for a report cannot change anything.
    fixture.sql("CREATE TABLE sokmo_test_new.orders (id INT PRIMARY KEY);");
    let ask = |sql: &str| ask_as(&fixture.host, &own.name, sql, "60", &[]);
    assert_eq!(ask("SELECT COUNT(*) FROM sokmo_test_new.orders;").unwrap().trim(), "0");
    for sql in [
        "INSERT INTO sokmo_test_new.orders VALUES (1);",
        "SELECT * FROM sokmo_test_other.kept;",
        "SELECT * FROM mysql.global_priv;",
    ] {
        assert!(ask(sql).is_err(), "{sql}");
    }
    let sql = sokmo_engine::mysql::facts_sql(own.kind, &own.name).unwrap();
    let facts = ask_as(&fixture.host, "root", &sql, "60", &["--raw"]).unwrap();
    assert!(
        sokmo_engine::mysql::read_facts(&facts)
            .unwrap()
            .contains(r#""tables":1"#),
        "{facts}"
    );
    let sizes = sokmo_engine::mysql::sizes_sql(own.kind, &[&own.name]).unwrap();
    assert!(fixture.sql(&sizes).starts_with("sokmo_test_new\t"));

    // What fails is never repeated with what is in it. The client itself says it, so this looks there.
    let failing = "SELECT 'planted' FROM nowhere.at_all;";
    ask_as(&fixture.host, "root", failing, "60", &[]).unwrap_err();
    let args = fixture.host.1.take();
    assert!(!said(&args, failing).contains("planted"));
    let repeats = "--skip-print-query-on-error";
    if args.iter().any(|arg| arg == repeats) {
        let loud: Vec<_> = args.into_iter().filter(|arg| arg != repeats).collect();
        assert!(
            said(&loud, failing).contains("planted"),
            "the option is not needed any more"
        );
    }

    let hosts = ["203.0.113.7".to_owned(), "localhost".to_owned()];
    fixture.sql(&sokmo_engine::mysql::lock_sql(&own.name, &hosts).unwrap());
    assert!(ask("SELECT 1;").is_err());
    let open = sokmo_engine::mysql::connections_sql(&own.name).unwrap();
    sites::disconnect(&fixture.host, own.kind, &open).unwrap();
    fixture.sql(&sokmo_engine::mysql::drop_sql(&own.name, &hosts).unwrap());
    assert_eq!(found(&own), Found::Nothing);
}

/// Neither program has a mark on a copy, so the answer says that nobody knows.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn what_is_there_beside_the_database_is_not_known() {
    let fixture = Fixture::new();
    let site = DatabaseIdentity {
        name: "sokmo_test_marked".into(),
        owner: "owner-2".into(),
        kind: fixture.site.kind,
    };
    let look = |site: &DatabaseIdentity| {
        let ask = sokmo_engine::copies::AskCopies {
            database: site.clone(),
            job: None,
        };
        crate::copies::execute(&fixture.host, &serde_json::to_vec(&ask).unwrap())
    };
    assert!(look(&site).is_err());
    let source = "203.0.113.7".parse().unwrap();
    let password = "OnlyAnExample0123456789abcdefghi";
    let sql = sokmo_engine::mysql::create_sql(site.kind, &site.name, password, &site.owner, source, false, &[]);
    fixture.sql(&sql.unwrap());
    let found = look(&site).unwrap();
    assert_eq!((found.live, found.copies), (true, None));
    let mut other = site.clone();
    other.owner = "owner-3".into();
    assert!(look(&other).is_err());

    assert!(!left(&fixture.host, ID).unwrap());
    let copy = temporary(ID);
    fixture.sql(&format!("CREATE DATABASE `{copy}`;"));
    assert!(left(&fixture.host, ID).unwrap());
    fixture.sql(&format!(
        "DROP DATABASE `{copy}`; CREATE USER '{}'@'localhost';",
        account(ID)
    ));
    assert!(left(&fixture.host, ID).unwrap());
    fixture.sql(&format!("DROP USER '{}'@'localhost';", account(ID)));
    crate::database::sites::revoke(&fixture.host, &site, true).unwrap();
    assert!(look(&site).is_err());
}

/// The database must still be sending rows when the reader stops.
fn paused_dump(mut command: Command) -> (bool, bool, usize) {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut start = vec![0; 1024 * 1024];
    child.stdout.as_mut().unwrap().read_exact(&mut start).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(5));
    let end = child.wait_with_output().unwrap();
    let mut script = Script::keep(io::sink());
    script.write_all(&start).unwrap();
    script.write_all(&end.stdout).unwrap();
    let payload_bytes = start.iter().chain(&end.stdout).filter(|&&byte| byte == b'~').count();
    (end.status.success(), script.whole(), payload_bytes)
}

#[test]
#[ignore = "needs a real MariaDB"]
fn mariadb_finishes_a_dump_when_the_reader_pauses_longer_than_the_old_limit() {
    if Real::new().kind() != DatabaseKind::Mariadb {
        return;
    }
    let fixture = Fixture::new();
    fixture.sql(&format!(
        "USE {SHOP};
         CREATE TABLE payload (id INT PRIMARY KEY, body TEXT);
         INSERT INTO payload SELECT id, REPEAT('~', 16384) FROM orders;"
    ));
    let mysql = fixture.mysql();
    mysql.prepare().unwrap();

    struct Reset<'a>(&'a Fixture, u32);
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            self.0.sql(&format!("SET GLOBAL net_write_timeout = {};", self.1));
            clean(&self.0.host, DatabaseKind::Mariadb).unwrap();
        }
    }
    let read = "SELECT @@GLOBAL.net_write_timeout;";
    let _reset = Reset(&fixture, fixture.sql(read).parse().unwrap());
    // Build the same command, then override the limit before its connection opens.
    let without = mysql.dump().unwrap();
    fixture.sql("SET GLOBAL net_write_timeout = 2;");
    let (success, whole, payload_bytes) = paused_dump(without);
    assert!(!success && !whole && payload_bytes < 900 * 16384);
    assert_eq!(fixture.sql(read), "2");
    let with = mysql.dump().unwrap();
    assert_eq!(fixture.sql(read), "21600");
    assert_eq!(paused_dump(with), (true, true, 900 * 16384));
}
