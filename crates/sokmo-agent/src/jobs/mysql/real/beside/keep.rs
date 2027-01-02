//! The restore of the agent that leaves its copy, from the backup to the locked account.

use super::*;

const COPY: &str = "sokmo_test_shop_restored_20270103_040506";
const OLDER: &str = "sokmo_test_shop_restored_20261231_235959";
const NEXT: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ac";

struct Kept(Beside);

impl Kept {
    fn new(more: &str) -> Self {
        let kept = Self(Beside::new(more));
        kept.remove();
        kept
    }

    fn remove(&self) {
        self.0.sql(&format!(
            "DROP DATABASE IF EXISTS `{COPY}`; DROP DATABASE IF EXISTS `{OLDER}`; DROP DATABASE IF EXISTS `sokmo-copies`;
             DROP USER IF EXISTS '{}'@'localhost'; DROP USER IF EXISTS '{}'@'localhost';",
            account(ID),
            account(NEXT)
        ));
    }

    fn restore(&self, id: &str, keep_as: &str) -> Option<JobProblem> {
        let fixture = &self.0.0;
        let (object, key) = seal(&fixture.back_up());
        let storage = Storage::new(object.clone(), []);
        let download = download(&storage.url, object.len(), &key);
        let mut status = JobStatus {
            database: fixture.site.kind,
            ..status(id)
        };
        let mysql = Mysql { id, ..fixture.mysql() };
        let problem = mysql
            .restore(&mut status, &download, Some(keep_as), &mut |_| Ok(()))
            .unwrap_or_else(|error| panic!("{error:#}"));
        assert_eq!(status.restored.is_some(), problem.is_none());
        problem
    }

    /// The databases with the name of a copy, and the accounts of jobs.
    fn there(&self) -> String {
        self.0.sql(&format!(
            "SELECT schema_name FROM information_schema.schemata WHERE schema_name IN ('{COPY}', '{OLDER}') ORDER BY 1;
             SELECT user FROM mysql.user WHERE user REGEXP '^[0-9a-f]{{32}}$' ORDER BY 1;"
        ))
    }

    fn kind(&self) -> DatabaseKind {
        self.0.0.site.kind
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.remove();
    }
}

fn both(copy: &str, id: &str) -> String {
    format!("{copy}\n{}", account(id))
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_kept_copy_is_whole_closed_and_known() {
    let kept = Kept::new("");
    let (beside, fixture) = (&kept.0, &kept.0.0);
    beside.sql(&format!(
        "SET GLOBAL event_scheduler = OFF;
         USE {SHOP};
         CREATE EVENT beat ON SCHEDULE EVERY 1 SECOND DO DELETE FROM orders WHERE id = 900;
         CREATE EVENT `odd `` 京都` ON SCHEDULE EVERY 1 DAY DISABLE DO SET @a = 1;"
    ));
    let defaults = |of: &str| {
        beside.sql(&format!(
            "SELECT default_character_set_name, default_collation_name FROM information_schema.schemata
             WHERE schema_name = '{of}';"
        ))
    };
    // A parameter without a collation of its own takes the one of the database.
    beside.sql(&format!(
        "ALTER DATABASE {SHOP} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
         USE {SHOP};
         CREATE TABLE words (word VARCHAR(20));
         INSERT INTO words VALUES ('a'), ('b');
         CREATE PROCEDURE finds(wanted VARCHAR(20)) SELECT COUNT(*) FROM words WHERE word = wanted;"
    ));
    let live = fixture.contents(SHOP);
    assert_eq!(kept.restore(NEXT, COPY), None);
    beside.sql("SET GLOBAL event_scheduler = ON;");

    assert_eq!(defaults(COPY), "utf8mb4\tutf8mb4_unicode_ci");
    assert_eq!(beside.sql(&format!("CALL `{COPY}`.finds('a');")), "1");

    // Of the two, only the live one has events that run.
    let states = |of: &str| beside.events(of, "status");
    assert!(states(SHOP).contains("beat\tENABLED"));
    assert_eq!(states(COPY).lines().count(), 3);
    assert!(states(COPY).lines().all(|line| line.ends_with("\tDISABLED")));
    pause(1500);
    assert_eq!(fixture.contents(COPY), live);
    let names = format!(
        "SELECT names, missing FROM `sokmo-copies`.events_on WHERE job = '{}';",
        account(NEXT)
    );
    assert_eq!(beside.sql(&names), "[\"beat\",\"tick\"]\t[]");

    // Nobody comes in as its account, and the views still work for the app.
    assert!(ask_as(&fixture.host, &account(NEXT), "SELECT 1;", "60", &[]).is_err());
    beside.sql(&format!("GRANT ALL ON {} TO '{APP}'@'localhost';", all_tables(COPY)));
    let asks = format!("SELECT COUNT(*) FROM `{COPY}`.asks; CALL `{COPY}`.hello();");
    assert_eq!(beside.ask_in(COPY, APP, &asks).unwrap(), "900\n2");

    // The next jobs leave it, here a backup, and another restore is refused.
    clean(&fixture.host, kept.kind()).unwrap();
    fixture.back_up();
    assert_eq!(kept.restore(ID, OLDER), Some(JobProblem::CopyExists));
    clean_failed(&fixture.host, kept.kind(), Cleanup::Unit, ID).unwrap();
    assert_eq!(kept.there(), both(COPY, NEXT));
    clean_failed(&fixture.host, kept.kind(), Cleanup::Unit, NEXT).unwrap();
    assert_eq!(kept.there(), "");
}

/// A name can come back with other letters, and in MySQL an event for a moment that passed does not come back.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn every_event_in_the_list_is_in_the_copy_and_the_others_stand_apart() {
    let kept = Kept::new("");
    let beside = &kept.0;
    beside.sql(&format!("SET GLOBAL event_scheduler = OFF; USE {SHOP};"));
    // For the server, the two bytes of é are two letters here.
    beside.sql(&format!(
        "USE {SHOP};
         SET NAMES latin1;
         CREATE EVENT `café` ON SCHEDULE EVERY 1 DAY DO SET @a = 1;
         CREATE EVENT once ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 SECOND DO SET @a = 1;
         DO SLEEP(2);"
    ));
    assert_eq!(kept.restore(NEXT, COPY), None);
    let row = beside.sql("SELECT names, missing FROM `sokmo-copies`.events_on;");
    let (names, missing) = row.split_once('\t').unwrap();
    let list = |names: &str| serde_json::from_str::<Vec<String>>(names).unwrap();
    let (mut all, there) = (list(names), beside.events(COPY, "status"));
    assert!(all.contains(&"tick".into()));
    for name in &all {
        assert!(there.contains(&format!("{name}\tDISABLED")), "{name} in {there}");
    }
    for name in list(missing) {
        assert!(!there.contains(&format!("{name}\t")), "{name} in {there}");
        all.push(name);
    }
    all.sort();
    assert_eq!(all, ["cafÃ©", "once", "tick"]);
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn what_an_unfinished_restore_left_goes_with_the_next_job() {
    let kept = Kept::new("");
    let fixture = &kept.0.0;
    fixture.mysql().make_kept(COPY).unwrap();
    assert_eq!(kept.there(), both(COPY, ID));
    clean(&fixture.host, kept.kind()).unwrap();
    assert_eq!(kept.there(), "");

    // A cut before the database leaves only the account. After it, both stay until somebody removes the database.
    let left = || left(&fixture.host, ID).unwrap();
    let plan = || {
        let mysql = fixture.mysql();
        mysql
            .make(COPY, &format!("sokmo-plan:owner-1:{COPY}"), "", "SELECT 1;")
            .unwrap_err();
    };
    plan();
    clean(&fixture.host, kept.kind()).unwrap();
    assert!(kept.there().is_empty() && !left());
    plan();
    kept.0.sql(&format!("CREATE DATABASE `{COPY}`;"));
    for _ in 0..2 {
        clean_failed(&fixture.host, kept.kind(), Cleanup::Unit, ID).unwrap();
        assert_eq!(kept.there(), both(COPY, ID));
        assert!(left());
    }
    kept.0.sql(&format!("DROP DATABASE `{COPY}`;"));
    clean(&fixture.host, kept.kind()).unwrap();
    assert!(kept.there().is_empty() && !left());

    // Without the mark, a database is somebody's.
    kept.0.sql(&format!("CREATE DATABASE `{COPY}`;"));
    clean_failed(&fixture.host, kept.kind(), Cleanup::Unit, ID).unwrap();
    assert_eq!(kept.restore(ID, COPY), Some(JobProblem::CopyExists));
    assert_eq!(kept.there(), COPY);
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_restore_names_what_did_not_load_and_leaves_nothing() {
    let refused = |more: &str, expected: JobProblem| {
        let kept = Kept::new(more);
        let live = kept.0.0.contents(SHOP);
        assert_eq!(kept.restore(ID, COPY), Some(expected), "{more}");
        clean_failed(&kept.0.0.host, kept.kind(), Cleanup::Unit, ID).unwrap();
        assert_eq!(kept.there(), "");
        assert_eq!(kept.0.0.contents(SHOP), live);
    };
    refused(
        &format!("CREATE VIEW outside AS SELECT id FROM {OTHER}.kept;"),
        JobProblem::UsesOtherDatabase,
    );
    refused(
        "CREATE TABLE files (id INT PRIMARY KEY, body LONGBLOB);
         SET @size = @@GLOBAL.max_allowed_packet / 4 * 3;
         INSERT INTO files VALUES (1, REPEAT('\\0', @size));",
        JobProblem::RowTooLarge,
    );
    if Real::new().kind() == DatabaseKind::Mariadb {
        refused(
            "CREATE TABLE tickets (id INT PRIMARY KEY DEFAULT NEXTVAL(numbers), note TEXT);",
            JobProblem::UsesSequence,
        );
    } else {
        // MariaDB makes no backup of such a view: the account of the job may not run that function.
        refused(
            &format!(
                "CREATE FUNCTION {OTHER}.one() RETURNS INT DETERMINISTIC RETURN 1;
                 CREATE VIEW outside AS SELECT {OTHER}.one() AS one;"
            ),
            JobProblem::UsesOtherDatabase,
        );
    }
}
