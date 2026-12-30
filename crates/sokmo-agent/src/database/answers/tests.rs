use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use super::*;
use crate::kept_answers::keep;

const RUNNING: &str = "ActiveState=active\nStateChangeTimestamp=@1798000000\n";
const FAILED: &str = "ActiveState=failed\nStateChangeTimestamp=@1798000000\n";
const ACTIVATING: &str = "ActiveState=activating\nSubState=start\nStateChangeTimestamp=@1798000000\n";
const BETWEEN_TRIES: &str = "ActiveState=activating\nSubState=auto-restart\nStateChangeTimestamp=@1798000000\n";

/// Stands in for the two programs, systemd and the journal.
struct Server {
    role: &'static str,
    mysql: bool,
    unfinished: bool,
    versions: Vec<&'static str>,
    /// How often each is silent before it answers.
    silent: Cell<u32>,
    exit: Result<Option<i32>, &'static str>,
    unit: Cell<&'static str>,
    journal: &'static str,
    calls: RefCell<Vec<String>>,
    locks: tempfile::TempDir,
}

impl Server {
    fn new(role: &'static str, mysql: bool) -> Self {
        Self {
            role,
            mysql,
            unfinished: false,
            versions: vec!["18"],
            silent: Cell::new(0),
            exit: Ok(Some(1)),
            unit: Cell::new(RUNNING),
            journal: "",
            calls: RefCell::default(),
            locks: tempfile::tempdir().unwrap(),
        }
    }

    fn silent(self, times: u32, unit: &'static str) -> Self {
        self.silent.set(times);
        self.unit.set(unit);
        self
    }

    fn called(&self, text: &str) -> usize {
        self.calls.borrow().iter().filter(|call| call.contains(text)).count()
    }

    fn start(&self, kind: DatabaseKind) -> DatabaseStart {
        start_within(self, kind, Duration::from_millis(40)).unwrap()
    }
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        self.locks.path().into()
    }

    fn session_poll_interval(&self) -> Duration {
        Duration::from_millis(1)
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(match path {
            super::super::UNFINISHED => self.unfinished,
            path => self
                .versions
                .iter()
                .any(|version| path == format!("/etc/postgresql/{version}/main/postgresql.conf")),
        })
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(match path {
            "/proc/uptime" => Some("86400.12 170000.55\n".into()),
            "/var/lib/sokmo/role.json" => Some(format!("\"{}\"", self.role)),
            super::super::STATE => self.mysql.then(|| r#"{"kind":"mysql","version":"9.7"}"#.into()),
            _ => None,
        })
    }

    fn work(&self, program: &str, args: &[&str], _: &[u8], _: crate::listen::Hear) -> Result<Option<i32>> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        let left = self.silent.get();
        self.silent.set(left.saturating_sub(1));
        if left == 0 {
            return Ok(Some(0));
        }
        self.exit.map_err(anyhow::Error::msg)
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        Ok(match program {
            SYSTEMCTL if call.contains("--property=Job") => "\n".into(),
            SYSTEMCTL if args[0] == "show" => self.unit.get().into(),
            SYSTEMCTL => String::new(),
            JOURNALCTL => self.journal.into(),
            TIMEOUT => "17 main 5433 online postgres /data /log\n18 main 5432 down postgres /data /log\n".into(),
            _ => anyhow::bail!("unexpected {call}"),
        })
    }
}

/// With a dpkg lock of its own: the one of this machine can belong to root.
fn read(server: &Server) -> Result<DatabaseAnswers> {
    read_beside(server, &server.locks.path().join("dpkg"))
}

#[test]
fn a_program_that_answers_costs_one_small_command() {
    let server = Server::new("app_database", true);
    let said = read(&server).unwrap();
    keep("database-answers", &said);
    assert_eq!((said.uptime, said.busy), (86400, false));
    let kinds: Vec<_> = said
        .programs
        .iter()
        .map(|one| (one.kind, one.answers, one.state))
        .collect();
    assert_eq!(
        kinds,
        [
            (DatabaseKind::Postgresql, true, None),
            (DatabaseKind::Mysql, true, None)
        ]
    );
    let calls = server.calls.borrow();
    assert_eq!(
        *calls,
        [
            "/usr/bin/timeout 5 /usr/bin/setpriv --reuid=postgres --regid=postgres --init-groups -- \
             /usr/lib/postgresql/18/bin/pg_isready --quiet --host=/var/run/postgresql --port=5432 \
             --username=postgres --dbname=postgres --timeout=4",
            "/usr/bin/timeout 5 /usr/bin/mysqladmin --no-defaults --protocol=socket --user=root --connect-timeout=4 ping",
        ]
    );
    assert_eq!(
        serde_json::to_string(&said).unwrap(),
        r#"{"uptime":86400,"busy":false,"programs":[{"kind":"postgresql","answers":true},{"kind":"mysql","answers":true}],"unchecked":[]}"#
    );
}

/// With TLS, its client calls a server without a free connection one that it cannot reach.
#[test]
fn mariadb_is_asked_without_tls() {
    let asked = Asked::other(DatabaseKind::Mariadb).unwrap();
    assert_eq!(
        asked.question.join(" "),
        "5 /usr/bin/mariadb-admin --no-defaults --protocol=socket --user=root --connect-timeout=4 --skip-ssl ping"
    );
}

#[test]
fn a_silent_program_says_what_systemd_knows() {
    let server = Server::new("app", true).silent(1, FAILED);
    let said = read(&server).unwrap();
    keep("database-answers.silent", &said);
    assert_eq!(said.programs.len(), 1, "an app server has no PostgreSQL");
    let one = said.programs[0];
    assert_eq!((one.kind, one.answers), (DatabaseKind::Mysql, false));
    assert_eq!((one.state, one.since), (Some(UnitState::Failed), Some(1798000000)));
}

#[test]
fn a_program_that_is_being_installed_is_not_there_yet() {
    let mut server = Server::new("app", true).silent(9, FAILED);
    server.unfinished = true;
    assert!(read(&server).unwrap().programs.is_empty());
    assert!(server.calls.borrow().is_empty());
}

#[test]
fn it_says_that_sokmo_works_and_never_waits_for_it() {
    let server = Server::new("app_database", false);
    let held = host::site_locks(&server).unwrap();
    assert!(!read(&server).unwrap().busy, "nothing is silent");
    server.silent.set(1);
    assert!(read(&server).unwrap().busy);
    drop(held);
    server.silent.set(1);
    assert!(!read(&server).unwrap().busy);
}

#[test]
fn a_package_lock_that_cannot_be_read_counts_as_work() {
    let server = Server::new("app_database", false);
    let folder = server.locks.path();
    assert!(!at_work(&server, &folder.join("missing")));

    let file = folder.join("file");
    std::fs::write(&file, "").unwrap();
    assert!(at_work(&server, &file.join("lock")));
}

#[test]
fn with_two_versions_the_one_on_the_usual_port_counts() {
    let mut server = Server::new("database", false);
    server.versions = vec!["17", "18"];
    read(&server).unwrap();
    assert_eq!(server.called("/usr/lib/postgresql/18/bin/pg_isready"), 1);
    assert_eq!(server.called("pg_lsclusters"), 1);
}

#[test]
fn a_start_waits_until_the_program_takes_connections() {
    let server = Server::new("app_database", false).silent(3, ACTIVATING);
    let said = server.start(DatabaseKind::Postgresql);
    keep("database-start", &said);
    assert!(said.answers && !said.starting && said.log.is_empty());
    assert_eq!(server.called("--no-block start postgresql@18-main.service"), 1);

    let server = Server::new("app_database", false);
    assert!(server.start(DatabaseKind::Postgresql).answers);
    assert_eq!(server.called("--no-block"), 0, "it was back already");

    let server = Server::new("app_database", false).silent(2, RUNNING);
    assert!(server.start(DatabaseKind::Postgresql).answers);
    assert_eq!(server.called("--no-block restart"), 1, "a start would do nothing");
}

#[test]
fn a_start_that_fails_shows_the_lines_that_say_why() {
    let mut server = Server::new("app", true).silent(u32::MAX, FAILED);
    server.journal = concat!(
        r#"{"MESSAGE":"Starting mysql.service - MySQL Community Server...","SYSLOG_IDENTIFIER":"systemd"}"#,
        "\n",
        r#"{"MESSAGE":"2026-12-24T03:38:39.1Z 1 [ERROR] [MY-012574] [InnoDB] Unable to lock ./ibdata1 error: 28","SYSLOG_IDENTIFIER":"mysqld"}"#,
        "\n",
        r#"{"MESSAGE":"2026-12-24T03:38:39.2Z 1 [ERROR] SET PASSWORD = 'planted'","SYSLOG_IDENTIFIER":"mysqld"}"#,
        "\n",
        r#"{"MESSAGE":"Query (7f31): INSERT INTO users VALUES ('planted ERROR')","SYSLOG_IDENTIFIER":"mysqld"}"#,
        "\n",
    );
    let said = server.start(DatabaseKind::Mysql);
    keep("database-start.failed", &said);
    assert!(!said.answers && !said.starting);
    assert_eq!(
        said.log,
        [
            "2026-12-24T03:38:39.1Z 1 [ERROR] [MY-012574] [InnoDB] Unable to lock ./ibdata1 error: 28",
            "2026-12-24T03:38:39.2Z 1 [ERROR] SET PASSWORD = [hidden]",
        ]
    );
    assert_eq!(server.called("reset-failed mysql.service"), 1);
    assert_eq!(server.called("--since=@"), 1);

    let slow = Server::new("app", true).silent(u32::MAX, ACTIVATING);
    assert!(slow.start(DatabaseKind::Mysql).starting);
}

#[test]
fn a_start_does_not_wait_for_the_next_try_of_systemd() {
    let server = Server::new("app_database", false).silent(1, BETWEEN_TRIES);
    assert!(server.start(DatabaseKind::Postgresql).answers);
    assert_eq!(server.called("--no-block restart postgresql@18-main.service"), 1);
    let calls = server.calls.borrow();
    let restart = calls
        .iter()
        .position(|call| call.contains("--no-block restart"))
        .unwrap();
    assert!(calls[restart - 1].contains(" show "), "{calls:?}");

    // It failed again, though systemd goes on: the person sees why.
    let mut server = Server::new("app_database", false).silent(u32::MAX, BETWEEN_TRIES);
    server.journal =
        r#"{"MESSAGE":"FATAL: could not write lock file: No space left on device","SYSLOG_IDENTIFIER":"postgres"}"#;
    let said = start_within(&server, DatabaseKind::Postgresql, Duration::from_secs(60)).unwrap();
    assert!(!said.answers && !said.starting);
    assert_eq!(said.log.len(), 1);
}

#[test]
fn only_a_program_of_this_server_can_be_started() {
    let server = Server::new("app", false);
    for kind in DatabaseKind::ALL {
        let error = start(&server, kind).unwrap_err().to_string();
        assert!(error.contains("is not on this server"), "{error}");
    }
    assert!(server.calls.borrow().is_empty());
}

#[test]
fn only_a_check_that_got_an_answer_or_waited_for_one_speaks_for_the_database() {
    let cases = [
        (Ok(Some(0)), "yes"),
        (Ok(Some(1)), "silent"),
        (Ok(Some(2)), "silent"),
        (Ok(Some(3)), "invalid"),
        (Ok(Some(124)), "silent"),
        (Ok(Some(125)), "failed"),
        (Ok(Some(126)), "failed"),
        (Ok(Some(127)), "missing"),
        (Ok(None), "interrupted"),
        (Err("private details"), "failed"),
    ];
    let results = cases.map(|(exit, _)| {
        let mut server = Server::new("database", false).silent(1, RUNNING);
        server.exit = exit;
        let said = serde_json::to_value(read(&server).unwrap()).unwrap();
        match said["programs"][0]["answers"].as_bool() {
            Some(true) => "yes".to_owned(),
            Some(false) => "silent".to_owned(),
            None => said["unchecked"][0]["reason"].as_str().unwrap_or("absent").to_owned(),
        }
    });
    assert_eq!(results, cases.map(|(_, expected)| expected));
}

#[test]
fn a_missing_mysql_check_never_restarts_a_running_server() {
    let mut server = Server::new("app", true).silent(2, RUNNING);
    server.exit = Ok(Some(127));
    let wire = serde_json::to_value(read(&server).unwrap()).unwrap();
    assert_eq!(wire["programs"], serde_json::json!([]));
    assert_eq!(
        wire["unchecked"],
        serde_json::json!([{"kind":"mysql","reason":"missing"}])
    );
    let result = start_within(&server, DatabaseKind::Mysql, Duration::ZERO);
    assert_eq!(server.called("--no-block"), 0);
    let reason = result.unwrap_err().to_string();
    assert!(
        reason.contains("running")
            && reason.contains("check")
            && reason.contains("Check the database installation on the server."),
        "{reason}"
    );
}

/// systemd says how the start went when nothing can ask the program itself.
#[test]
fn even_without_the_check_a_stopped_program_can_start() {
    let begin = |unit| {
        let mut server = Server::new("app", true).silent(u32::MAX, unit);
        server.exit = Ok(Some(127));
        let began = Instant::now();
        let result = start_within(&server, DatabaseKind::Mysql, Duration::from_millis(200));
        assert_eq!(server.called("--no-block"), 1);
        (result, began.elapsed())
    };
    let (failed, took) = begin(FAILED);
    let failed = failed.unwrap();
    assert!(!failed.answers && !failed.starting);
    assert!(
        took < Duration::from_millis(200),
        "a start that failed needs no more time"
    );
    let (unclear, _) = begin(ACTIVATING);
    assert!(
        unclear
            .unwrap_err()
            .to_string()
            .contains("could not check whether it started")
    );
}

#[test]
fn one_missing_check_leaves_the_other_program_in_the_old_list() {
    let mut server = Server::new("app_database", true).silent(1, RUNNING);
    server.exit = Ok(Some(127));
    let said = read(&server).unwrap();
    assert_eq!(said.programs.len(), 1);
    assert!(said.programs[0].answers);
    assert_eq!(said.programs[0].kind, DatabaseKind::Mysql);
    let wire = serde_json::to_value(&said).unwrap();
    assert_eq!(
        wire["unchecked"],
        serde_json::json!([{"kind":"postgresql","reason":"missing"}])
    );
    keep("database-answers.unchecked", &said);
    server.exit = Ok(Some(1));
    server.silent.set(2);
    assert!(read(&server).unwrap().programs.iter().all(|one| !one.answers));
}

#[test]
fn a_missing_cluster_is_reported_even_while_mysql_answers() {
    let mut server = Server::new("database", true);
    server.versions.clear();
    let said = serde_json::to_value(read(&server).unwrap()).unwrap();
    assert_eq!(said["programs"][0]["kind"], "mysql");
    assert_eq!(
        said["unchecked"],
        serde_json::json!([{"kind":"postgresql","reason":"unknown_program"}])
    );
}

#[test]
fn a_failed_check_during_work_says_so_without_copying_the_error() {
    let mut server = Server::new("app", true).silent(1, RUNNING);
    server.exit = Err("private details");
    let _held = host::site_locks(&server).unwrap();
    let said = read(&server).unwrap();
    assert!(said.busy);
    let wire = serde_json::to_value(said).unwrap();
    assert_eq!(
        wire["unchecked"],
        serde_json::json!([{"kind":"mysql","reason":"failed"}])
    );
}

#[test]
fn mysql_ping_and_its_timeout_still_allow_a_restart_but_a_broken_check_does_not() {
    for exit in [1, 124, 126, 127] {
        let mut server = Server::new("app", true).silent(1, RUNNING);
        server.exit = Ok(Some(exit));
        let result = start_within(&server, DatabaseKind::Mysql, Duration::ZERO);
        assert_eq!(server.called("--no-block restart"), usize::from(exit < 126), "{exit}");
        assert_eq!(result.is_ok(), exit < 126);
    }
}

#[test]
fn an_unfinished_installation_explains_why_a_program_is_absent() {
    let mut server = Server::new("app", true);
    server.unfinished = true;
    let wire = serde_json::to_value(read(&server).unwrap()).unwrap();
    assert_eq!(
        wire["unchecked"],
        serde_json::json!([{"kind":"mysql","reason":"installing"}])
    );
}

#[test]
fn a_missing_check_cannot_hide_a_failed_or_stopped_unit_from_an_older_panel() {
    for (unit, state) in [(FAILED, "failed"), ("ActiveState=inactive\n", "stopped")] {
        let mut server = Server::new("app", true).silent(1, unit);
        server.exit = Ok(Some(127));
        let wire = serde_json::to_value(read(&server).unwrap()).unwrap();
        assert_eq!(wire["programs"][0]["kind"], "mysql");
        assert_eq!(wire["programs"][0]["answers"], false);
        assert_eq!(wire["programs"][0]["state"], state);
        assert_eq!(wire["unchecked"], serde_json::json!([]));
    }
}

#[test]
fn an_unreadable_sokmo_lock_counts_as_work() {
    for name in ["sokmo-agent.lock", "sokmo-configure.lock"] {
        let server = Server::new("app", true).silent(1, FAILED);
        std::fs::create_dir(server.lock_dir().join(name)).unwrap();
        assert!(read(&server).unwrap().busy);
    }
}

#[test]
fn a_start_waits_past_one_interrupted_check() {
    let mut server = Server::new("app", true).silent(2, ACTIVATING);
    server.exit = Ok(None);
    let said = start_within(&server, DatabaseKind::Mysql, Duration::from_secs(5)).unwrap();
    assert!(said.answers);
    assert_eq!(server.called("--no-block start"), 1);
    assert_eq!(server.called("mysqladmin"), 3);
}
