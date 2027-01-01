use super::*;
use crate::jobs::{Jobs, Lane};
use sokmo_engine::job::{JobAnswer, JobWork};

const COPY: &str = "shop_restored_20261223_040506";
const BEFORE: &str = "shop_before_20261223_040507";

struct Server {
    live: Cell<&'static str>,
    login: &'static str,
    copy: bool,
    proof: Cell<Option<&'static str>>,
    answer: &'static str,
    changes: Cell<usize>,
    opened: Cell<bool>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            live: Cell::new("0|0"),
            login: "42",
            copy: true,
            proof: Cell::default(),
            answer: "",
            changes: Cell::default(),
            opened: Cell::default(),
        }
    }
}

impl Host for Server {
    fn run(&self, program: &str, _: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        if program == "/usr/bin/pg_lsclusters" {
            return Ok("18 main 5432 online postgres".into());
        }
        let sql = std::str::from_utf8(input)?;
        if sql.contains("RENAME TO") && sql.contains("pg_db_role_setting") {
            assert!(sql.contains(OTHER_JOB) && sql.contains(BEFORE));
            self.changes.set(self.changes.get() + 1);
            return Ok(String::new());
        }
        if sql.contains("sokmo.preview=on") {
            self.opened.set(true);
            return Ok(String::new());
        }
        if sql.starts_with("SELECT live.oid, copy.oid") {
            return Ok("16384|16385".into());
        }
        if sql.starts_with("SELECT d.oid FROM pg_database d") {
            assert!(sql.contains(COPY) && sql.contains(&crate::copies::marked("owner-1")));
            return Ok(if self.copy { "16385" } else { "" }.into());
        }
        if sql.contains("REVOKE CONNECT ON DATABASE") {
            assert!(sql.contains("GRANT INSERT"), "a writer needs rights before the rename");
            let (guard, close) = sql.split_once("REVOKE CONNECT ON DATABASE").unwrap();
            let (outside, grants) = close.split_once("pg_terminate_backend").unwrap();
            assert!(outside.contains("COMMIT;") && grants.contains("GRANT INSERT"));
            assert!(!sql.contains("RENAME TO") && !sql.contains("GRANT CONNECT"));
            if sql.contains("AS ours") {
                assert!(guard.contains("d.datdba = 42") && guard.contains("d.oid = 16385"));
                assert!(guard.contains(&crate::copies::marked("owner-1")) && guard.contains("FOR SHARE"));
                assert!(grants.contains("pid <> pg_backend_pid()"));
            }
            ensure!(self.answer != "grant failed", "grant failed");
            return Ok("prepared".into());
        }
        if sql.contains("RENAME TO") {
            assert!(sql.contains("GRANT CONNECT ON DATABASE") && sql.contains("REVOKE ALL ON DATABASE"));
            assert!(sql.contains("d.datdba = 42") && sql.contains("d.oid = 16385"));
            assert!(sql.contains(&crate::copies::marked("owner-1")));
            self.changes.set(self.changes.get() + 1);
            let mut rest = sql;
            for part in [
                "BEGIN;",
                "NOT EXISTS (SELECT FROM pg_database WHERE datname = 'shop')",
                "r.oid = 42",
                "r.rolname = 'shop' AND r.rolcanlogin",
                "m.description = 'sokmo:owner-1'",
                "FOR SHARE",
                COPY,
                "RENAME TO \"shop\"",
                "COMMENT ON DATABASE \"shop\" IS NULL",
                "INSERT INTO sokmo.missing_switches",
                RESTORE_ID,
                "COMMIT;",
                r"\echo switched",
            ] {
                rest = rest
                    .split_once(part)
                    .unwrap_or_else(|| panic!("missing {part} in {sql}"))
                    .1;
            }
            assert!(!sql.contains("pg_db_role_setting") && !sql.contains("ALTER DATABASE \"shop\" RENAME"));
            if self.answer == "appeared" {
                self.live.set("1|1");
                return Ok("changed".into());
            }
            if self.answer == "cut" {
                return Ok(String::new());
            }
            if self.answer == "lost" || self.answer.is_empty() {
                self.proof.set(Some(RESTORE_ID));
                self.live.set("1|1");
            }
            ensure!(self.answer != "lost", "lost answer after commit");
            return Ok(if self.answer.is_empty() {
                "switched"
            } else {
                self.answer
            }
            .into());
        }
        if sql.starts_with("SELECT pg_terminate_backend") {
            return Ok("0".into());
        }
        if sql.contains("sokmo.missing_switches") {
            let found = self.proof.get().is_some_and(|job| {
                sql.contains(&format!("job = '{job}'")) || sql.contains(BEFORE) && !sql.contains("job =")
            });
            return Ok(u8::from(found).to_string());
        }
        if sql.contains("count(*) FILTER") {
            return Ok(self.live.get().into());
        }
        if sql.contains("SELECT coalesce((SELECT oid FROM pg_roles") {
            return Ok(self.login.into());
        }
        if sql.contains("FROM pg_database d JOIN pg_roles") {
            return Ok(u8::from(self.copy && sql.contains(COPY)).to_string());
        }
        assert!(!sql.contains("BEGIN;"), "the switch must have only one transaction");
        anyhow::bail!("unexpected query {sql}")
    }
}

impl Server {
    fn promote(&self, id: &str) -> Option<JobProblem> {
        let folder = tempfile::tempdir().unwrap();
        let jobs = Jobs {
            host: self,
            lane: Lane::Jobs,
            dir: folder.path().into(),
            pipes: folder.path().into(),
            lock: folder.path().join("lock"),
        };
        let work: JobWork = serde_json::from_value(serde_json::json!({
            "kind": "switch_database", "database": shop(), "copy": COPY,
            "keep_as": BEFORE, "allow_missing": true,
        }))
        .unwrap();
        jobs.restore(&mut switch_status(id), &work, |version| Programs {
            prefix: ["/bin/sh", "-c", "cat > /dev/null"].map(Into::into).into(),
            ..Programs::of(version)
        })
        .unwrap()
    }
}

fn switch_status(id: &str) -> JobStatus {
    JobStatus {
        kind: JobKind::SwitchDatabase,
        step: JobStep::SwitchingDatabase,
        ..status(id)
    }
}

#[test]
fn a_lost_answer_and_a_repeat_find_only_this_switch() {
    let host = Server {
        answer: "lost",
        ..Server::default()
    };
    assert_eq!(host.promote(RESTORE_ID), None);
    assert!(switch_happened(&host, RESTORE_ID, Cleanup::Unit).unwrap());
    assert!(!switch_happened(&host, OTHER_JOB, Cleanup::Unit).unwrap());
    assert_eq!(host.promote(RESTORE_ID), None);
    let problem = host.promote(OTHER_JOB).unwrap();
    assert_eq!(serde_json::to_value(problem).unwrap(), "database_appeared");
    assert_eq!(host.changes.get(), 1);
    keep_problem(problem);
}

fn keep_problem(problem: JobProblem) {
    let mut report = switch_status(RESTORE_ID);
    report.problem = Some(problem);
    report.state = JobState::Failed;
    report.finished_at = Some(1);
    let word = serde_json::to_value(problem).unwrap();
    crate::kept_answers::keep(
        &format!("job-status.{}", word.as_str().unwrap().replace('_', "-")),
        &JobAnswer::Job(report),
    );
}

#[test]
fn a_cut_before_commit_leaves_the_switch_for_another_try() {
    let mut host = Server {
        answer: "cut",
        ..Server::default()
    };
    assert_eq!(host.promote(RESTORE_ID), Some(JobProblem::SwitchFailed));
    assert!(!switch_happened(&host, RESTORE_ID, Cleanup::Unit).unwrap());
    host.answer = "";
    assert_eq!(host.promote(RESTORE_ID), None);
    assert_eq!(host.proof.get(), Some(RESTORE_ID));
}

#[test]
fn a_failed_object_grant_reopens_the_copy_without_attempting_a_rename() {
    let host = Server {
        answer: "grant failed",
        ..Server::default()
    };
    let restore = Restore {
        host: &host,
        programs: Programs::of("18"),
        version: 18,
        id: OTHER_JOB,
        database: &shop(),
    };
    assert_eq!(restore.switch(COPY, BEFORE).unwrap(), Some(JobProblem::SwitchFailed));
    assert_eq!(host.changes.get(), 0);
    assert!(host.opened.get());
}

#[test]
fn the_next_normal_switch_still_keeps_a_database() {
    let host = Server::default();
    assert_eq!(host.promote(RESTORE_ID), None);
    let restore = Restore {
        host: &host,
        programs: Programs {
            prefix: ["/bin/sh", "-c", "cat > /dev/null"].map(Into::into).into(),
            ..Programs::of("18")
        },
        version: 18,
        id: OTHER_JOB,
        database: &shop(),
    };
    assert_eq!(restore.change(COPY, BEFORE, false).unwrap(), None);
    assert_eq!(host.changes.get(), 2);
}

#[test]
fn a_missing_switch_rechecks_the_live_name_login_and_copy() {
    for (live, login, copy, problem) in [
        ("1|0", "42", true, JobProblem::DatabaseNotOwned),
        ("?", "42", true, JobProblem::DatabaseUnreadable),
        ("0|0", "0", true, JobProblem::DatabaseNotOwned),
        ("0|0", "", true, JobProblem::DatabaseUnreadable),
        ("0|0", "42", false, JobProblem::CopyMissing),
    ] {
        let host = Server {
            live: Cell::new(live),
            login,
            copy,
            ..Server::default()
        };
        assert_eq!(host.promote(RESTORE_ID), Some(problem));
        assert_eq!(host.changes.get(), 0);
    }
    let host = Server {
        answer: "changed",
        ..Server::default()
    };
    assert_eq!(host.promote(RESTORE_ID), Some(JobProblem::DatabaseNotOwned));
    assert_eq!(host.proof.get(), None);
}

#[test]
fn the_agent_reports_a_database_that_appears_during_the_switch() {
    let host = Server {
        answer: "appeared",
        ..Server::default()
    };
    assert_eq!(host.promote(RESTORE_ID), Some(JobProblem::DatabaseAppeared));
    assert_eq!(host.proof.get(), None);
    assert_eq!(host.changes.get(), 1);
}

#[test]
fn no_previous_database_can_be_taken_back_or_removed() {
    let host = Server {
        proof: Cell::new(Some(RESTORE_ID)),
        ..Server::default()
    };
    let restore = Restore {
        host: &host,
        programs: Programs::of("18"),
        version: 18,
        id: OTHER_JOB,
        database: &shop(),
    };
    let problem = restore.switch(BEFORE, COPY).unwrap().unwrap();
    assert_eq!(serde_json::to_value(problem).unwrap(), "no_previous_database");
    assert_eq!(restore.remove(BEFORE, Some(RESTORE_ID)).unwrap(), Some(problem));
    assert_eq!(restore.remove(BEFORE, None).unwrap(), None);
    assert_eq!(restore.remove(BEFORE, Some(OTHER_JOB)).unwrap(), None);
    assert_eq!(host.changes.get(), 0);
    keep_problem(problem);
}

pub(super) fn dropped(fixture: &Fixture) -> (String, String) {
    let live = &fixture.database.name;
    let copy = copy_name(live, Copy::Restored, NAMES[0]);
    let (object, key) = seal(&fixture.dump());
    fixture.sql("postgres", &format!(r#"DROP DATABASE "{live}";"#));
    let bytes = object.len();
    let storage = Storage::new(object, []);
    let backup = download(&storage.url, bytes, &key);
    let mut report = status(&fixture.id);
    let problem = fixture
        .restore()
        .run(&mut report, &backup, Some(&copy), true, &mut |_| Ok(()))
        .unwrap();
    assert_eq!(problem, None);
    (copy, copy_name(live, Copy::Before, NAMES[1]))
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_missing_switch_can_be_repeated_then_followed_by_a_normal_restore_and_switch() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "promote", "");
    let live = &fixture.database.name;
    let login = format!("{live}_report");
    logins::add(
        &fixture.host,
        &fixture.database,
        &sokmo_engine::agent::NewDatabaseLogin {
            name: login.clone(),
            access: sokmo_engine::database::LoginAccess::Read,
            password: "OnlyAnExample0123456789abcdefgh".into(),
        },
    )
    .unwrap();
    let (copy, before) = dropped(&fixture);
    let outside = format!("SELECT has_database_privilege('{login}', '{copy}', 'CONNECT');");
    assert_eq!(fixture.sql("postgres", &outside), "f");
    let mut restore = fixture.restore();
    restore.id = RESTORE_ID;
    for _ in 0..2 {
        assert_eq!(restore.change(&copy, &before, true).unwrap(), None);
        assert_eq!(fixture.left(), std::slice::from_ref(live));
        assert_eq!(fixture.count(live), "20000");
        assert!(switch_happened(&fixture.host, RESTORE_ID, Cleanup::Unit).unwrap());
        assert!(!switch_happened(&fixture.host, OTHER_JOB, Cleanup::Unit).unwrap());
    }
    let rights = format!(
        "SELECT pg_get_userbyid(oid_owner), comment IS NULL, public_access, reader, settings
        FROM (SELECT datdba AS oid_owner, shobj_description(oid, 'pg_database') AS comment,
        has_database_privilege('public', oid, 'CONNECT') AS public_access,
        has_database_privilege('{login}', oid, 'CONNECT') AS reader,
        (SELECT count(*) FROM pg_db_role_setting WHERE setdatabase = d.oid) AS settings
        FROM pg_database d WHERE datname = '{live}') AS db"
    );
    assert_eq!(fixture.sql("postgres", &rights), format!("{live}|t|f|t|0"));
    assert_eq!(
        fixture.sql(
            live,
            &format!("SET ROLE \"{login}\"; SELECT count(*) FROM public.users;")
        ),
        "20000"
    );
    let absent = Some(JobProblem::NoPreviousDatabase);
    assert_eq!(restore.switch(&before, &copy).unwrap(), absent);
    assert_eq!(restore.remove(&before, Some(RESTORE_ID)).unwrap(), absent);
    let look = crate::copies::execute(&fixture.host, &ask(&fixture.database, None)).unwrap();
    assert!(look.live && look.copies.unwrap().is_empty());

    let next = restore_for_switch(&fixture);
    restore.id = OTHER_JOB;
    assert_eq!(restore.change(&next, &before, false).unwrap(), None);
    assert_eq!(fixture.count(&before), "20001");
    assert_eq!(fixture.count(live), "20000");
    assert!(switched(&fixture.host, OTHER_JOB, Cleanup::Unit).unwrap());
    assert_eq!(restore.remove(&before, Some(OTHER_JOB)).unwrap(), None);
    assert_eq!(restore.remove(&before, None).unwrap(), None);
    assert_eq!(restore.remove(&before, None).unwrap(), None);
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_copy_restored_while_live_gives_current_logins_their_rights_on_promotion() {
    use sokmo_engine::database::LoginAccess;

    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "rights", "");
    let live = &fixture.database.name;
    let copy = restore_for_switch(&fixture);
    let before = copy_name(live, Copy::Before, NAMES[1]);
    let reader = format!("{live}_report");
    let writer = format!("{live}_editor");
    for (name, access) in [(&reader, LoginAccess::Read), (&writer, LoginAccess::Write)] {
        logins::add(
            &fixture.host,
            &fixture.database,
            &sokmo_engine::agent::NewDatabaseLogin {
                name: name.clone(),
                access,
                password: random().unwrap(),
            },
        )
        .unwrap();
    }
    fixture.sql("postgres", &format!(r#"DROP DATABASE "{live}";"#));
    interrupt(&fixture, Interruption::Disconnect, &copy, &before);
    for login in [&reader, &writer] {
        let connect = format!("SELECT has_database_privilege('{login}', '{copy}', 'CONNECT');");
        assert_eq!(fixture.sql("postgres", &connect), "f");
        let write = format!(
            "SELECT has_table_privilege('{login}', 'users', 'INSERT, UPDATE, DELETE'),
                             has_sequence_privilege('{login}', 'users_id_seq', 'USAGE');"
        );
        assert_eq!(fixture.sql(&copy, &write), if login == &writer { "t|t" } else { "f|f" });
    }
    let mut restore = fixture.restore();
    restore.id = RESTORE_ID;
    assert_eq!(restore.change(&copy, &before, true).unwrap(), None);
    fixture.sql(
        live,
        &format!(r#"SET ROLE "{live}"; CREATE TABLE recent (email text);"#),
    );
    for table in ["users", "recent"] {
        let sql = format!(
            r"\connect - {writer}
INSERT INTO {table} (email) VALUES ('new@example.com') RETURNING email;
\connect - {reader}
SELECT email, has_table_privilege('{table}', 'INSERT, UPDATE, DELETE') FROM {table} WHERE email = 'new@example.com';"
        );
        assert_eq!(fixture.sql(live, &sql), "new@example.com\nnew@example.com|f");
    }
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_missing_switch_refuses_an_incomplete_job_mark() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "partial", "");
    let (copy, before) = dropped(&fixture);
    let owner = &fixture.database.owner;
    fixture.sql(
        "postgres",
        &format!(r#"COMMENT ON DATABASE "{copy}" IS 'sokmo:{owner}:019b4d3c';"#),
    );
    let mut restore = fixture.restore();
    restore.id = RESTORE_ID;
    assert_eq!(
        restore.change(&copy, &before, true).unwrap(),
        Some(JobProblem::CopyMissing)
    );
    assert_eq!(fixture.left(), [copy]);
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_missing_switch_closes_an_idle_owner_connection_to_the_copy() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "idle", "");
    let (copy, before) = dropped(&fixture);
    let live = &fixture.database.name;
    let mut owner = fixture
        .programs()
        .command("psql")
        .args(fixture.host.reach())
        .args(["-XAtqw", "-U", live, "-d", &copy])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let idle = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = '{copy}' AND usename = '{live}' AND state = 'idle';"
    );
    let started = Instant::now();
    while fixture.sql("postgres", &idle) != "1" {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut restore = fixture.restore();
    restore.id = RESTORE_ID;
    let result = restore.change(&copy, &before, true).unwrap();
    owner.wait().unwrap();
    assert_eq!(result, None);
    assert!(switch_happened(&fixture.host, RESTORE_ID, Cleanup::Unit).unwrap());
    assert_eq!(fixture.count(live), "20000");
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_missing_switch_does_not_wait_for_a_lock_that_somebody_holds_in_the_copy() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "locked", "");
    let live = &fixture.database.name;
    logins::add(
        &fixture.host,
        &fixture.database,
        &sokmo_engine::agent::NewDatabaseLogin {
            name: format!("{live}_report"),
            access: sokmo_engine::database::LoginAccess::Read,
            password: random().unwrap(),
        },
    )
    .unwrap();
    let (copy, before) = dropped(&fixture);
    let mut owner = fixture
        .programs()
        .command("psql")
        .args(fixture.host.reach())
        .args(["-XAtqw", "-U", live, "-d", &copy])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let lock = b"BEGIN; LOCK TABLE users IN ACCESS EXCLUSIVE MODE;\n";
    std::io::Write::write_all(owner.stdin.as_mut().unwrap(), lock).unwrap();
    let held =
        format!("SELECT count(*) FROM pg_stat_activity WHERE datname = '{copy}' AND state = 'idle in transaction';");
    let started = Instant::now();
    while fixture.sql("postgres", &held) != "1" {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut restore = fixture.restore();
    restore.id = RESTORE_ID;
    let result = restore.change(&copy, &before, true).unwrap();
    drop(owner.stdin.take());
    owner.wait().unwrap();
    assert_eq!(result, None);
    assert_eq!(fixture.count(live), "20000");
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
}

enum Interruption {
    Disconnect,
    Appear,
}

struct Interrupted<'a> {
    fixture: &'a Fixture,
    at: Interruption,
    reached: Cell<bool>,
}

impl Host for Interrupted<'_> {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        let host = &self.fixture.host;
        let sql = std::str::from_utf8(input)?;
        if !sql.contains("RENAME TO") {
            return host.run(program, args, input, allowed);
        }
        self.reached.set(true);
        match self.at {
            Interruption::Disconnect => {
                let before = sql.rsplit_once("COMMIT;").unwrap().0;
                host.run(program, args, before.as_bytes(), allowed)
            }
            Interruption::Appear => {
                let name = &self.fixture.database.name;
                self.fixture
                    .sql("postgres", &format!("CREATE DATABASE \"{name}\" OWNER \"{name}\";"));
                host.run(program, args, input, allowed)
            }
        }
    }
}

fn interrupt(fixture: &Fixture, at: Interruption, copy: &str, before: &str) {
    let host = Interrupted {
        fixture,
        at,
        reached: Cell::default(),
    };
    let restore = Restore {
        host: &host,
        id: RESTORE_ID,
        programs: fixture.programs(),
        version: fixture.version,
        database: &fixture.database,
    };
    let expected = match host.at {
        Interruption::Disconnect => JobProblem::SwitchFailed,
        Interruption::Appear => JobProblem::DatabaseAppeared,
    };
    assert_eq!(restore.change(copy, before, true).unwrap(), Some(expected));
    assert!(host.reached.get());
    assert!(!switch_happened(&host, RESTORE_ID, Cleanup::Unit).unwrap());
    assert!(restore.has(copy, Some(&fixture.id)).unwrap());
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn disconnecting_before_commit_leaves_the_copy_and_no_proof() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "rollback", "");
    let (copy, before) = dropped(&fixture);
    interrupt(&fixture, Interruption::Disconnect, &copy, &before);
    assert_eq!(fixture.left(), std::slice::from_ref(&copy));
    let mut restore = fixture.restore();
    restore.id = RESTORE_ID;
    assert_eq!(restore.change(&copy, &before, true).unwrap(), None);
    assert_eq!(fixture.count(&fixture.database.name), "20000");
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_database_that_appears_after_the_check_keeps_its_name() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "appeared", "");
    let (copy, before) = dropped(&fixture);
    interrupt(&fixture, Interruption::Appear, &copy, &before);
    let live = &fixture.database.name;
    let later = fixture.person("report", sokmo_engine::database::LoginAccess::Write);
    assert!(fixture.as_person(&copy, &later, "SELECT 1;").is_err());
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
    assert_eq!(fixture.left(), [live.clone(), copy.clone()]);
    assert_eq!(fixture.sql(live, "SELECT to_regclass('public.users') IS NULL;"), "t");
    assert_eq!(fixture.count(&copy), "20000");
}
