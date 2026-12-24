//! With a real MySQL, which `scripts/test-mysql-versions.sh` starts: its root is the current user, over the
//! socket that the programs know. `SOKMO_TEST_MYSQL_BIN` has the folder of the programs, and
//! `SOKMO_TEST_DUMPS` one for the backups that another version reads.

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use flate2::read::GzDecoder;

use super::super::dump_script;
use super::super::restore::tests::{Storage, download, seal, status};
use super::tests::packed;
use super::*;
use crate::host::System;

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

/// The programs of one version in the place of those in `/usr/bin`.
struct Real(String);

impl Host for Real {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        match program {
            "/usr/bin/df" => Ok(format!("Avail\n{}\n", u64::MAX / 2)),
            "/usr/bin/timeout" => {
                let mysql = format!("{}/mysql", self.0);
                let args: Vec<_> = args
                    .iter()
                    .map(|arg| if *arg == "/usr/bin/mysql" { &mysql } else { *arg })
                    .collect();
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

impl Fixture {
    fn new() -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        let fixture = Self {
            host: Real(std::env::var("SOKMO_TEST_MYSQL_BIN").expect("SOKMO_TEST_MYSQL_BIN")),
            site: DatabaseIdentity {
                name: SHOP.into(),
                owner: "owner-1".into(),
                kind: DatabaseKind::Mysql,
            },
            _alone: ALONE.lock().unwrap_or_else(PoisonError::into_inner),
        };
        clean(&fixture.host).unwrap();
        fixture.sql(&format!(
            "DROP DATABASE IF EXISTS {SHOP};
             DROP DATABASE IF EXISTS {OTHER};
             CREATE DATABASE {OTHER};
             CREATE TABLE {OTHER}.kept (id INT PRIMARY KEY);
             INSERT INTO {OTHER}.kept VALUES (7);
             CREATE DATABASE {SHOP} CHARACTER SET utf8mb4;
             USE {SHOP};
             {DATA}"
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
        version(&self.sql("SELECT VERSION();")).unwrap()
    }

    /// What a backup job sends, before it is encrypted.
    fn back_up(&self) -> Vec<u8> {
        let mysql = self.mysql();
        let source = mysql.prepare().unwrap();
        assert_eq!((source.release, source.unsteady), (self.version(), vec![]));
        let mut packed = Vec::new();
        assert_eq!(dump_script(mysql.mysqldump(), &mut packed, |_| Ok(())).unwrap(), None);
        clean(&self.host).unwrap();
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
            .test(&mut status, &download, &mut |status| {
                if status.step == JobStep::CountingRows {
                    copy = Some(self.contents(&temporary(ID)));
                }
                Ok(())
            })
            .unwrap();
        if problem.is_some() {
            clean(&self.host).unwrap();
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
#[ignore = "needs a local MySQL"]
fn a_backup_comes_back_with_every_row() {
    let fixture = Fixture::new();
    let live = fixture.contents(SHOP);
    let dump = fixture.back_up();
    // The test leaves the event out, but the backup has it.
    assert!(text(&dump).contains("EVENT `tick`"));

    let (problem, status, copy) = fixture.read(&dump);
    assert_eq!(problem, None);
    assert_eq!(copy.as_ref(), Some(&live));
    let restored = status.restored.unwrap();
    assert_eq!((restored.tables, restored.rows), (3, 1802));
    assert!(restored.bytes > 0);
    assert_eq!(status.release, Some(fixture.version()));
    assert_eq!(fixture.contents(SHOP), live);
    assert_eq!(fixture.left(), untouched());
}

#[test]
#[ignore = "needs a local MySQL"]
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
#[ignore = "needs a local MySQL"]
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
    clean(&fixture.host).unwrap();
    assert_eq!(fixture.left(), untouched());
}

/// Reads the backups that the versions before it left, and leaves its own.
#[test]
#[ignore = "needs a local MySQL"]
fn a_backup_of_an_older_version_comes_back_and_one_of_a_newer_version_does_not() {
    let fixture = Fixture::new();
    let here = fixture.version();
    let folder = PathBuf::from(std::env::var("SOKMO_TEST_DUMPS").expect("SOKMO_TEST_DUMPS"));
    fs::write(folder.join(&here), fixture.back_up()).unwrap();
    for entry in fs::read_dir(&folder).unwrap() {
        let entry = entry.unwrap();
        let of = entry.file_name().into_string().unwrap();
        let (problem, status, copy) = fixture.read(&fs::read(entry.path()).unwrap());
        println!("MySQL {here} with a backup of {of}: {problem:?}");
        if main_version(&of) > main_version(&here) {
            assert_eq!((problem, copy), (Some(JobProblem::OlderPostgres), None));
        } else {
            assert_eq!((problem, copy), (None, Some(fixture.contents(SHOP))));
        }
        assert_eq!(status.release, Some(of));
        assert_eq!(fixture.left(), untouched());
    }
}
