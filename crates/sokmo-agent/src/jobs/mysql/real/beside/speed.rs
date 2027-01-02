//! How long the load and the switch take, and what the server needs for them. The figures are printed and never
//! checked: they say something about one machine only.

use std::time::Instant;

use super::*;

/// The same number of rows each time, so that only the number of tables differs.
const ROWS: usize = 80_000;

/// Tables with a key, a trigger each, and an event for every tenth.
fn many(tables: usize) -> String {
    let rows = ROWS / tables;
    let mut sql = String::from(
        "CREATE TABLE seed (i INT PRIMARY KEY);
         INSERT INTO seed WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 900)
             SELECT a.i + 900 * (b.i - 1) FROM n AS a JOIN n AS b WHERE b.i <= 10;",
    );
    for n in 0..tables {
        sql += &format!(
            "CREATE TABLE t{n} (id INT PRIMARY KEY, name VARCHAR(80) NOT NULL, body VARCHAR(400), KEY (name));
             INSERT INTO t{n} SELECT i, CONCAT('name ', i), REPEAT(SHA2(i, 256), 4) FROM seed WHERE i <= {rows};
             CREATE TRIGGER g{n} BEFORE INSERT ON t{n} FOR EACH ROW SET NEW.name = TRIM(NEW.name);\n"
        );
        if n % 10 == 0 {
            sql += &format!("CREATE EVENT e{n} ON SCHEDULE EVERY 1 DAY STARTS '2036-01-01' DO DELETE FROM t{n};\n");
        }
    }
    sql
}

impl Beside {
    /// The most memory that the server had since the last question, in MiB.
    fn peak(&self) -> u64 {
        let process = PathBuf::from("/proc").join(self.pid().unwrap());
        let status = fs::read_to_string(process.join("status")).unwrap();
        let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:")).unwrap();
        fs::write(process.join("clear_refs"), "5").unwrap();
        line.trim().trim_end_matches(" kB").parse::<u64>().unwrap() / 1024
    }

    /// All that the server does for a switch: the app is out, its events and its rights move, it is in again.
    fn switch(&self, old: &str, new: &str, events: &[String]) {
        let turn = |database: &str, state: &str| -> String {
            let definer = self.sql(&format!(
                "SELECT DISTINCT definer FROM information_schema.events WHERE event_schema = '{database}';"
            ));
            let (user, host) = definer.rsplit_once('@').unwrap();
            let one = |name: &String| format!("ALTER DEFINER = '{user}'@'{host}' EVENT `{database}`.{name} {state};\n");
            events.iter().map(one).collect()
        };
        let app = format!("'{APP}'@'localhost'");
        self.sql(&format!("ALTER USER {app} ACCOUNT LOCK;"));
        self.disconnect(APP);
        self.sql(&format!(
            "{}REVOKE ALL ON {} FROM {app};\nGRANT ALL ON {} TO {app};\n{}ALTER USER {app} ACCOUNT UNLOCK;",
            turn(old, "DISABLE"),
            all_tables(old),
            all_tables(new),
            turn(new, "ENABLE")
        ));
    }
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn the_time_and_the_memory_of_10_and_of_400_tables() {
    for tables in [10, 400] {
        let beside = Beside::new(&many(tables));
        let dump = beside.back_up();
        let dump = dump.replace(
            " ON COMPLETION NOT PRESERVE ENABLE ",
            " ON COMPLETION NOT PRESERVE DISABLE ",
        );
        let copy = temporary(ID);
        beside.peak();
        let before = beside.peak();
        let start = Instant::now();
        beside.load(&dump, true).unwrap();
        let (loaded, during) = (start.elapsed(), beside.peak());
        beside.lock();
        beside.sql(&format!(
            "REVOKE ALL ON {} FROM '{APP}'@'localhost';",
            all_tables(&copy)
        ));

        let events: Vec<_> = (0..tables).step_by(10).map(|n| format!("e{n}")).collect();
        let start = Instant::now();
        beside.switch(SHOP, &copy, &events);
        let there = start.elapsed();
        assert_eq!(
            beside.ask(APP, "SELECT COUNT(*) FROM t0;").unwrap(),
            (ROWS / tables).to_string()
        );
        assert!(beside.client(APP, SHOP).output().is_ok_and(|out| !out.status.success()));
        let start = Instant::now();
        beside.switch(&copy, SHOP, &events);
        println!(
            "{} {tables} tables, {} events, {} MiB of SQL: load {loaded:.1?}, memory {before} to {during} MiB, switch \
             {there:.0?}, back {:.0?}",
            beside.0.version(),
            events.len(),
            dump.len() >> 20,
            start.elapsed()
        );
    }
}
