//! Runs the queue report through psql, against the queue tables of each kind of Laravel.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};

use sokmo_engine::database::QUEUE;

const RUST: &str = "
CREATE TABLE jobs (id bigserial PRIMARY KEY, queue text NOT NULL, payload text NOT NULL, attempts int NOT NULL,
    reserved_at timestamptz, available_at timestamptz NOT NULL, created_at timestamptz NOT NULL);
CREATE TABLE failed_jobs (id bigserial PRIMARY KEY, job_id bigint NOT NULL, queue text NOT NULL,
    payload text NOT NULL, error text NOT NULL, failed_at timestamptz NOT NULL);
INSERT INTO jobs (queue, payload, attempts, available_at, created_at)
    VALUES ('mail', '{}', 0, now(), now() - interval '90 seconds');
INSERT INTO failed_jobs (job_id, queue, payload, error, failed_at)
    VALUES (42, 'mail', '{\"job\":\"SendReceipt\"}', 'No route to the mail server', '2026-12-01 08:00:00+00');
";

const PHP: &str = "
CREATE TABLE jobs (id bigserial PRIMARY KEY, queue varchar(255) NOT NULL, payload text NOT NULL,
    attempts smallint NOT NULL, reserved_at integer, available_at integer NOT NULL, created_at integer NOT NULL);
CREATE TABLE failed_jobs (id bigserial PRIMARY KEY, uuid varchar(255) UNIQUE, connection text NOT NULL,
    queue text NOT NULL, payload text NOT NULL, exception text NOT NULL,
    failed_at timestamp(0) NOT NULL DEFAULT CURRENT_TIMESTAMP);
INSERT INTO jobs (queue, payload, attempts, available_at, created_at)
    VALUES ('mail', '{}', 0, 0, extract(epoch FROM now())::int - 90);
INSERT INTO failed_jobs (uuid, connection, queue, payload, exception, failed_at)
    VALUES ('68ed8953-8ac5-4cd1-8df8-294d483a3d73', 'database', 'mail', '{\"displayName\":\"SendReceipt\"}',
        'No route to the mail server', '2026-12-01 08:00:00');
";

/// Laravel had no `uuid` on failed jobs before version 8.
const OLD_PHP: &str = "
CREATE TABLE jobs (id bigserial PRIMARY KEY, queue text NOT NULL, payload text NOT NULL, attempts smallint NOT NULL,
    reserved_at integer, available_at integer NOT NULL, created_at integer NOT NULL);
CREATE TABLE failed_jobs (id bigserial PRIMARY KEY, connection text NOT NULL, queue text NOT NULL,
    payload text NOT NULL, exception text NOT NULL, failed_at timestamp(0) NOT NULL);
INSERT INTO jobs (queue, payload, attempts, available_at, created_at)
    VALUES ('mail', '{}', 0, 0, extract(epoch FROM now())::int - 90);
INSERT INTO failed_jobs (id, connection, queue, payload, exception, failed_at)
    VALUES (7, 'database', 'mail', '{\"displayName\":\"SendReceipt\"}', 'No route to the mail server',
        '2026-12-01 08:00:00');
";

fn psql(url: &str, sql: &str) -> String {
    let mut child = Command::new("psql")
        .args(["-XAtqw", "-v", "ON_ERROR_STOP=1", "-d", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("psql runs");
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

/// The report over a database of its own with these tables.
fn report(name: &str, tables: &str, queue: &str) -> serde_json::Value {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL is set");
    let (server, _) = url.rsplit_once('/').unwrap();
    let database = format!("sokmo_queue_{name}_{}", std::process::id());
    psql(&url, &format!("CREATE DATABASE {database}"));
    let own = format!("{server}/{database}");
    let text = std::panic::catch_unwind(|| {
        psql(&own, tables);
        psql(&own, queue)
    });
    psql(&url, &format!("DROP DATABASE {database}"));
    serde_json::from_str(&text.unwrap().replace('\n', "")).unwrap()
}

#[test]
fn it_reads_the_queue_tables_of_each_laravel() {
    for (name, tables, job) in [
        ("rust", RUST, "42"),
        ("php", PHP, "68ed8953-8ac5-4cd1-8df8-294d483a3d73"),
        ("old_php", OLD_PHP, "7"),
    ] {
        let report = report(name, tables, QUEUE);
        assert_eq!(report["state"], "ready", "{name}");
        let queue = &report["queues"][0];
        assert_eq!((&queue["pending"], &queue["failed"]), (&1.into(), &1.into()), "{name}");
        assert!(
            (90..150).contains(&queue["oldest_seconds"].as_i64().unwrap()),
            "{name}: {queue}"
        );
        let failed = &report["failed"][0];
        assert_eq!(failed["job_id"], job, "{name}");
        assert_eq!(failed["name"], "SendReceipt", "{name}");
        assert_eq!(failed["error"], "No route to the mail server", "{name}");
        assert_eq!(failed["failed_at"], "2026-12-01T08:00:00+00:00", "{name}");
    }
}

#[test]
fn an_app_without_the_tables_is_told_so() {
    assert_eq!(report("missing", "", QUEUE)["state"], "missing");
}

/// It cannot check JSON, so it finds the names in the text. A newer one can run that way too.
#[test]
fn postgresql_15_reads_the_same_names() {
    let payloads = [
        (
            r#"{"uuid":"1","displayName":"App\\Jobs\\SendReceipt","job":"Handler@call"}"#,
            r"App\Jobs\SendReceipt",
        ),
        (
            r#"{ "job" : "send_receipt", "data": "{\"displayName\":\"Inner\"}" }"#,
            "send_receipt",
        ),
        (r#"{"displayName":null,"job":"SendReceipt"}"#, "SendReceipt"),
        ("not json", "Unknown job"),
        (r#"{"displayName":"cut off"#, "Unknown job"),
        ("", "Unknown job"),
    ];
    let mut tables = PHP.to_owned();
    tables += "DELETE FROM failed_jobs;";
    for (id, (payload, _)) in payloads.iter().enumerate() {
        tables += &format!(
            "INSERT INTO failed_jobs (id, uuid, connection, queue, payload, exception, failed_at)
             VALUES ({id}, '{id}', 'database', 'mail', '{payload}', 'No', '2026-12-01 08:00:0{id}');"
        );
    }
    let old = QUEUE.replace(">= 160000", ">= 990000");
    assert_ne!(old, QUEUE);
    for (name, sql) in [("json", QUEUE), ("text", &old)] {
        let report = report(name, &tables, sql);
        let names: Vec<_> = report["failed"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .map(|job| &job["name"])
            .collect();
        assert_eq!(names, payloads.map(|(_, name)| name), "{name}");
    }
}
