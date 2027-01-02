use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::net::TcpListener;

use anyhow::bail;
use sokmo_engine::agent::SiteSpec;

use super::*;
use crate::kept_answers::keep;

const SECRET: &str = "s3cret-word";

/// A server with one site that works. A test changes what one program says.
struct Server {
    says: RefCell<HashMap<&'static str, Option<String>>>,
    status: Cell<Option<u16>>,
    page_limit: Cell<Duration>,
    calls: RefCell<Vec<String>>,
    given: RefCell<Vec<String>>,
    config: HashMap<&'static str, String>,
}

impl Server {
    fn new() -> Self {
        let says = [
            (
                "getent",
                "site_1:x:1234:1234:sokmo-owner-1:/home/site_1:/bin/bash\n".to_owned(),
            ),
            ("systemctl", units("active", "active")),
            ("readlink", format!("releases/{}-7\n", "a".repeat(40))),
            (
                "pg_lsclusters",
                "18 main 5432 online postgres /var/lib/postgresql/18/main /var/log/x.log\n".into(),
            ),
            ("max_connections", "4|100\n".into()),
            (
                "head",
                format!("DATABASE_URL=postgres://shop:{SECRET}@127.0.0.1:5432/shop\n"),
            ),
            ("dash", "1\n".into()),
            ("journalctl", String::new()),
            ("mysqld", String::new()),
        ];
        Self {
            says: RefCell::new(says.map(|(program, said)| (program, Some(said))).into()),
            status: Cell::new(Some(200)),
            page_limit: Cell::default(),
            calls: RefCell::default(),
            given: RefCell::default(),
            config: HashMap::new(),
        }
    }

    fn with(self, program: &'static str, said: impl Into<String>) -> Self {
        self.says.borrow_mut().insert(program, Some(said.into()));
        self
    }

    fn without(self, program: &'static str) -> Self {
        self.says.borrow_mut().insert(program, None);
        self
    }

    fn look(&self, spec: SiteSpec) -> SiteLook {
        look(self, &[record(spec)], 1, "/up", 1_700_000_000).unwrap()
    }
}

impl Host for Server {
    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        self.given
            .borrow_mut()
            .push(String::from_utf8_lossy(input).into_owned());
        match call.as_str() {
            "/usr/bin/getent group 1234" => return Ok("site_1:x:1234:\n".into()),
            "/usr/bin/id -nG site_1" => return Ok("site_1 sokmo-sites\n".into()),
            _ => {}
        }
        // Several of these names can stand in one command. The first one here decides.
        for name in [
            "max_connections",
            "pg_lsclusters",
            "journalctl",
            "getent",
            "readlink",
            "systemctl",
            "head",
            "dash",
            "mysqld",
        ] {
            if call.contains(name) {
                return self.says.borrow()[name].clone().context("failed");
            }
        }
        bail!("unexpected {call}")
    }

    fn exists(&self, _: &str) -> Result<bool> {
        Ok(false)
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.config.get(path).cloned())
    }

    fn check_home(&self, _: &str, _: u32, _: u32, _: bool) -> Result<()> {
        Ok(())
    }

    fn page(&self, socket: &str, owner: Option<u32>, page: &Page, limit: Duration) -> Result<u16> {
        self.page_limit.set(limit);
        assert_eq!((socket, owner), ("/run/app-1-web.sock", None));
        assert_eq!(
            page.release,
            format!("/home/site_1/app-1/releases/{}-7", "a".repeat(40))
        );
        self.web_page(0, page.domain, page.path, ANSWER)
    }

    fn web_page(&self, _: u16, domain: &str, path: &str, _: Duration) -> Result<u16> {
        self.calls.borrow_mut().push(format!("ask {domain}{path}"));
        self.status.get().context("No answer")
    }
}

fn units(app: &str, web_server: &str) -> String {
    format!(
        "Id=app-1-web.service\nActiveState={app}\nStateChangeTimestamp=@1700000100\n\n\
         Id=caddy.service\nActiveState={web_server}\nStateChangeTimestamp=\n"
    )
}

fn record(site: SiteSpec) -> Record {
    Record {
        site,
        user: "site_1".into(),
        uid: 1234,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    }
}

fn rust() -> SiteSpec {
    crate::tests::spec(1)
}

fn php() -> SiteSpec {
    SiteSpec {
        runtime: Some(sokmo_engine::Runtime::Php),
        php: Some("8.5".parse().unwrap()),
        ..rust()
    }
}

fn entry(at: i64, message: &str) -> String {
    serde_json::json!({ "__REALTIME_TIMESTAMP": format!("{at}000000"), "MESSAGE": message }).to_string()
}

#[test]
fn a_site_that_works_says_so_for_every_part() {
    for spec in [rust(), php()] {
        let server = Server::new();
        let running = |since| {
            Some(UnitLook {
                state: UnitState::Running,
                since,
            })
        };
        let look = server.look(spec);
        keep("site-look", &look);
        assert_eq!(
            look,
            SiteLook {
                web_server: running(None),
                app: running(Some(1_700_000_100)),
                answer: Some(200),
                postgres: Some(PostgresLook {
                    version: 18,
                    runs: true,
                    connections: Some((3, 100))
                }),
                database: None,
                login: Some(LoginLook::Ok),
                log_read: true,
                log_cut: false,
                error: None,
            }
        );
        let calls = server.calls.borrow().join("\n");
        assert!(calls.contains("ask app1.example.com/up"));
        assert!(calls.contains("runuser -u site_1 -- /usr/bin/head -c 262144 -- /home/site_1/app-1/shared/.env"));
        assert!(calls.contains("--since=@1700000000") && calls.contains("_UID=1234 _SYSTEMD_UNIT=app-1-web.service"));
        // A release that never went live is not why the site is down.
        assert!(!calls.contains("_trial"));
        for changes in ["restart", "start ", "stop", "reload", "write"] {
            assert!(!calls.contains(changes), "{changes}: {calls}");
        }
    }
}

#[test]
fn a_site_in_mysql_hears_about_mysql() {
    let spec = SiteSpec {
        database_kind: DatabaseKind::Mysql,
        ..php()
    };
    let refused = "ERROR 1045 (28000): Access denied for user 'shop'@'127.0.0.1' (using password: YES)";
    let mut server = Server::new()
        .with("head", format!("DB_URL=mysql://shop:{SECRET}@127.0.0.1:3306/shop\n"))
        .with("dash", refused);
    server.config.insert(
        "/var/lib/sokmo/database.json",
        r#"{"kind":"mysql","version":"9.7"}"#.into(),
    );
    let look = server.look(spec);
    keep("site-look.mysql", &look);
    assert_eq!((look.postgres, look.login), (None, Some(LoginLook::RefusedPassword)));
    // The units of the site are what this server says to every question about a unit.
    let database = look.database.unwrap();
    assert_eq!(
        (database.kind, database.version.as_str(), database.runs),
        (DatabaseKind::Mysql, "9.7", false)
    );
    let calls = server.calls.borrow().join("\n");
    assert!(!calls.contains("pg_lsclusters") && !calls.contains(SECRET));
    assert!(calls.contains("/usr/bin/mysql --no-defaults") || calls.contains("exec /usr/bin/timeout 3 /usr/bin/mysql"));
}

#[test]
fn the_site_runtime_decides_which_database_gets_the_login() {
    let file = "DATABASE_URL=postgres://shop@localhost/one\nDATABASE_URL=postgres://shop@localhost/two\n";
    for (runtime, name) in [(Runtime::Rust, "one"), (Runtime::Go, "two"), (Runtime::Php, "two")] {
        let mut spec = if runtime == Runtime::Php { php() } else { rust() };
        spec.runtime = Some(runtime);
        let server = Server::new().with("head", file);
        assert_eq!(server.look(spec).login, Some(LoginLook::Ok));
        let expected = format!("localhost\n5432\n{name}\nshop\n\n\n\n");
        assert!(server.given.borrow().contains(&expected));
    }
}

#[test]
fn without_a_site_runtime_the_last_database_setting_counts() {
    let old = serde_json::to_string(&record(crate::tests::spec(1))).unwrap();
    let record = Record::decode(&old, None).unwrap();
    let url = "DATABASE_URL=postgres://shop@localhost/one\n";
    let parts = "DB_CONNECTION=pgsql\nDB_DATABASE=shop\nDB_USERNAME=shop\nDB_HOST=one\nDB_HOST=two";
    for (file, host, name) in [
        (
            format!("{url}DATABASE_URL=postgres://shop@localhost/two\n"),
            "localhost",
            "two",
        ),
        (
            format!("DB_URL=\nDB_URL=postgres://shop@localhost/two\n{url}"),
            "localhost",
            "two",
        ),
        (parts.into(), "two", "shop"),
        (url.to_owned(), "localhost", "one"),
        (url.repeat(2), "localhost", "one"),
        (format!("export\t{url}"), "localhost", "one"),
    ] {
        let server = Server::new().with("head", file);
        assert_eq!(server.look(record.site.clone()).login, Some(LoginLook::Ok));
        let expected = format!("{host}\n5432\n{name}\nshop\n\n\n\n");
        assert!(server.given.borrow().contains(&expected));
    }
}

#[test]
fn the_login_goes_to_the_client_and_nowhere_else() {
    let refused = "psql: error: FATAL:  password authentication failed for user \"shop\"";
    let server = Server::new().with("dash", refused);
    server.status.set(Some(500));
    let look = server.look(php());
    assert_eq!((look.answer, look.login), (Some(500), Some(LoginLook::RefusedPassword)));
    assert!(
        server
            .given
            .borrow()
            .contains(&format!("127.0.0.1\n5432\nshop\nshop\n{SECRET}\n\n\n"))
    );
    assert!(!server.calls.borrow().join("\n").contains(SECRET));
    let said = serde_json::to_string(&look).unwrap();
    assert!(!said.contains(SECRET) && !said.contains("shop"), "{said}");
}

#[test]
fn an_app_that_does_not_run_is_not_asked() {
    for (state, expected) in [
        ("failed", UnitState::Failed),
        ("inactive", UnitState::Stopped),
        ("activating", UnitState::Restarting),
    ] {
        let server = Server::new().with("systemctl", units(state, "active"));
        let look = server.look(php());
        assert_eq!(look.app.unwrap().state, expected);
        assert_eq!(look.answer, Some(0));
        assert!(
            !server.calls.borrow().iter().any(|call| call.starts_with("ask ")),
            "a request would start it"
        );
    }
    let silent = Server::new();
    silent.status.set(None);
    assert_eq!(silent.look(rust()).answer, Some(0));
}

#[test]
fn a_part_that_cannot_be_read_is_not_known_and_leaves_the_others_alone() {
    let whole = Server::new().look(php());
    let unknown = |program| Server::new().without(program).look(php());
    assert_eq!(
        unknown("systemctl"),
        SiteLook {
            web_server: None,
            app: None,
            answer: None,
            ..whole.clone()
        }
    );
    assert_eq!(
        unknown("readlink"),
        SiteLook {
            answer: None,
            ..whole.clone()
        }
    );
    assert_eq!(
        unknown("pg_lsclusters"),
        SiteLook {
            postgres: None,
            ..whole.clone()
        }
    );
    assert_eq!(unknown("max_connections").postgres.unwrap().connections, None);
    assert_eq!(
        unknown("head"),
        SiteLook {
            login: None,
            ..whole.clone()
        }
    );
    assert_eq!(
        unknown("dash"),
        SiteLook {
            login: Some(LoginLook::Unknown),
            ..whole.clone()
        }
    );
    assert_eq!(
        unknown("journalctl"),
        SiteLook {
            log_read: false,
            log_cut: false,
            ..whole
        }
    );
}

#[test]
fn a_database_that_is_down_or_elsewhere_is_told_apart() {
    let down = Server::new()
        .with("pg_lsclusters", "18 main 5432 down postgres /x /y\n")
        .with("dash", "psql: error: Connection refused");
    let look = down.look(rust());
    assert_eq!(
        look.postgres,
        Some(PostgresLook {
            version: 18,
            runs: false,
            connections: None
        })
    );
    assert_eq!(look.login, Some(LoginLook::NotReachable));

    let mut elsewhere = Server::new();
    elsewhere.config.insert("/var/lib/sokmo/role.json", "\"app\"".into());
    let look = elsewhere.look(rust());
    assert_eq!((look.postgres, look.login), (None, Some(LoginLook::Ok)));

    let none = Server::new().with("head", "APP_NAME=Shop\n");
    assert_eq!(none.look(rust()).login, None);
    assert!(!none.calls.borrow().iter().any(|call| call.contains("dash")));
}

#[test]
fn an_error_of_a_site_before_with_the_same_name_is_not_asked_for() {
    let mut server = Server::new();
    server
        .config
        .insert("/var/lib/sokmo/sites/1.began", "1700000100".into());
    server.look(php());
    let calls = server.calls.borrow().join("\n");
    assert!(calls.contains("--since=@1700000100") && !calls.contains("--since=@1700000000"));
}

#[test]
fn the_newest_error_is_counted_with_its_equals() {
    let refused = |at| {
        entry(
            at,
            "[2026-12-24 14:02:11] production.ERROR: refused {\"exception\":\"x\"}",
        )
    };
    let coloured = serde_json::json!({
        "__REALTIME_TIMESTAMP": "1700000040000000",
        "MESSAGE": "[2026-12-24 14:03:11] production.ERROR: refused".bytes().collect::<Vec<_>>(),
    });
    let lines = [
        entry(
            1_700_000_050,
            "[2026-12-24 14:04:11] production.WARNING: no ERROR at all",
        ),
        coloured.to_string(),
        entry(1_700_000_030, "[2026-12-24 14:02:41] production.ERROR: another"),
        refused(1_700_000_020),
        refused(1_700_000_010),
        "not json".into(),
    ];
    let look = Server::new().with("journalctl", lines.join("\n")).look(php());
    keep("site-look.error", &look);
    assert_eq!(
        look.error,
        Some(ErrorLook {
            line: "refused".into(),
            count: 3,
            more: false,
            first: 1_700_000_010,
            last: 1_700_000_040,
        })
    );
    let many = vec![refused(1_700_000_010); ERRORS].join("\n");
    assert!(Server::new().with("journalctl", many).look(php()).error.unwrap().more);
}

/// Lines that only look like errors can hide an older one.
#[test]
fn a_search_that_reached_its_limit_without_an_error_says_so() {
    let info = entry(1_700_000_010, r#"{"level":"info","message":"Error"}"#);
    for (lines, cut) in [(ERRORS, true), (ERRORS - 1, false)] {
        let look = Server::new()
            .with("journalctl", vec![info.clone(); lines].join("\n"))
            .look(php());
        assert_eq!((look.log_read, &look.error), (true, &None));
        let said = serde_json::to_value(&look).unwrap();
        assert_eq!(said.get("log_cut").is_some(), cut);
    }
}

#[test]
fn only_a_registered_site_and_a_plain_path_are_accepted() {
    let server = Server::new();
    let records = [record(rust())];
    for (id, path, since) in [
        (2, "/up", 1),
        (1, "up", 1),
        (1, "/up?x=1", 1),
        (1, "/up\r\nHost: x", 1),
        (1, "/up", 0),
    ] {
        assert!(look(&server, &records, id, path, since).is_err(), "{id} {path} {since}");
    }
    assert!(server.calls.borrow().is_empty());
}

#[test]
fn a_page_on_a_port_gives_its_status_or_nothing() {
    let ask = |answer: &'static [u8]| {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let read = stream.read(&mut request).unwrap();
            stream.write_all(answer).unwrap();
            String::from_utf8_lossy(&request[..read]).into_owned()
        });
        let status = web_page(port, "shop.example.com", "/up", ANSWER).ok();
        (status, server.join().unwrap())
    };
    let (status, request) = ask(b"HTTP/1.1 503 Service Unavailable\r\n\r\n");
    assert_eq!(status, Some(503));
    assert!(request.starts_with("GET /up HTTP/1.1\r\nHost: shop.example.com\r\n"));
    assert_eq!(ask(b"SSH-2.0-OpenSSH 9.9 here").0, None);
    assert_eq!(ask(b"HTTP/1.1").0, None);
    assert!(web_page(1, "shop.example.com", "/up", ANSWER).is_err());
}

#[test]
fn finding_the_php_release_takes_none_of_the_time_to_answer() {
    let server = Server::new();
    server.look(php());
    assert_eq!(server.page_limit.get(), ANSWER);
    health(&server, &[record(php())], 1, "/up").unwrap();
    assert_eq!(server.page_limit.get(), HEALTH);
}

#[test]
fn a_deploy_gets_the_answer_of_the_app_itself() {
    for spec in [rust(), php()] {
        // A PHP site that sleeps is asked too: the deploy wants it to start.
        let server = Server::new().with("systemctl", units("inactive", "active"));
        let answer = |status| {
            server.status.set(status);
            health(&server, &[record(spec.clone())], 1, "/up").unwrap()
        };
        assert_eq!([answer(Some(200)), answer(Some(500)), answer(None)], [200, 500, 0]);
        assert!(server.calls.borrow().iter().any(|call| call.ends_with("/up")));
        assert!(!server.calls.borrow().iter().any(|call| call.contains("journalctl")));
        assert!(health(&server, &[record(spec.clone())], 2, "/up").is_err());
        assert!(health(&server, &[record(spec.clone())], 1, "/up;id\n").is_err());
    }
    let empty = Server::new().without("readlink");
    assert!(health(&empty, &[record(php())], 1, "/up").is_err(), "no release to ask");
}

/// journalctl leaves out the others, so an error that is missing here is never read.
#[test]
fn the_search_finds_every_error_that_is_known() {
    let mut lines = vec![
        "PHP Fatal error:  Uncaught Exception".to_owned(),
        "PHP Parse error:  syntax error, unexpected token \"}\"".to_owned(),
        "panic: runtime error".to_owned(),
        "fatal error: all goroutines are asleep".to_owned(),
        "thread 'main' panicked at src/main.rs:1:1:".to_owned(),
        "time=2026-12-24T14:02:11Z level=ERROR msg=refused".to_owned(),
    ];
    for level in ["ERROR", "CRITICAL", "ALERT", "EMERGENCY", "FATAL"] {
        lines.push(format!("[2026-12-24 14:02:11] production.{level}: refused"));
    }
    for level in ["error", "critical", "alert", "emergency", "fatal", "panic"] {
        let title = format!("{}{}", level[..1].to_uppercase(), &level[1..]);
        for level in [level.to_owned(), title, level.to_uppercase()] {
            lines.push(serde_json::json!({ "level": level, "message": "refused" }).to_string());
        }
    }
    for line in lines {
        assert!(error_in(&line).is_some(), "not known: {line}");
        assert!(
            MAYBE_ERROR.split('|').any(|word| line.contains(word)),
            "not searched for: {line}"
        );
    }
}
