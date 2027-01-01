use base64::{Engine, prelude::BASE64_STANDARD};
use sokmo_engine::job::{JobAnswer, JobWork};

use super::super::super::{Jobs, Lane};
use super::*;

const PROGRAM: &str = r#"
test "$(cat)" = dump || exit 1
case "$1" in
  --list) echo '1; 3079 3 EXTENSION - pg_trgm' ;;
  --create)
    test "$2 $3 $4" = '--schema-only --file=- --use-list=/dev/null' || exit 1
    echo "CREATE DATABASE other WITH TEMPLATE = template0 ENCODING = 'LATIN1' LOCALE_PROVIDER = libc LOCALE = 'C';" ;;
  --no-owner) test "$2 $3" = '--no-privileges --exit-on-error' || exit 1 ;;
  *) exit 1 ;;
esac"#;

struct Server {
    live: &'static str,
    login: &'static str,
    free: u64,
    bytes: Cell<u64>,
    create: &'static str,
    changed: &'static str,
    sql: RefCell<String>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            live: "0|0",
            login: "42",
            free: u64::MAX,
            bytes: Cell::default(),
            create: "",
            changed: "never",
            sql: RefCell::default(),
        }
    }
}

impl Host for Server {
    fn run(&self, program: &str, _: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        match program {
            "/usr/bin/pg_lsclusters" => return Ok("18 main 5432 online postgres".into()),
            "/usr/bin/df" => return Ok(self.free.to_string()),
            _ => {}
        }
        let sql = std::str::from_utf8(input)?;
        self.sql.borrow_mut().push_str(sql);
        ensure!(!sql.contains("sokmo.preview=on"), "copy is busy");
        for (part, answer) in [
            ("count(*) FILTER", self.live),
            ("SELECT coalesce((SELECT oid FROM pg_roles", self.login),
            ("pg_available_extension_versions", "pg_trgm true\npostgis false"),
            ("pg_catalog.pg_extension", "plpgsql\npostgis"),
            ("SHOW data_directory", "/data"),
            ("max_wal_size", "0\n7"),
            ("SELECT count(*) FROM pg_class", "0\n2"),
            ("pg_database_size", "100"),
        ] {
            if sql.contains(part) {
                return Ok(answer.into());
            }
        }
        if sql.contains(self.changed) && sql.contains("FOR SHARE") {
            assert!(sql.contains("NOT EXISTS (SELECT FROM pg_database WHERE datname = 'shop')"));
            assert!(sql.contains("r.oid = 42") && sql.contains("m.description = 'sokmo:owner-1'"));
            assert!(sql.contains("r.rolname = 'shop' AND r.rolcanlogin"));
            assert!(sql.find("FOR SHARE") < sql.find(self.changed));
            return Ok("changed".into());
        }
        if sql.contains(":SQLSTATE") {
            return Ok(self.create.into());
        }
        Ok(String::new())
    }
}

impl Server {
    fn restore(&self, program: &str) -> JobStatus {
        let folder = tempfile::tempdir().unwrap();
        let jobs = Jobs {
            host: self,
            lane: Lane::Jobs,
            dir: folder.path().into(),
            pipes: folder.path().into(),
            lock: folder.path().join("lock"),
        };
        let (object, key) = seal(b"dump");
        self.bytes.set(object.len() as u64);
        let url = format!("data:;base64,{}", BASE64_STANDARD.encode(&object));
        let work = JobWork::RestoreDatabase {
            database: shop(),
            download: download(&url, object.len(), &key),
            keep_as: Some(copy_name("shop", Copy::Restored, NAMES[0])),
            allow_missing: true,
        };
        let mut report = status(RESTORE_ID);
        let problem = jobs
            .restore(&mut report, &work, |version| Programs {
                prefix: ["/bin/sh", "-c", program].map(Into::into).into(),
                ..Programs::of(version)
            })
            .unwrap();
        let state = if problem.is_some() {
            JobState::Failed
        } else {
            JobState::Succeeded
        };
        jobs.end(&mut report, state, problem).unwrap();
        jobs.read(&report.id).unwrap().unwrap()
    }
}

#[test]
fn a_missing_database_takes_only_the_text_settings_from_the_dump() {
    let server = Server::default();
    let report = server.restore(PROGRAM);
    assert_eq!(report.problem, None);
    assert_eq!(report.restored.unwrap().bytes, 100);
    let sql = server.sql.borrow();
    assert!(!sql.contains("pg_catalog.pg_extension") && !sql.contains("pg_database_size('shop')"));
    assert!(!sql.contains("other") && !sql.contains("ALTER DATABASE \"shop\""));
    assert!(sql.contains("ENCODING 'LATIN1' LC_COLLATE 'C' LC_CTYPE 'C' LOCALE_PROVIDER libc"));
    assert!(sql.contains("RENAME TO \"shop_restored_"));
    assert!(sql.contains("rolcanlogin") && sql.contains("sokmo:owner-1") && sql.contains("42"));
}

#[test]
fn a_present_database_still_supplies_the_encoding_size_and_extensions() {
    let server = Server {
        live: "1|1",
        ..Server::default()
    };
    let report = server.restore(
        &PROGRAM
            .replace("pg_trgm", "postgis")
            .replace("--create)", "--create) exit 1;"),
    );
    assert_eq!(report.problem, None);
    let sql = server.sql.borrow();
    assert!(sql.contains("pg_encoding_to_char") && sql.contains("pg_database_size('shop')"));
    assert!(sql.contains("CREATE EXTENSION \"postgis\""));
}

#[test]
fn no_live_database_can_vouch_for_a_privileged_extension() {
    let server = Server::default();
    let report = server.restore(&PROGRAM.replace("pg_trgm", "postgis"));
    assert_eq!(report.problem, Some(JobProblem::ExtensionsNotAllowed));
    assert_eq!(report.missing, ["postgis"]);
    assert!(!server.sql.borrow().contains("CREATE ROLE"));
}

#[test]
fn no_live_size_still_needs_room_for_the_log_and_reserve() {
    let server = Server {
        free: 1,
        ..Server::default()
    };
    let report = server.restore(PROGRAM);
    assert_eq!(report.problem, Some(JobProblem::DiskSpace));
    let bytes = server.bytes.get();
    assert_eq!(report.space.unwrap().needed, RESERVE + 4 * bytes + 7);
}

#[test]
fn a_restore_rechecks_the_login_and_database_in_the_worker() {
    for (live, login, problem) in [
        ("1|0", "42", JobProblem::DatabaseNotOwned),
        ("?", "42", JobProblem::DatabaseUnreadable),
        ("0|0", "0", JobProblem::DatabaseNotOwned),
        ("0|0", "", JobProblem::DatabaseUnreadable),
    ] {
        let server = Server {
            live,
            login,
            ..Server::default()
        };
        assert_eq!(server.restore(PROGRAM).problem, Some(problem));
        assert!(!server.sql.borrow().contains("CREATE ROLE"));
    }
}

#[test]
fn a_changed_login_or_a_new_database_stops_the_copy() {
    for changed in ["CREATE ROLE", "OWNER TO", "RENAME TO"] {
        let server = Server {
            changed,
            ..Server::default()
        };
        let report = server.restore(PROGRAM);
        assert_eq!(report.problem, Some(JobProblem::DatabaseNotOwned), "{changed}");
        assert!(report.restored.is_none());
        let sql = server.sql.borrow();
        assert!(!sql.contains("DROP DATABASE \"shop\"") && !sql.contains("ALTER ROLE \"shop\""));
    }
}

#[test]
fn unreadable_settings_and_an_unavailable_locale_have_their_own_saved_reasons() {
    for (create, encoding, reason) in [
        ("00000", "UNKNOWN", "backup_locale_unknown"),
        ("22023", "LATIN1", "database_locale_unavailable"),
    ] {
        let server = Server {
            create,
            ..Server::default()
        };
        let report = server.restore(&PROGRAM.replace("LATIN1", encoding));
        assert_eq!(serde_json::to_value(report.problem).unwrap(), reason);
        assert!(!server.sql.borrow().contains("OWNER TO"));
        crate::kept_answers::keep(
            &format!("job-status.{}", reason.replace('_', "-")),
            &JobAnswer::Job(report),
        );
    }
}

#[test]
fn the_dump_definition_accepts_only_known_settings() {
    let start = "CREATE DATABASE a WITH TEMPLATE = template0 ENCODING = 'UTF8' LOCALE_PROVIDER = ";
    for (name, settings, wanted) in [
        ("a", "libc LOCALE = 'ms_MY.UTF-8'", "LC_CTYPE 'ms_MY.UTF-8'"),
        (
            "a",
            "libc LC_COLLATE = 'C' LC_CTYPE = 'C.UTF-8'",
            "LC_COLLATE 'C' LC_CTYPE 'C.UTF-8'",
        ),
        (
            r#""a ""b""""#,
            "icu LOCALE = 'C.UTF-8' ICU_LOCALE = 'ms-MY' ICU_RULES = '&a < g'",
            "ICU_RULES '&a < g'",
        ),
        (
            "a",
            "builtin LOCALE = 'C' BUILTIN_LOCALE = 'C.UTF-8'",
            "BUILTIN_LOCALE 'C.UTF-8'",
        ),
        (
            "a",
            "libc LOCALE = 'C' COLLATION_VERSION = '2.36' TABLESPACE = \"big-disk\"",
            "LOCALE_PROVIDER libc",
        ),
    ] {
        let line = format!("{start}{settings};").replace(" a ", &format!(" {name} "));
        let sql = locale::parse(&line).unwrap_or_else(|| panic!("{line}")).sql();
        assert!(sql.contains(wanted), "{sql}");
        assert!(!sql.contains("big-disk") && !sql.contains("2.36") && !sql.contains('"'));
    }
    let line = format!("{start}libc LOCALE = 'C';");
    assert_eq!(
        locale::parse(&line.to_ascii_lowercase()).unwrap().sql(),
        "TEMPLATE template0 ENCODING 'UTF8' LC_COLLATE 'c' LC_CTYPE 'c' LOCALE_PROVIDER libc"
    );
    for bad in [
        line.replace("UTF8", "UT'F8"),
        line.replace("UTF8", "FAKE"),
        line.replace("UTF8", "SJIS"),
        line.replace("'C'", "'C''x'"),
        line.replace("'C'", "'C\0'"),
        line.replace("'C'", "'C\\'"),
        line.replace("'C'", &format!("'{}'", "x".repeat(100_000))),
        line.replace(" a ", " \"a\"x\" "),
        line.replace(" a ", " a/*x*/ "),
        line.replace("libc", "unknown"),
        line.replace("libc", "icu"),
        line.replace("LOCALE =", "LC_CTYPE ="),
        line.replace("template0", "template1"),
        line.replace(';', " OWNER = x;"),
        line.replace(';', " TABLESPACE;"),
        line.replace(';', " LOCALE = 'D';"),
        line.replace(';', " TABLESPACE = 'x';"),
        line.replace(';', " ICU_RULES = 'x';"),
        format!("{line} -- comment"),
        format!("{line} SELECT 1;"),
        format!("{line}\nSELECT 1;"),
        format!("{line}\n{line}"),
        "SELECT 1;".into(),
    ] {
        assert!(locale::parse(&bad).is_none(), "accepted {bad}");
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_dropped_database_keeps_its_encoding_locale_and_rows_in_the_copy() {
    let cluster = OldCluster::new();
    for (name, settings) in [
        ("gone_utf8", "ENCODING 'UTF8' LOCALE_PROVIDER libc LOCALE 'C.UTF-8'"),
        ("gone_latin", "ENCODING 'LATIN1' LOCALE_PROVIDER libc LOCALE 'C'"),
        (
            "gone_icu",
            "ENCODING 'UTF8' LOCALE_PROVIDER icu LOCALE 'C' ICU_LOCALE 'ms-MY'",
        ),
    ] {
        let fixture = Fixture::on(cluster.port, name, &format!(" TEMPLATE template0 {settings}"));
        let live = &fixture.database.name;
        let copy = copy_name(live, Copy::Restored, NAMES[0]);
        let of = |database: &str| {
            fixture.sql(
                "postgres",
                &format!(
                    "SELECT jsonb_object_agg(key, value) FROM pg_database d, jsonb_each(to_jsonb(d))
                     WHERE datname = '{database}' AND (key ~ 'locale|locprovider|rules'
                     OR key IN ('encoding', 'datcollate', 'datctype'));"
                ),
            )
        };
        fixture.sql(
            live,
            "INSERT INTO users (email) VALUES (convert_from(decode('5a6feb', 'hex'), 'LATIN1'));",
        );
        let rows = "SELECT count(*), md5(string_agg(email, ',' ORDER BY id)) FROM users;";
        let expected = (of(live), fixture.sql(live, rows));
        let (object, key) = seal(&fixture.dump());
        fixture.sql("postgres", &format!("DROP DATABASE \"{live}\";"));
        let bytes = object.len();
        let storage = Storage::new(object, []);
        let download = download(&storage.url, bytes, &key);
        let mut status = status(&fixture.id);
        let problem = fixture
            .restore()
            .run(&mut status, &download, Some(&copy), true, &mut |_| Ok(()))
            .unwrap();
        assert_eq!(problem, None, "{name}");
        assert_eq!(status.restored.unwrap().rows, 40_011);
        assert_eq!((of(&copy), fixture.sql(&copy, rows)), expected);
        assert_eq!(fixture.left(), [copy]);
    }
}

#[test]
fn only_one_database_definition_is_read_from_the_schema_output() {
    let read = |script: &str| {
        let programs = Programs {
            prefix: ["/bin/sh", "-c", script].map(Into::into).into(),
            ..Programs::of("18")
        };
        locale::read(&programs, b"dump")
    };
    let line = "CREATE DATABASE a WITH TEMPLATE = template0 ENCODING = 'UTF8' LOCALE_PROVIDER = libc LOCALE = 'C';";
    let output = |text: &str| read(&format!("cat >/dev/null; cat <<'END'\n{text}\nEND"));
    let normal = format!("-- dump\n\\restrict ab\nSET statement_timeout = 0;\n{line}\n\\unrestrict ab\n\\connect a");
    assert!(output(&normal).is_ok());
    for text in [
        "SET statement_timeout = 0;".into(),
        format!("{line}\nSELECT 1;"),
        format!("SELECT 1;\n{line}"),
        format!("{normal}\n{line}"),
        format!("{line}\n-- stray comment"),
    ] {
        assert_eq!(
            output(&text).unwrap_err().downcast_ref(),
            Some(&JobProblem::BackupLocaleUnknown)
        );
    }
    let large = "cat >/dev/null; head -c 70000 /dev/zero";
    assert_eq!(
        read(large).unwrap_err().downcast_ref(),
        Some(&JobProblem::BackupLocaleUnknown)
    );
    assert_eq!(
        read("exit 126").unwrap_err().downcast_ref(),
        Some(&JobProblem::DatabaseUnavailable)
    );
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_locale_absent_from_postgresql_has_its_own_reason() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "no_locale", "");
    fixture.sql("postgres", &format!("DROP DATABASE \"{}\";", fixture.database.name));
    let login = crate::jobs::sweep::source(&fixture.host, &fixture.database, true)
        .unwrap()
        .unwrap();
    let locale = locale::parse(
        "CREATE DATABASE a WITH TEMPLATE = template0 ENCODING = 'UTF8' LOCALE_PROVIDER = libc LOCALE = 'sokmo_missing';"
    ).unwrap();
    let error = fixture
        .restore()
        .create(&[], &Source::Backup { login, locale })
        .unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseLocaleUnavailable));
}

#[test]
fn the_unfinished_copy_leaves_personal_logins_for_the_switch() {
    let server = Server::default();
    assert_eq!(server.restore(PROGRAM).problem, None);
    let sql = server.sql.borrow();
    assert!(!sql.contains("ALTER DEFAULT PRIVILEGES") && !sql.contains("GRANT CONNECT"));
}

#[test]
fn a_kept_restore_publishes_its_name_before_looking_up_readers_and_survives_a_busy_copy() {
    let server = Server {
        live: "1|1",
        ..Server::default()
    };
    assert_eq!(server.restore(PROGRAM).problem, None);
    let sql = server.sql.borrow();
    let (_, rename) = sql.split_once("RENAME TO").unwrap();
    let (publish, open) = rename.split_once("COMMIT;").unwrap();
    assert!(publish.contains("sokmo.preview") && !publish.contains("GRANT CONNECT"));
    let (prepare, connect) = open.split_once("GRANT CONNECT").unwrap();
    assert!(prepare.contains("statement_timeout") && prepare.contains("lock_timeout"));
    assert!(prepare.contains("BEGIN;") && prepare.contains("pg_roles"));
    assert!(prepare.contains("REVOKE INSERT") && prepare.contains("GRANT SELECT"));
    assert!(connect.contains("COMMIT;"));
}
