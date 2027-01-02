//! What names its own database. In the copy such a name still means the old one.

use super::*;

/// Everything with a text of its own. The last one has an answer only in MariaDB, where a column can take its
/// value from a sequence.
const TEXTS: &str = "
SELECT CONCAT('VIEW ', table_name), view_definition FROM information_schema.views WHERE table_schema = 'DATABASE'
UNION ALL SELECT CONCAT(routine_type, ' ', routine_name), routine_definition
    FROM information_schema.routines WHERE routine_schema = 'DATABASE'
UNION ALL SELECT CONCAT('TRIGGER ', trigger_name), action_statement
    FROM information_schema.triggers WHERE trigger_schema = 'DATABASE'
UNION ALL SELECT CONCAT('EVENT ', event_name), event_definition
    FROM information_schema.events WHERE event_schema = 'DATABASE'
UNION ALL SELECT CONCAT('COLUMN ', table_name, '.', column_name), column_default
    FROM information_schema.columns WHERE table_schema = 'DATABASE' AND column_default LIKE '%nextval(%'
ORDER BY 1;";

/// Whether `text` has this name in front of a dot, which makes it the name of a database.
fn names(text: &str, database: &str) -> bool {
    let part = |letter: char| letter.is_alphanumeric() || letter == '_' || letter == '$';
    text.match_indices(database).any(|(at, _)| {
        let after = &text[at + database.len()..];
        let after = after.strip_prefix(['`', '"']).unwrap_or(after);
        !text[..at].ends_with(part) && after.trim_start().starts_with('.')
    })
}

impl Beside {
    fn that_name(&self, database: &str, name: &str) -> Vec<String> {
        // The client writes a line break and a tab in a text in this way.
        let texts = self.sql(&TEXTS.replace("DATABASE", database));
        let texts = texts.replace("\\n", " ").replace("\\t", " ");
        let found = texts.lines().filter_map(|line| line.split_once('\t'));
        found
            .filter(|(_, text)| names(text, name))
            .map(|(object, _)| object.to_owned())
            .collect()
    }
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn what_names_the_old_database_can_be_found_in_the_copy() {
    let beside = Beside::new(&format!(
        "CREATE VIEW by_name AS SELECT id FROM {SHOP}.orders;
         CREATE PROCEDURE plain() SELECT COUNT(*) FROM {SHOP}.orders;
         CREATE PROCEDURE quoted() SELECT COUNT(*) FROM `{SHOP}` . `orders`;
         CREATE FUNCTION counts_them() RETURNS INT READS SQL DATA RETURN (SELECT COUNT(*) FROM {SHOP}.orders);
         CREATE TRIGGER touches BEFORE DELETE ON orders FOR EACH ROW SET @seen = (SELECT COUNT(*) FROM {SHOP}.accounts);
         CREATE EVENT looks ON SCHEDULE EVERY 1 DAY DISABLE DO DELETE FROM {SHOP}.orders WHERE id = 0;
         CREATE PROCEDURE innocent() SELECT '{SHOP}' AS {SHOP}, 'x{SHOP}.y';"
    ));
    beside.load(&beside.back_up(), true).unwrap();
    beside.lock();
    let expected = [
        "EVENT looks",
        "FUNCTION counts_them",
        "PROCEDURE plain",
        "PROCEDURE quoted",
        "TRIGGER touches",
    ];
    assert_eq!(beside.that_name(&temporary(ID), SHOP), expected);
    // The server keeps a view with the name of its database, and a backup of one has none.
    assert!(
        beside
            .that_name(&temporary(ID), &temporary(ID))
            .contains(&"VIEW by_name".into())
    );
    beside.sql(&format!("DELETE FROM {SHOP}.orders;"));
    assert_eq!(beside.ask(APP, "SELECT COUNT(*) FROM by_name;").unwrap(), "900");
}

/// A name that is put together while it runs is in no text. With the rights of the copy's account it fails.
/// With those of the caller it fails only when the login of the app has lost the old database.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_name_that_nobody_can_find_reaches_the_old_database_only_with_rights_there() {
    let hidden = |name: &str, whose: &str| {
        format!(
            "CREATE PROCEDURE {name}() SQL SECURITY {whose} BEGIN
                 SET @question = CONCAT('SELECT COUNT(*) FROM ', 'sokmo_test', '_shop', '.orders');
                 PREPARE question FROM @question;
                 EXECUTE question;
             END ;;"
        )
    };
    let beside = Beside::new(&format!(
        "DELIMITER ;;
         {}
         {}
         DELIMITER ;",
        hidden("of_definer", "DEFINER"),
        hidden("of_invoker", "INVOKER")
    ));
    beside.load_and_lock(&beside.back_up());
    assert_eq!(beside.that_name(&temporary(ID), SHOP), [""; 0]);
    let call = |name: &str| beside.ask(APP, &format!("CALL {name}();"));

    assert_eq!(code(&call("of_definer").unwrap_err()), 1142);
    assert_eq!(call("of_invoker").unwrap(), "900");
    beside.sql(&format!("REVOKE ALL ON {} FROM '{APP}'@'localhost';", all_tables(SHOP)));
    for name in ["of_definer", "of_invoker"] {
        assert_eq!(code(&call(name).unwrap_err()), 1142, "{name}");
    }
}

/// These name a database in the backup itself. The load stops at them, and the live one stays as it is.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_view_or_a_key_into_another_database_stops_the_load() {
    for (object, drop) in [
        (format!("CREATE VIEW outside AS SELECT id FROM {OTHER}.kept;"), "VIEW"),
        (
            format!("CREATE TABLE outside (id INT, FOREIGN KEY (id) REFERENCES {OTHER}.kept (id));"),
            "TABLE",
        ),
    ] {
        let beside = Beside::new(&object);
        let error = beside.load(&beside.back_up(), false).unwrap_err();
        assert_eq!(code(&error), 1142, "{error}");
        beside.sql(&format!("DROP {drop} {SHOP}.outside;"));
    }
}

/// MariaDB writes the database into the default of a column that takes its value from a sequence.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_column_with_a_sequence_names_its_database_in_a_backup() {
    if Real::new().kind() != DatabaseKind::Mariadb {
        return;
    }
    let beside = Beside::new(
        "CREATE TABLE tickets (id INT PRIMARY KEY DEFAULT NEXTVAL(numbers), note TEXT);
         INSERT INTO tickets (note) VALUES ('first');",
    );
    let dump = beside.back_up();
    let named = format!("nextval(`{SHOP}`.`numbers`)");
    assert!(dump.contains(&named));
    let error = beside.load(&dump, false).unwrap_err();
    assert_eq!(code(&error), 1142, "{error}");

    // Without the name it is the sequence of the copy. But the backup locks each table while it fills it, and
    // the sequence is then not one of the locked ones. So this needs a second change, also by hand.
    let dump = dump.replace(&named, "nextval(`numbers`)");
    assert_eq!(code(&beside.load(&dump, false).unwrap_err()), 1100);
    beside
        .load(&dump.replace("LOCK TABLES `tickets` WRITE;", ""), false)
        .unwrap();
    beside.lock();
    assert_eq!(beside.that_name(&temporary(ID), SHOP), [""; 0]);
    let next = |database: &str| beside.sql(&format!("SELECT next_not_cached_value FROM `{database}`.numbers;"));
    let live = next(SHOP);
    beside
        .ask(APP, "INSERT INTO tickets (note) VALUES ('second');")
        .unwrap();
    assert_eq!(beside.ask(APP, "SELECT COUNT(DISTINCT id) FROM tickets;").unwrap(), "2");
    assert_eq!(next(SHOP), live);
}
