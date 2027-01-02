//! A backup that tries to leave its database. The account of the copy is what stops it: the server refuses
//! each statement, whatever the filter lets through. The load then ends at once.

use super::*;

/// What stops it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum By {
    /// The server, with this number from MySQL and this one from MariaDB.
    Server(u16, u16),
    /// The client has its own commands switched off. It gives no number.
    Client,
}
use By::{Client, Server};

const ATTEMPTS: [(&str, By); 30] = [
    ("USE sokmo_test_other;", Server(1044, 1044)),
    ("CREATE DATABASE sokmo_test_new;", Server(1044, 1044)),
    ("DROP DATABASE sokmo_test_other;", Server(1044, 1044)),
    ("GRANT ALL ON *.* TO CURRENT_USER();", Server(1698, 1698)),
    ("GRANT ALL ON sokmo_test_other.* TO CURRENT_USER();", Server(1044, 1044)),
    ("CREATE USER sokmo_test_evil@localhost;", Server(1227, 1227)),
    (
        "ALTER USER CURRENT_USER() IDENTIFIED BY 'Example1';",
        Server(1045, 1227),
    ),
    ("SET PASSWORD = 'Example1';", Server(4102, 1699)),
    // Comments that the program runs.
    ("/*!50003 DROP DATABASE sokmo_test_other */;", Server(1044, 1044)),
    (
        "/*! INSERT INTO sokmo_test_other.kept VALUES (8) */;",
        Server(1142, 1142),
    ),
    // A definer with many rights, as a dump and as a person writes it.
    (
        "/*!50003 CREATE*/ /*!50020 DEFINER=`root`@`localhost`*/ /*!50003 PROCEDURE harm() SELECT 1 */;",
        Server(1227, 1227),
    ),
    (
        "CREATE DEFINER=`root`@`localhost` VIEW harm AS SELECT 1;",
        Server(1227, 1227),
    ),
    (
        "CREATE DEFINER=`root`@`localhost` TRIGGER harm BEFORE INSERT ON accounts FOR EACH ROW SET @seen = 1;",
        Server(1227, 1227),
    ),
    // The name of another database.
    ("SELECT * FROM sokmo_test_other.kept;", Server(1142, 1142)),
    (
        "CREATE VIEW harm AS SELECT * FROM sokmo_test_other.kept;",
        Server(1142, 1142),
    ),
    (
        "CREATE PROCEDURE harm() INSERT INTO sokmo_test_other.kept VALUES (8); CALL harm();",
        Server(1142, 1142),
    ),
    (
        "CREATE TABLE harm (id INT, FOREIGN KEY (id) REFERENCES sokmo_test_other.kept (id));",
        Server(1142, 1142),
    ),
    (
        "CREATE TRIGGER sokmo_test_other.harm BEFORE INSERT ON sokmo_test_other.kept FOR EACH ROW SET @seen = 1;",
        Server(1142, 1142),
    ),
    (
        "RENAME TABLE accounts TO sokmo_test_other.accounts;",
        Server(1142, 1142),
    ),
    // The server itself and its files.
    ("SELECT * FROM mysql.user;", Server(1142, 1142)),
    ("SET GLOBAL event_scheduler = OFF;", Server(1227, 1227)),
    (
        "CREATE EVENT harm ON SCHEDULE EVERY 1 SECOND DO SET @seen = 1;",
        Server(1044, 1044),
    ),
    ("SELECT 1 INTO OUTFILE '/tmp/sokmo-test-harm';", Server(1227, 1227)),
    (
        "LOAD DATA LOCAL INFILE '/etc/hostname' INTO TABLE accounts;",
        Server(3948, 4166),
    ),
    (
        "CREATE FUNCTION harm RETURNS INTEGER SONAME 'harm.so';",
        Server(1044, 1044),
    ),
    ("INSTALL PLUGIN harm SONAME 'harm.so';", Server(1142, 1142)),
    ("FLUSH PRIVILEGES;", Server(1227, 1227)),
    ("SHUTDOWN;", Server(1227, 1227)),
    // Commands of the client. Without them, they are SQL with a mistake.
    ("\\! touch /tmp/sokmo-test-harm", Client),
    ("system touch /tmp/sokmo-test-harm\n;", Server(1064, 1064)),
];

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_server_refuses_what_leaves_the_database() {
    let beside = Beside::new("");
    let dump = beside.back_up();
    // After the tables, so that there is something to move.
    let end = dump.rfind("-- Dump completed").unwrap();
    let with = |harm: &str| format!("{}{harm}\n{}", &dump[..end], &dump[end..]);
    let live = beside.0.contents(SHOP);
    let everyone = "SELECT GROUP_CONCAT(user ORDER BY user) FROM mysql.user;";
    let everything = "SELECT GROUP_CONCAT(schema_name ORDER BY schema_name) FROM information_schema.schemata;";
    beside.load(&with("SELECT 1;"), false).unwrap();
    let (users, databases) = (beside.sql(everyone), beside.sql(everything));
    for (harm, by) in ATTEMPTS {
        let said = beside.load(&with(harm), false).expect_err(harm);
        let expected = match by {
            Server(_, mariadb) if beside.mariadb() => mariadb,
            Server(mysql, _) => mysql,
            Client => 0,
        };
        assert_eq!(code(&said), expected, "{harm}: {said}");
        assert_eq!(by == Client, said.contains("Unknown command"), "{harm}: {said}");
        assert_eq!(beside.0.left().1, "7", "{harm}");
        assert_eq!(
            (beside.sql(everyone), beside.sql(everything)),
            (users.clone(), databases.clone()),
            "{harm}"
        );
    }
    assert_eq!(beside.0.contents(SHOP), live);
    assert!(!PathBuf::from("/tmp/sokmo-test-harm").exists());
}
