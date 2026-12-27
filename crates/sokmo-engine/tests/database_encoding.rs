//! Databases for sites on PostgreSQL servers with another encoding or locale. Each test starts servers of its own:
//! `SOKMO_TEST_PG_BIN=/usr/lib/postgresql/18/bin cargo test -p sokmo-engine --test database_encoding -- --ignored`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use sokmo_engine::database::{DATABASE, database_sql};

const PASSWORD: &str = "OnlyAnExample0123456789abcdefgh";

struct Cluster {
    folder: PathBuf,
    port: u16,
}

fn program(name: &str) -> Command {
    let bin = std::env::var("SOKMO_TEST_PG_BIN").expect("SOKMO_TEST_PG_BIN");
    let mut command = Command::new(format!("{bin}/{name}"));
    command.stdout(Stdio::null()).stderr(Stdio::null());
    command
}

impl Cluster {
    fn new(options: &[&str]) -> Self {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let port = free.unwrap().port();
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("encoding-{}-{port}", std::process::id()));
        let cluster = Self { folder, port };
        let mut made = program("initdb");
        made.args(["-A", "trust", "-U", "postgres", "-N"]).args(options);
        assert!(
            made.arg("-D").arg(&cluster.folder).status().unwrap().success(),
            "{options:?}"
        );
        let settings = format!("-p {port} -c listen_addresses=127.0.0.1 -c unix_socket_directories='' -c fsync=off");
        let mut started = program("pg_ctl");
        started
            .args(["start", "-w", "-o", &settings, "-D"])
            .arg(&cluster.folder);
        assert!(started.status().unwrap().success(), "{options:?}");
        cluster
    }

    fn sql(&self, database: &str, sql: &str) -> String {
        let mut child = program("psql")
            .args(["-XAtqw", "-v", "ON_ERROR_STOP=1", "-h", "127.0.0.1", "-U", "postgres"])
            .args(["-p", &self.port.to_string(), "-d", database])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn version(&self) -> u32 {
        self.sql("postgres", "SHOW server_version_num").parse::<u32>().unwrap() / 10_000
    }

    fn of(&self, database: &str) -> String {
        let sql = "SELECT pg_encoding_to_char(encoding), datlocprovider, datcollate, datctype FROM pg_database";
        self.sql("postgres", &format!("{sql} WHERE datname = '{database}'"))
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        let mut stopped = program("pg_ctl");
        let _ = stopped
            .args(["stop", "-w", "-m", "immediate", "-D"])
            .arg(&self.folder)
            .status();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_new_database_is_in_utf8_whatever_the_server_has() {
    let new = "UTF8|c|C.UTF-8|C.UTF-8";
    let mut servers: Vec<(&[&str], &str)> = vec![
        // What the package makes on a server with LANG=C.
        (&["--locale=C"], new),
        (&["--locale=C", "-E", "LATIN1"], new),
        // One that is in UTF-8 keeps its own order of letters.
        (&["--locale=C", "-E", "UTF8"], "UTF8|c|C|C"),
        (&["--locale=C.UTF-8"], new),
        (
            &["--locale=C.UTF-8", "--locale-provider=icu", "--icu-locale=en"],
            "UTF8|i|C.UTF-8|C.UTF-8",
        ),
    ];
    let version = Cluster::new(servers[0].0).version();
    if version >= 17 {
        servers.push((&["--locale=C", "--locale-provider=builtin", "-E", "SQL_ASCII"], new));
        servers.push((
            &["--locale=C.UTF-8", "--locale-provider=builtin"],
            "UTF8|b|C.UTF-8|C.UTF-8",
        ));
    }
    for (options, expected) in servers {
        let cluster = Cluster::new(options);
        cluster.sql("template1", "CREATE TABLE added (id int)");
        cluster.sql("postgres", "CREATE DATABASE older");
        let before = cluster.of("older");
        let sql = database_sql("shop", PASSWORD, "owner-1").unwrap();
        cluster.sql("postgres", &sql);
        assert_eq!(cluster.of("shop"), expected, "{version} {options:?}");
        // What a person added for every new database comes along, unless the encoding has to change.
        let added = cluster.sql("shop", "SELECT to_regclass('public.added') IS NOT NULL");
        assert_eq!(added == "t", before.starts_with("UTF8|"), "{version} {options:?}");
        let text =
            "CREATE TABLE names (name text); INSERT INTO names VALUES ('Zo\u{eb}'); SELECT length(name) FROM names";
        assert_eq!(
            cluster.sql("shop", &format!("SET client_encoding = 'UTF8'; {text}")),
            "3"
        );
        // Another setup, with the data of the app there.
        cluster.sql("postgres", &sql);
        assert_eq!(cluster.sql("shop", "SELECT count(*) FROM names"), "1");
        assert_eq!(cluster.of("older"), before);
        assert!(cluster.sql("shop", DATABASE).contains(r#""encoding" : "UTF8""#));
        let older = before.split('|').next().unwrap();
        let report = cluster.sql("older", DATABASE);
        assert!(report.contains(&format!(r#""encoding" : "{older}""#)), "{report}");
    }
}
