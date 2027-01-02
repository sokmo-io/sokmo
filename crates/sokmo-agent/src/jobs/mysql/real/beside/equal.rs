//! Whether the copy is equal to the source. Two things are compared. A second backup, of the copy, has to
//! be the same text: that is every definition and every row as the program writes them. And the server adds up
//! the bytes of each row itself, because a text cannot show what it lost on its way.

use sha2::{Digest, Sha256};

use super::*;

const HARD: &str = include_str!("equal.sql");
/// Of the job that makes the second backup.
const SECOND: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ad";

impl Beside {
    /// A backup of the copy, as the next night makes it.
    fn back_up_copy(&self) -> String {
        let site = DatabaseIdentity {
            name: temporary(ID),
            owner: "owner-1".into(),
            kind: self.0.site.kind,
        };
        let mysql = Mysql {
            id: SECOND,
            database: &site,
            ..self.0.mysql()
        };
        mysql.prepare().unwrap();
        let mut packed = Vec::new();
        assert_eq!(
            dump_script(mysql.dump().unwrap(), &mut packed, |_| Ok(())).unwrap(),
            None
        );
        clean(&self.0.host, site.kind).unwrap();
        text(&packed)
    }

    /// For each table its rows and a sum of them, made from the bytes of each row in the order of the sums. So
    /// it needs no key, and a row that is there twice counts twice.
    fn sums(&self, database: &str) -> Vec<(String, usize, String)> {
        let questions = self.sql(&format!(
            "SET SESSION group_concat_max_len = 1000000;
             SELECT CONCAT(HEX(table_name), '\t', GROUP_CONCAT('COALESCE(', CASE
                 WHEN data_type IN ('float', 'double') THEN CONCAT(c, ' + 0e0')
                 WHEN data_type IN ('tinyint', 'smallint', 'mediumint', 'int', 'bigint', 'decimal', 'date',
                     'time', 'datetime', 'timestamp', 'year') THEN c
                 ELSE CONCAT('SHA2(', c, ', 256)') END, ', ''NULL'')' ORDER BY ordinal_position))
             FROM (SELECT *, CONCAT('`', REPLACE(column_name, '`', '``'), '`') AS c FROM information_schema.columns) AS a
             JOIN information_schema.tables AS b USING (table_schema, table_name)
             WHERE table_schema = '{database}' AND b.table_type <> 'VIEW' GROUP BY table_name ORDER BY table_name;"
        ));
        let sum = |line: &str| {
            let (table, columns) = line.split_once('\t').or_else(|| line.split_once("\\t")).unwrap();
            let name = self.sql(&format!("SELECT REPLACE(UNHEX('{table}'), '`', '``');"));
            let name = name.replace("\\n", "\n").replace("\\\\", "\\");
            let rows = self.sql(&format!(
                "SELECT SHA2(CONCAT_WS(',', {columns}), 256) FROM `{database}`.`{name}` ORDER BY 1;"
            ));
            let sum = Sha256::digest(&rows).iter().map(|byte| format!("{byte:02x}")).collect();
            (name, rows.lines().count(), sum)
        };
        questions.lines().map(sum).collect()
    }
}

/// Without the events, which are not in the copy here, and the lines that name the server and the time.
fn same_part(dump: &str) -> Vec<&str> {
    let (before, events) = dump.split_once("-- Dumping events").unwrap();
    let (_, after) = events.split_once("-- Dumping routines").unwrap();
    let lines = before.lines().chain(after.lines().skip(1));
    lines.filter(|line| !line.starts_with("-- ")).collect()
}

/// The lines that stand in one of the two backups and not in the same place of the other.
fn differences<'a>(source: &'a str, copy: &'a str) -> Vec<(&'a str, &'a str)> {
    let (source, copy) = (same_part(source), same_part(copy));
    assert_eq!(source.len(), copy.len());
    source
        .into_iter()
        .zip(copy)
        .filter(|(source, copy)| source != copy)
        .collect()
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_copy_is_equal_to_the_source() {
    let beside = Beside::new(HARD);
    let dump = beside.back_up();
    beside.load_and_lock(&dump);
    let sums = beside.sums(SHOP);
    assert!(
        sums.len() >= 14 && sums.iter().all(|(_, rows, _)| *rows > 0),
        "{sums:?}"
    );
    assert_eq!(beside.sums(&temporary(ID)), sums);

    assert_eq!(differences(&dump, &beside.back_up_copy()), []);

    // A sum sees one row that changed, and one that is there once more.
    for change in [
        "UPDATE accounts SET name = CONCAT(name, ' ') WHERE id = 1;",
        "INSERT INTO without_key SELECT * FROM without_key LIMIT 1;",
    ] {
        let before = beside.sums(&temporary(ID));
        beside.ask("root", change).unwrap();
        assert_ne!(beside.sums(&temporary(ID)), before, "{change}");
    }
    // The keys of other tables work in the copy, and point into it.
    let orphan = "INSERT INTO orders (account_id, at) VALUES (-1, NOW());";
    assert_eq!(code(&beside.ask(APP, orphan).unwrap_err()), 1452);
}

/// The client of MariaDB takes comments out of what it sends, also out of the body of a routine.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_comment_in_a_routine_needs_an_option_of_the_client() {
    let beside = Beside::new("");
    run(
        beside.client("root", SHOP),
        "CREATE PROCEDURE noted() SELECT /* why */ 1;",
    )
    .unwrap();
    let dump = beside.back_up();
    beside.load_and_lock(&dump);
    let lost = [("SELECT /* why */ 1", "SELECT  1")];
    let expected = if beside.mariadb() { &lost[..] } else { &[] };
    assert_eq!(differences(&dump, &beside.back_up_copy()), expected);

    beside.load_with(&dump, false, &["--comments"]).unwrap();
    beside.lock();
    assert_eq!(differences(&dump, &beside.back_up_copy()), []);
}

/// A backup has every value as text in UTF-8. A FLOAT gets six digits there, and the backslash of Shift JIS
/// becomes the wide one. So both are lost in the backup, and no restore can bring them back.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_backup_itself_loses_digits_of_a_float_and_a_sign_of_shift_jis() {
    let beside = Beside::new(
        "CREATE TABLE floats (f FLOAT);
         INSERT INTO floats VALUES (16777216), (0.5);
         CREATE TABLE signs (s VARCHAR(9) CHARACTER SET sjis);
         INSERT INTO signs VALUES (_sjis x'5C');",
    );
    let dump = beside.back_up();
    beside.load_and_lock(&dump);
    let copy = temporary(ID);
    let floats = |of: &str| beside.sql(&format!("SELECT GROUP_CONCAT(f + 0e0 ORDER BY f) FROM `{of}`.floats;"));
    let signs = |of: &str| beside.sql(&format!("SELECT HEX(s) FROM `{of}`.signs;"));
    assert_eq!(
        (floats(SHOP), floats(&copy)),
        ("0.5,16777216".into(), "0.5,16777200".into())
    );
    assert_eq!((signs(SHOP), signs(&copy)), ("5C".into(), "815F".into()));

    // Only the sums show it. The second backup is the same text.
    let (source, copy) = (beside.sums(SHOP), beside.sums(&copy));
    let differ: Vec<_> = source.iter().filter(|table| !copy.contains(table)).collect();
    assert_eq!(
        differ.iter().map(|(name, ..)| name).collect::<Vec<_>>(),
        ["floats", "signs"]
    );
    assert_eq!(differences(&dump, &beside.back_up_copy()), []);
}

/// In a backup a byte can take two, so a row that the server took can be too large to come back.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_large_row_needs_a_higher_limit_to_come_back() {
    let beside = Beside::new("CREATE TABLE files (id INT PRIMARY KEY, body LONGBLOB);");
    let limit: u64 = beside.sql("SELECT @@GLOBAL.max_allowed_packet;").parse().unwrap();
    let size = limit / 4 * 3;
    beside.sql(&format!("INSERT INTO {SHOP}.files VALUES (1, REPEAT('\\0', {size}));"));
    let dump = beside.back_up();
    let error = beside.load(&dump, false).unwrap_err();
    println!("a row of {size} bytes with a limit of {limit}: {}", code(&error));
    assert!([1153, 2006, 2013].contains(&code(&error)), "{error}");

    beside.sql("SET GLOBAL max_allowed_packet = 1073741824;");
    let loaded = beside.load(&dump, false);
    let sums = loaded.is_ok().then(|| (beside.sums(&temporary(ID)), beside.sums(SHOP)));
    beside.sql(&format!("SET GLOBAL max_allowed_packet = {limit};"));
    loaded.unwrap();
    let (copy, source) = sums.unwrap();
    assert_eq!(copy, source);
}
