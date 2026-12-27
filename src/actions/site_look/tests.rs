use laravel::time::Timestamp;
use sokmo_engine::look::{DatabaseLook, PostgresLook};

use super::*;

const RUNNING: Option<UnitLook> = Some(UnitLook {
    state: UnitState::Running,
    since: Some(1_700_000_000),
});

fn works() -> SiteLook {
    SiteLook {
        web_server: RUNNING,
        app: RUNNING,
        answer: Some(200),
        postgres: Some(PostgresLook {
            version: 18,
            runs: true,
            connections: Some((3, 100)),
        }),
        login: Some(LoginLook::Ok),
        database: None,
        log_read: true,
        log_cut: false,
        error: None,
    }
}

struct Picture {
    parts: Vec<Part>,
    reason: Option<String>,
}

impl Picture {
    fn of(code: Option<i32>, look: Option<&SiteLook>, database: Database) -> Self {
        Self::with(code, look, database, DatabaseKind::Postgresql)
    }

    fn with(code: Option<i32>, look: Option<&SiteLook>, database: Database, program: DatabaseKind) -> Self {
        let known = Known {
            way: None,
            web_server: WebServer::Nginx,
            health_path: "/up",
            check: code.map(|code| (code, Timestamp::UNIX_EPOCH)),
            look,
            database,
            program: Some(program),
        };
        let parts = known.parts();
        Self {
            reason: known.reason(&parts).map(|reason| reason.text),
            parts,
        }
    }

    /// One letter for each part, and the line before it: `-` works, `x` is broken, `?` is not known.
    fn drawn(&self) -> String {
        let sign = |state, [ok, bad, unknown]: [char; 3]| match state {
            State::Ok => ok,
            State::Bad => bad,
            State::Unknown => unknown,
        };
        let mut drawn = String::new();
        for (at, part) in self.parts.iter().enumerate() {
            if at > 0 {
                drawn.push(sign(part.line, ['-', 'x', '?']));
            }
            drawn.push(sign(part.state, ['o', 'B', '.']));
        }
        drawn
    }

    fn fact(&self, kind: PartKind) -> &str {
        &self.parts.iter().find(|part| part.kind == kind).unwrap().fact
    }
}

fn here(code: i32, look: &SiteLook) -> Picture {
    Picture::of(Some(code), Some(look), Database::Here)
}

#[test]
fn a_redirect_or_a_fine_app_puts_the_way_in_question() {
    for (code, app_answers, asked) in [
        (200, true, false),
        (301, false, true),
        (308, false, true),
        (525, false, true),
        (526, false, true),
        (500, false, false),
        (0, false, false),
        // The app is fine, and somebody else answered or nobody.
        (404, true, true),
        (0, true, true),
        (304, false, false),
    ] {
        assert_eq!(way_is_in_question(code, app_answers), asked, "{code} {app_answers}");
    }
}

#[test]
fn it_stops_between_the_app_and_a_database_that_refuses_its_login() {
    for (login, cut, reason) in [
        (
            LoginLook::RefusedPassword,
            "Login refused",
            "The database refuses the login of the app.",
        ),
        (
            LoginLook::DoesNotExist,
            "Not found",
            "PostgreSQL does not know the database or the login of the app.",
        ),
        (
            LoginLook::NotReachable,
            "No connection",
            "The database does not answer the server of the app.",
        ),
    ] {
        let picture = here(
            500,
            &SiteLook {
                answer: Some(500),
                login: Some(login),
                ..works()
            },
        );
        assert_eq!(picture.drawn(), "o-o-Bxo");
        assert_eq!(picture.parts[3].cut.as_deref(), Some(cut));
        assert_eq!(picture.reason.as_deref(), Some(reason));
        assert_eq!(picture.fact(PartKind::App), "It answers with error 500");
        assert_eq!(
            picture.fact(PartKind::Database),
            "PostgreSQL 18 runs. 3 of 100 connections are used"
        );
    }
}

#[test]
fn mysql_is_named_and_postgresql_beside_it_says_nothing() {
    let look = |runs, connections, login| SiteLook {
        answer: Some(500),
        // PostgreSQL runs on the same server, for other sites.
        database: Some(DatabaseLook {
            kind: DatabaseKind::Mysql,
            version: "9.7".into(),
            runs,
            connections,
        }),
        login: Some(login),
        ..works()
    };
    let drawn = |look: &SiteLook| {
        let picture = Picture::with(Some(500), Some(look), Database::Here, DatabaseKind::Mysql);
        (
            picture.drawn(),
            picture.fact(PartKind::Database).to_owned(),
            picture.reason.unwrap(),
        )
    };
    for (look, signs, fact, reason) in [
        (
            look(false, None, LoginLook::NotReachable),
            "o-o-B?B",
            "MySQL 9.7 does not run",
            "MySQL does not run on its server.",
        ),
        (
            look(true, Some((3, 200)), LoginLook::DoesNotExist),
            "o-o-Bxo",
            "MySQL 9.7 runs. 3 of 200 connections are used",
            "MySQL does not know the database or the login of the app.",
        ),
        (
            look(true, Some((3, 200)), LoginLook::RefusedPassword),
            "o-o-Bxo",
            "MySQL 9.7 runs. 3 of 200 connections are used",
            "The database refuses the login of the app.",
        ),
        (
            look(true, Some((200, 200)), LoginLook::TooManyConnections),
            "o-o-B?B",
            "Every connection is in use",
            "The database has no free connection for the app.",
        ),
    ] {
        assert_eq!(drawn(&look), (signs.to_owned(), fact.to_owned(), reason.to_owned()));
    }
}

#[test]
fn a_database_can_be_the_problem_itself() {
    let down = PostgresLook {
        version: 18,
        runs: false,
        connections: None,
    };
    let picture = here(
        500,
        &SiteLook {
            answer: Some(500),
            postgres: Some(down),
            login: Some(LoginLook::NotReachable),
            ..works()
        },
    );
    assert_eq!(picture.drawn(), "o-o-B?B");
    assert_eq!(
        picture.reason.as_deref(),
        Some("PostgreSQL does not run on its server.")
    );

    let full = here(
        500,
        &SiteLook {
            answer: Some(500),
            login: Some(LoginLook::TooManyConnections),
            ..works()
        },
    );
    assert_eq!(full.drawn(), "o-o-B?B");
    assert_eq!(full.fact(PartKind::Database), "Every connection is in use");
}

#[test]
fn an_app_that_does_not_run_or_answer_is_the_part_that_stops() {
    for (state, answer, code, fact, reason) in [
        (
            UnitState::Stopped,
            Some(0),
            502,
            "It does not run",
            "The app does not run.",
        ),
        (
            UnitState::Failed,
            Some(0),
            502,
            "It stopped by itself",
            "The app stopped by itself.",
        ),
        (
            UnitState::Restarting,
            Some(0),
            502,
            "The server is starting it",
            "The app is not up yet: its server is starting it.",
        ),
        (
            UnitState::Running,
            Some(0),
            504,
            "It runs, but gives no answer",
            "The app runs, but gives no answer.",
        ),
        (
            UnitState::Running,
            Some(404),
            404,
            "It answers /up with 404",
            "The app answers /up with 404.",
        ),
    ] {
        let app = Some(UnitLook {
            state,
            since: Some(1_700_000_000),
        });
        let picture = here(code, &SiteLook { app, answer, ..works() });
        assert_eq!(picture.drawn().replace("o-o-B", "o-o?B"), "o-o?B-o");
        assert_eq!(picture.fact(PartKind::App), fact);
        assert_eq!(picture.reason.as_deref(), Some(reason));
        let has_time = matches!(state, UnitState::Stopped | UnitState::Failed);
        assert_eq!(picture.parts[2].since.is_some(), has_time, "{state:?}");
    }
}

#[test]
fn it_can_stop_before_the_app() {
    let web_server = Some(UnitLook {
        state: UnitState::Failed,
        since: None,
    });
    let picture = here(0, &SiteLook { web_server, ..works() });
    assert_eq!(picture.drawn(), ".?B?o-o");
    assert_eq!(picture.fact(PartKind::WebServer), "Nginx stopped by itself");
    assert_eq!(picture.reason.as_deref(), Some("Nginx does not run on its server."));

    let picture = here(0, &works());
    assert_eq!(picture.drawn(), ".xo?o-o");
    assert_eq!(picture.parts[1].cut.as_deref(), Some("No answer"));

    let picture = here(502, &works());
    assert_eq!(picture.drawn(), "o-oxo-o");
    assert_eq!(picture.parts[2].cut.as_deref(), Some("Visitors got 502"));
}

#[test]
fn without_the_server_only_the_last_check_speaks() {
    let alone = |code| Picture::of(code, None, Database::Here);
    for (code, drawn, app, reason) in [
        (Some(502), "o-o?B?.", "Nginx gets no answer from it", None),
        (Some(500), "o-o-B?.", "Visitors get 500", None),
        (Some(503), "o-o?B?.", "Visitors get 503", None),
        (Some(0), ".?.?.?.", "Not known", None),
        (None, ".?.?.?.", "Not known", None::<&str>),
    ] {
        let picture = alone(code);
        assert_eq!(picture.drawn(), drawn, "{code:?}");
        assert_eq!(picture.fact(PartKind::App), app);
        assert_eq!(picture.fact(PartKind::Database), "Not known");
        assert_eq!(picture.reason.as_deref(), reason);
    }
}

#[test]
fn a_database_on_another_server_is_only_what_its_login_shows() {
    let elsewhere = |login| {
        Picture::of(
            Some(500),
            Some(&SiteLook {
                answer: Some(500),
                login,
                ..works()
            }),
            Database::Elsewhere,
        )
    };
    let refused = elsewhere(Some(LoginLook::RefusedPassword));
    assert_eq!(
        (refused.drawn(), refused.fact(PartKind::Database)),
        ("o-o-Bxo".into(), "PostgreSQL answers")
    );
    let away = elsewhere(Some(LoginLook::NotReachable));
    assert_eq!(
        (away.drawn(), away.fact(PartKind::Database)),
        ("o-o-Bx.".into(), "Not known")
    );
    let unknown = elsewhere(Some(LoginLook::Unknown));
    assert_eq!(unknown.drawn(), "o-o-B?.");
    assert_eq!(unknown.reason.as_deref(), Some("The app answers with error 500."));

    let none = Picture::of(
        Some(500),
        Some(&SiteLook {
            answer: Some(500),
            ..works()
        }),
        Database::None,
    );
    assert_eq!(none.drawn(), "o-o-B");
}
