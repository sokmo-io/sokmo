use super::*;
use sokmo_engine::agent::NewDatabaseLogin;
use sokmo_engine::database::LoginAccess;

fn preparation() -> String {
    struct Capture;
    impl Host for Capture {
        fn run(&self, program: &str, _: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            Ok(format!("{program}\n{}", std::str::from_utf8(input)?))
        }
    }
    Restore {
        host: &Capture,
        programs: Programs::of("18"),
        version: 18,
        id: OTHER_JOB,
        database: &shop(),
    }
    .prepare_live("shop_restored_20261223_040506", 16385, None)
    .unwrap()
}

#[test]
fn live_grants_have_the_time_of_the_switch_job() {
    let command = preparation();
    assert!(!command.contains("/usr/bin/timeout"));
    assert!(command.contains("SET statement_timeout = 0;"));
    assert!(command.contains("SET LOCAL lock_timeout = 0;"));
}

#[test]
fn only_sessions_still_present_after_termination_block_live_grants() {
    let command = preparation();
    let (_, drain) = command.split_once("PERFORM pg_terminate_backend").unwrap();
    let (asked, checked) = drain.split_once("pg_stat_clear_snapshot()").unwrap();
    let (checked, _) = checked.split_once("GRANT INSERT").unwrap();
    let sessions = "FROM pg_stat_activity WHERE datid = 16385 AND usename = ANY";
    assert!(asked.contains(sessions));
    assert!(checked.contains(sessions) && checked.contains("RAISE EXCEPTION"));
}

impl Fixture {
    pub(super) fn person(&self, suffix: &str, access: LoginAccess) -> String {
        let login = NewDatabaseLogin {
            name: format!("{}_{suffix}", self.database.name),
            access,
            password: random().unwrap(),
        };
        logins::add(&self.host, &self.database, &login).unwrap();
        login.name
    }

    pub(super) fn as_person(&self, database: &str, login: &str, sql: &str) -> Result<String> {
        let output = self
            .programs()
            .command("psql")
            .args(self.host.reach())
            .args([
                "-XAtqw",
                "-v",
                "VERBOSITY=verbose",
                "-U",
                login,
                "-d",
                database,
                "-c",
                sql,
            ])
            .output()?;
        ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        Ok(String::from_utf8(output.stdout)?)
    }

    fn read_only(&self, database: &str, login: &str) {
        let read = "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM names),
                    (SELECT count(*) FROM app.\"TABLE DATA\"), last_value FROM users_id_seq;";
        let counts = self.as_person(database, login, read).unwrap();
        let (rows, value) = counts.trim().rsplit_once('|').unwrap();
        assert!(matches!(rows, "20000|20000|20000" | "20001|20001|20000"));
        assert!(value.parse::<u64>().unwrap() >= 20000);
        for sql in [
            "INSERT INTO users (email) VALUES ('another@example.com');",
            "UPDATE users SET email = email WHERE false;",
            "DELETE FROM users WHERE false;",
            "DELETE FROM names WHERE false;",
            "CREATE TABLE public.extra(i int);",
            "CREATE SCHEMA extra;",
            "CREATE TEMP TABLE extra(i int);",
            "SELECT nextval('users_id_seq');",
        ] {
            let error = self.as_person(database, login, sql).unwrap_err();
            assert!(error.to_string().contains("42501"), "{sql} {error:#}");
        }
    }

    fn live_writer(&self, login: &str) {
        let live = &self.database.name;
        let sql = "BEGIN; INSERT INTO users (email) VALUES ('new@example.com');
                   UPDATE users SET email = 'again@example.com' WHERE email = 'new@example.com';
                   DELETE FROM users WHERE email = 'again@example.com'; SELECT nextval('users_id_seq'); ROLLBACK;";
        self.as_person(live, login, sql).unwrap();
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn only_the_sites_people_can_read_a_kept_copy_even_when_added_later() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "preview", "");
    let other = Fixture::on(cluster.port, "other", "");
    let stranger = other.person("report", LoginAccess::Read);
    let reader = fixture.person("reader", LoginAccess::Read);
    let writer = fixture.person("writer", LoginAccess::Write);
    let copy = restore_for_switch(&fixture);
    fixture.read_only(&copy, &reader);
    fixture.read_only(&copy, &writer);
    let foreign = restore_for_switch(&other);
    let later = fixture.person("later", LoginAccess::Write);
    assert!(fixture.as_person(&foreign, &later, "SELECT 1;").is_err());
    fixture.read_only(&copy, &later);
    fixture.live_writer(&later);
    assert!(fixture.as_person(&copy, &stranger, "SELECT 1;").is_err());
    fixture
        .as_person(&copy, &fixture.database.name, "CREATE TABLE app.extra(i int);")
        .unwrap();
    let oid = fixture.sql(
        "postgres",
        &format!("SELECT oid FROM pg_database WHERE datname = '{copy}'"),
    );
    assert_eq!(fixture.restore().remove(&copy, None).unwrap(), None);
    assert_eq!(
        fixture.sql(
            "postgres",
            &format!("SELECT count(*) FROM pg_shdepend WHERE dbid = {oid}")
        ),
        "0"
    );
    fixture.sql(
        "postgres",
        &format!(r#"CREATE DATABASE "{copy}"; REVOKE ALL ON DATABASE "{copy}" FROM PUBLIC;"#),
    );
    assert!(fixture.as_person(&copy, &later, "SELECT 1;").is_err());
    fixture.live_writer(&later);
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
    logins::remove(&other.host, &other.database, None).unwrap();
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_failed_rename_and_going_back_leave_writes_only_on_live() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "back", "");
    let live = &fixture.database.name;
    let writer = fixture.person("writer", LoginAccess::Write);
    let reader = fixture.person("reader", LoginAccess::Read);
    let copy = restore_for_switch(&fixture);
    let before = copy_name(live, Copy::Before, NAMES[1]);
    let mut restore = fixture.restore();
    restore.id = OTHER_JOB;
    fixture.sql("postgres", &format!(r#"CREATE DATABASE "{before}";"#));
    assert_eq!(restore.switch(&copy, &before).unwrap(), Some(JobProblem::SwitchFailed));
    fixture.read_only(&copy, &writer);
    fixture.live_writer(&writer);
    fixture.sql("postgres", &format!(r#"DROP DATABASE "{before}";"#));
    assert_eq!(restore.switch(&copy, &before).unwrap(), None);
    fixture.read_only(&before, &writer);
    fixture.live_writer(&writer);
    let later = fixture.person("later", LoginAccess::Write);
    fixture.read_only(&before, &later);
    restore.id = RESTORE_ID;
    assert_eq!(restore.switch(&before, &copy).unwrap(), None);
    for login in [&writer, &later] {
        fixture.read_only(&copy, login);
        fixture.live_writer(login);
    }
    assert!(
        fixture
            .as_person(live, &reader, "DELETE FROM users WHERE false;")
            .is_err()
    );
    for db in [live, &copy] {
        fixture.sql(
            db,
            &format!(r#"SET ROLE "{live}"; CREATE TABLE app.afterwards(n serial);"#),
        );
        let write = fixture.as_person(db, &writer, "INSERT INTO app.afterwards DEFAULT VALUES;");
        assert_eq!(write.is_ok(), db == live);
    }
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

struct Cut<'a> {
    host: &'a Local,
    renamed: Cell<bool>,
}

impl Host for Cut<'_> {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        ensure!(!self.renamed.get(), "agent stopped");
        let answer = self.host.run(program, args, input, allowed)?;
        if std::str::from_utf8(input)?.contains(" RENAME TO ") {
            self.renamed.set(true);
        }
        Ok(answer)
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn the_live_writer_needs_nothing_after_commit_even_if_the_agent_stops() {
    let cluster = OldCluster::new();
    for missing in [false, true] {
        let fixture = Fixture::on(cluster.port, "resume", "");
        let writer = fixture.person("writer", LoginAccess::Write);
        let (copy, before) = if missing {
            promotion::dropped(&fixture)
        } else {
            (
                restore_for_switch(&fixture),
                copy_name(&fixture.database.name, Copy::Before, NAMES[1]),
            )
        };
        let cut = Cut {
            host: &fixture.host,
            renamed: Cell::default(),
        };
        let restore = Restore {
            host: &cut,
            programs: fixture.programs(),
            version: fixture.version,
            id: OTHER_JOB,
            database: &fixture.database,
        };
        assert_eq!(restore.change(&copy, &before, missing).unwrap(), None);
        assert!(cut.renamed.get());
        fixture.live_writer(&writer);
        for _ in 0..2 {
            if !missing {
                assert!(fixture.as_person(&before, &writer, "SELECT 1;").is_err());
            }
            assert!(switch_happened(&fixture.host, OTHER_JOB, Cleanup::Unit).unwrap());
            fixture.live_writer(&writer);
        }
        logins::remove(&fixture.host, &fixture.database, None).unwrap();
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_weekly_restore_never_opens_the_temporary_database() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "weekly", "");
    let writer = fixture.person("writer", LoginAccess::Write);
    let restore = fixture.restore();
    restore.create(&[], &Source::Live).unwrap();
    let name = temporary(&fixture.id);
    assert!(fixture.as_person(&name, &writer, "SELECT 1;").is_err());
    restore.complete(None, &Source::Live).unwrap();
    assert_eq!(fixture.left(), std::slice::from_ref(&fixture.database.name));
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn the_live_statement_timeout_cannot_interrupt_a_writers_grants() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "short", "");
    let live = &fixture.database.name;
    let writer = fixture.person("writer", LoginAccess::Write);
    let copy = restore_for_switch(&fixture);
    let before = copy_name(live, Copy::Before, NAMES[1]);
    let tables = format!(
        r#"SET ROLE "{live}";
           DO $$ BEGIN FOR i IN 1..300 LOOP
             EXECUTE format('CREATE TABLE extra%s(n integer)', i);
           END LOOP; END $$;"#
    );
    for db in [live, &copy] {
        fixture.sql(db, &tables);
    }
    fixture.sql(
        "postgres",
        &format!(r#"ALTER DATABASE "{live}" SET statement_timeout = '1ms';"#),
    );
    let mut restore = fixture.restore();
    restore.id = OTHER_JOB;
    assert_eq!(restore.switch(&copy, &before).unwrap(), None);
    fixture.live_writer(&writer);
    fixture
        .as_person(live, &writer, "INSERT INTO extra300 VALUES (1);")
        .unwrap();
    fixture.read_only(&before, &writer);
    fixture.sql(
        "postgres",
        &format!(
            r#"ALTER DATABASE "{live}" RESET statement_timeout;
        ALTER DATABASE "{before}" RESET statement_timeout;"#
        ),
    );
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn the_limit_of_a_site_does_not_end_what_the_agent_asks() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "limit", "");
    let name = &fixture.database.name;
    let limit = format!(r#"ALTER DATABASE "{name}" SET statement_timeout = '50ms';"#);
    fixture.sql("postgres", &limit);
    query(&fixture.host, name, "SELECT pg_sleep(0.5);").unwrap();
    fixture.sql(
        "postgres",
        &format!(r#"ALTER DATABASE "{name}" RESET statement_timeout;"#),
    );
}

struct Locked<'a> {
    fixture: &'a Fixture,
    before: &'a str,
    holder: RefCell<Option<Child>>,
}

impl Host for Locked<'_> {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        let answer = self.fixture.host.run(program, args, input, allowed)?;
        if std::str::from_utf8(input)?.contains(" RENAME TO ") {
            let mut child = self
                .fixture
                .programs()
                .command("psql")
                .args(self.fixture.host.reach())
                .args(["-XAtqw", "-v", "ON_ERROR_STOP=1", "-d", self.before])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            // Every grant writes to this table. Before PostgreSQL 18 a grant does not wait for the table it is for.
            writeln!(
                child.stdin.as_mut().unwrap(),
                "BEGIN; LOCK TABLE pg_catalog.pg_class IN SHARE MODE; SELECT 'held';"
            )?;
            let mut ready = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut ready)?;
            assert_eq!(ready.trim(), "held");
            self.holder.replace(Some(child));
        }
        Ok(answer)
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_lock_in_the_old_database_keeps_the_copy_closed_without_failing_the_switch_or_a_new_login() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "busy", "");
    let writer = fixture.person("writer", LoginAccess::Write);
    let copy = restore_for_switch(&fixture);
    let before = copy_name(&fixture.database.name, Copy::Before, NAMES[1]);
    let host = Locked {
        fixture: &fixture,
        before: &before,
        holder: RefCell::default(),
    };
    let restore = Restore {
        host: &host,
        programs: fixture.programs(),
        version: fixture.version,
        id: OTHER_JOB,
        database: &fixture.database,
    };
    assert_eq!(restore.switch(&copy, &before).unwrap(), None);
    fixture.live_writer(&writer);
    assert!(fixture.as_person(&before, &writer, "SELECT 1;").is_err());
    let later = fixture.person("later", LoginAccess::Write);
    assert!(host.holder.borrow_mut().take().unwrap().wait().unwrap().success());
    for login in [&writer, &later] {
        fixture.live_writer(login);
        assert!(fixture.as_person(&before, login, "SELECT 1;").is_err());
    }
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_write_grant_the_site_can_no_longer_revoke_keeps_the_copy_closed() {
    let cluster = OldCluster::new();
    for (suffix, relation) in [("table", "TABLE app.\"TABLE DATA\""), ("sequence", "SEQUENCE separate")] {
        let fixture = Fixture::on(cluster.port, suffix, "");
        let live = &fixture.database.name;
        let writer = fixture.person("writer", LoginAccess::Write);
        let copy = restore_for_switch(&fixture);
        let before = copy_name(live, Copy::Before, NAMES[1]);
        fixture.sql(
            live,
            &format!(
                r#"SET ROLE "{live}"; CREATE SEQUENCE separate; RESET ROLE;
            ALTER {relation} OWNER TO CURRENT_USER;"#
            ),
        );
        let mut restore = fixture.restore();
        restore.id = OTHER_JOB;
        assert_eq!(restore.switch(&copy, &before).unwrap(), None);
        fixture.live_writer(&writer);
        assert!(fixture.as_person(&before, &writer, "SELECT 1;").is_err());
        logins::remove(&fixture.host, &fixture.database, None).unwrap();
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn extra_writes_keep_the_old_database_closed_and_survive_going_back() {
    let cluster = OldCluster::new();
    for (suffix, grant, check) in [
        (
            "truncate",
            "TRUNCATE ON users",
            "has_table_privilege('users', 'TRUNCATE')",
        ),
        (
            "sequence",
            "UPDATE ON SEQUENCE users_id_seq",
            "has_sequence_privilege('users_id_seq', 'UPDATE')",
        ),
        (
            "schema",
            "CREATE ON SCHEMA app",
            "has_schema_privilege('app', 'CREATE')",
        ),
    ] {
        let fixture = Fixture::on(cluster.port, suffix, "");
        let live = &fixture.database.name;
        let writer = fixture.person("writer", LoginAccess::Write);
        let reader = fixture.person("reader", LoginAccess::Read);
        let copy = restore_for_switch(&fixture);
        let before = copy_name(live, Copy::Before, NAMES[1]);
        fixture.sql(live, &format!(r#"SET ROLE "{live}"; GRANT {grant} TO "{writer}";"#));
        let mut restore = fixture.restore();
        restore.id = OTHER_JOB;
        assert_eq!(restore.switch(&copy, &before).unwrap(), None);
        for login in [&writer, &reader] {
            assert!(fixture.as_person(&before, login, "SELECT 1;").is_err(), "{grant}");
        }
        restore.id = RESTORE_ID;
        assert_eq!(restore.switch(&before, &copy).unwrap(), None);
        fixture.live_writer(&writer);
        assert_eq!(
            fixture
                .as_person(live, &writer, &format!("SELECT {check};"))
                .unwrap()
                .trim(),
            "t"
        );
        logins::remove(&fixture.host, &fixture.database, None).unwrap();
    }
}

struct Joining<'a>(&'a Fixture);

impl Host for Joining<'_> {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        if std::str::from_utf8(input)?.contains(" RENAME TO ") {
            self.0.person("joining", LoginAccess::Write);
        }
        self.0.host.run(program, args, input, allowed)
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_login_created_just_before_the_restore_gets_its_name_can_read_it() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "joining", "");
    let live = &fixture.database.name;
    let copy = copy_name(live, Copy::Restored, NAMES[0]);
    let restore = Restore {
        host: &Joining(&fixture),
        programs: fixture.programs(),
        version: fixture.version,
        id: &fixture.id,
        database: &fixture.database,
    };
    restore.create(&[], &Source::Live).unwrap();
    fixture.sql(
        &temporary(&fixture.id),
        &format!(r#"SET ROLE "{live}"; CREATE TABLE rows_seen(n int);"#),
    );
    restore.complete(Some(&copy), &Source::Live).unwrap();
    let writer = format!("{live}_joining");
    fixture.live_writer(&writer);
    fixture.as_person(&copy, &writer, "SELECT * FROM rows_seen;").unwrap();
    assert!(
        fixture
            .as_person(&copy, &writer, "INSERT INTO rows_seen VALUES (1);")
            .is_err()
    );
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}
