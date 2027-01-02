//! What works in the copy when nobody can come in as its account, and what that account can still do.

use super::*;

const OBJECTS: &str = r"
CREATE TABLE log (id INT PRIMARY KEY AUTO_INCREMENT, what VARCHAR(40), who VARCHAR(100));
CREATE SQL SECURITY DEFINER VIEW definer_view AS SELECT id FROM orders;
CREATE SQL SECURITY INVOKER VIEW invoker_view AS SELECT id FROM orders;
CREATE FUNCTION definer_count() RETURNS INT READS SQL DATA SQL SECURITY DEFINER RETURN (SELECT COUNT(*) FROM orders);
CREATE FUNCTION invoker_count() RETURNS INT READS SQL DATA SQL SECURITY INVOKER RETURN (SELECT COUNT(*) FROM orders);
CREATE PROCEDURE definer_writes() SQL SECURITY DEFINER INSERT INTO log (what, who) VALUES ('definer', CURRENT_USER());
CREATE PROCEDURE invoker_writes() SQL SECURITY INVOKER INSERT INTO log (what, who) VALUES ('invoker', CURRENT_USER());
CREATE PROCEDURE definer_empties() SQL SECURITY DEFINER TRUNCATE TABLE log;
CREATE TRIGGER notes AFTER INSERT ON orders FOR EACH ROW INSERT INTO log (what, who) VALUES ('trigger', CURRENT_USER());
";

/// Each way in which the app uses them.
const USES: [(&str, &str); 9] = [
    ("definer view", "SELECT COUNT(*) FROM definer_view;"),
    ("view with a function", "SELECT COUNT(two) FROM asks;"),
    ("definer function", "SELECT definer_count();"),
    ("definer procedure", "CALL definer_writes();"),
    ("trigger", "INSERT INTO orders (account_id, at) VALUES (1, NOW());"),
    ("definer truncate", "CALL definer_empties();"),
    ("invoker view", "SELECT COUNT(*) FROM invoker_view;"),
    ("invoker function", "SELECT invoker_count();"),
    ("invoker procedure", "CALL invoker_writes();"),
];

/// Every right of the account, and what stops working without it.
const NEEDS: [(&str, &[&str]); 17] = [
    (
        "SELECT",
        &["definer view", "view with a function", "definer function", "trigger"],
    ),
    ("INSERT", &["definer procedure", "trigger"]),
    ("UPDATE", &["trigger"]),
    ("DELETE", &[]),
    ("CREATE", &[]),
    ("DROP", &["definer truncate"]),
    ("REFERENCES", &[]),
    ("INDEX", &[]),
    ("ALTER", &[]),
    ("CREATE TEMPORARY TABLES", &[]),
    ("LOCK TABLES", &[]),
    ("CREATE VIEW", &[]),
    ("SHOW VIEW", &[]),
    ("CREATE ROUTINE", &[]),
    ("ALTER ROUTINE", &[]),
    (
        "EXECUTE",
        &[
            "view with a function",
            "definer function",
            "definer procedure",
            "definer truncate",
        ],
    ),
    ("TRIGGER", &["trigger"]),
];

impl Beside {
    fn everything_works(&self) {
        let app = |sql: &str| self.ask(APP, sql).unwrap();
        app("CALL definer_empties();");
        for question in [
            "SELECT COUNT(*) FROM definer_view;",
            "SELECT COUNT(*) FROM invoker_view;",
            "SELECT definer_count();",
            "SELECT invoker_count();",
            "SELECT COUNT(two) FROM asks;",
        ] {
            assert_eq!(app(question), "900", "{question}");
        }
        app("CALL definer_writes(); CALL invoker_writes();
             INSERT INTO orders (id, account_id, at) VALUES (5000, 1, NOW());
             DELETE FROM orders WHERE id = 5000;");
        let owner = account(ID);
        assert_eq!(
            app("SELECT CONCAT(what, ' ', who) FROM log ORDER BY id;"),
            format!("definer {owner}@localhost\ninvoker {APP}@localhost\ntrigger {owner}@localhost")
        );
    }

    fn fails(&self) -> Vec<&'static str> {
        let fails = |(_, sql): &&(&str, &str)| self.ask(APP, sql).is_err();
        USES.iter().filter(fails).map(|(name, _)| *name).collect()
    }
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn views_routines_and_triggers_work_after_their_account_is_locked() {
    let beside = Beside::new(OBJECTS);
    beside.load_and_lock(&beside.back_up());
    beside.everything_works();
    // MySQL says that the account is locked. In MariaDB nobody can prove to be it in the first place.
    let refused = code(&beside.ask(&account(ID), "SELECT 1;").unwrap_err());
    assert_eq!(refused, if beside.mariadb() { 1698 } else { 3118 });

    beside.restart(false);
    beside.everything_works();
    assert!(beside.ask(&account(ID), "SELECT 1;").is_err());
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_locked_account_needs_the_rights_that_its_objects_use() {
    let beside = Beside::new(OBJECTS);
    beside.load_and_lock(&beside.back_up());
    assert_eq!(beside.fails(), [""; 0]);
    let of = format!("ON {}", all_tables(&temporary(ID)));
    let account = account(ID);
    for (right, needed_by) in NEEDS {
        beside.sql(&format!("REVOKE {right} {of} FROM '{account}'@'localhost';"));
        assert_eq!(beside.fails(), needed_by, "without {right}");
        beside.sql(&format!("GRANT {right} {of} TO '{account}'@'localhost';"));
    }
    // Every object is the account's. Without it, only those with the rights of the caller are left.
    beside.sql(&format!("DROP USER '{account}'@'localhost';"));
    let (definer, invoker) = USES.split_at(6);
    assert_eq!(
        beside.fails(),
        definer.iter().map(|(name, _)| *name).collect::<Vec<_>>()
    );
    assert!(invoker.iter().all(|(_, sql)| beside.ask(APP, sql).is_ok()));
}

/// A routine can name any database when it is made. The rights are asked for when it is called.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_locked_account_reaches_no_other_database() {
    let beside = Beside::new(&format!(
        "CREATE PROCEDURE definer_reaches() SQL SECURITY DEFINER INSERT INTO {OTHER}.kept VALUES (8);
         CREATE PROCEDURE invoker_reaches() SQL SECURITY INVOKER INSERT INTO {OTHER}.kept VALUES (9);"
    ));
    beside.load_and_lock(&beside.back_up());
    let grants = beside.sql(&format!("SHOW GRANTS FOR '{}'@'localhost';", account(ID)));
    // The client writes each backslash twice.
    let grants = grants.replace("\\\\", "\\");
    let on: Vec<_> = grants
        .lines()
        .filter_map(|line| line.split(" ON ").nth(1)?.split(" TO ").next())
        .collect();
    assert_eq!(on, ["*.*", &all_tables(&temporary(ID))]);
    assert!(grants.starts_with("GRANT USAGE ON *.*"), "{grants}");

    for user in [APP, "root"] {
        let refused = beside.ask(user, "CALL definer_reaches();").unwrap_err();
        assert_eq!(code(&refused), 1142, "{user}");
    }
    assert_eq!(code(&beside.ask(APP, "CALL invoker_reaches();").unwrap_err()), 1142);
    assert_eq!(beside.0.left().1, "7");
    // So nothing of a copy may ever be called as root.
    beside.ask("root", "CALL invoker_reaches();").unwrap();
    assert_eq!(beside.0.left().1, "7,9");
}

/// As today: the next job removes each account with the mark of a job, and its copy.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_next_job_removes_a_copy_until_its_account_has_another_mark() {
    let beside = Beside::new("");
    let dump = beside.back_up();
    let there = || left(&beside.0.host, ID).unwrap();
    beside.load(&dump, false).unwrap();
    beside.sql(&format!("ALTER USER '{}'@'localhost' ACCOUNT LOCK;", account(ID)));
    clean(&beside.0.host, beside.0.site.kind).unwrap();
    assert!(!there(), "a lock alone does not keep the copy");

    beside.load_and_lock(&dump);
    clean(&beside.0.host, beside.0.site.kind).unwrap();
    assert!(there());
    assert_eq!(beside.ask(APP, "SELECT COUNT(*) FROM asks;").unwrap(), "900");
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_locked_login_keeps_its_sessions_until_they_are_closed() {
    let beside = Beside::new("CREATE TABLE log (what VARCHAR(40));");
    let mut session = beside.client(APP, SHOP).spawn().unwrap();
    let mut input = session.stdin.take().unwrap();
    let mut write = |what: &str| {
        let _ = writeln!(input, "INSERT INTO log VALUES ('{what}');");
    };
    let written = || beside.sql(&format!("SELECT GROUP_CONCAT(what) FROM {SHOP}.log;"));
    write("before");
    until("the session writes", || written() == "before");

    beside.sql(&format!("ALTER USER '{APP}'@'localhost' ACCOUNT LOCK;"));
    assert!(beside.client(APP, SHOP).output().is_ok_and(|out| !out.status.success()));
    write("locked");
    until("the locked session writes", || written() == "before,locked");
    // Nor does it help to take the rights in another way: the session has the database open.
    beside.sql(&format!("REVOKE ALL ON {} FROM '{APP}'@'localhost';", all_tables(SHOP)));
    write("without rights");
    pause(500);
    let after_revoke = written();
    println!("after the rights are gone: {after_revoke}");

    beside.disconnect(APP);
    write("closed");
    drop(input);
    let error = answer(session.wait_with_output().unwrap()).unwrap_err();
    println!("the session ends with {}", code(&error));
    assert_eq!(written(), after_revoke);
}
