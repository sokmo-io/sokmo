//! Runs the queue report through psql, against the queue tables of each kind of Laravel.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use sokmo_engine::database::{DATABASE, QUEUE};
use sokmo_engine::failures::{self, Answer, Ask};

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

fn start(url: &str) -> Child {
    Command::new("psql")
        .args(["-XAtqw", "-v", "ON_ERROR_STOP=1", "-d", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("psql runs")
}

fn psql(url: &str, sql: &str) -> String {
    let mut child = start(url);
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

/// With Redis or Amazon SQS an app needs only the table of its failures.
#[test]
fn each_table_is_read_without_the_other() {
    for (name, tables, job) in [
        ("rust", RUST, "42"),
        ("php", PHP, "68ed8953-8ac5-4cd1-8df8-294d483a3d73"),
    ] {
        let failures = report(&format!("failures_{name}"), &format!("{tables}DROP TABLE jobs;"), QUEUE);
        assert_eq!(failures["state"], "ready", "{name}");
        assert_eq!(failures["missing_tables"], serde_json::json!(["jobs"]), "{name}");
        assert_eq!(failures["failed"][0]["job_id"], job, "{name}");
        assert_eq!(
            failures["queues"],
            serde_json::json!([{"queue":"mail","pending":0,"reserved":0,"failed":1,"oldest_seconds":null}]),
            "{name}"
        );
        let jobs = report(
            &format!("jobs_{name}"),
            &format!("{tables}DROP TABLE failed_jobs;"),
            QUEUE,
        );
        assert_eq!(jobs["state"], "ready", "{name}");
        assert_eq!(jobs["missing_tables"], serde_json::json!(["failed_jobs"]), "{name}");
        assert_eq!(jobs["queues"][0]["pending"], 1, "{name}");
        assert_eq!(
            (&jobs["failed"], &jobs["origins"]),
            (&serde_json::json!([]), &serde_json::json!([])),
            "{name}"
        );
    }
    // A job board has a table with this name too.
    let board = "CREATE TABLE jobs (id bigserial PRIMARY KEY, title text NOT NULL, created_at timestamptz);";
    assert_eq!(report("board", board, QUEUE)["state"], "missing");
    let both = format!("{}DROP TABLE jobs;{board}", PHP);
    let report = report("board_and_failures", &both, QUEUE);
    assert_eq!(report["missing_tables"], serde_json::json!(["jobs"]));
    assert_eq!(report["failed"][0]["name"], "SendReceipt");
}

/// A table with this name that lacks a column of Laravel's says nothing, and the jobs are still counted.
#[test]
fn a_table_that_only_looks_like_the_failures_does_not_hide_the_jobs() {
    for (name, column) in [
        ("error", "exception"),
        ("queue", "queue"),
        ("payload", "payload"),
        ("time", "failed_at"),
        ("id", "id"),
    ] {
        let report = report(
            &format!("half_{name}"),
            &format!("{PHP}ALTER TABLE failed_jobs ADD job_id bigint; ALTER TABLE failed_jobs DROP COLUMN {column};"),
            QUEUE,
        );
        assert_eq!(report["state"], "ready", "{name}");
        assert_eq!(report["missing_tables"], serde_json::json!(["failed_jobs"]), "{name}");
        assert_eq!(report["queues"][0]["pending"], 1, "{name}");
        assert_eq!(report["failed"], serde_json::json!([]), "{name}");
    }
}

/// The page lists the latest 50, and "Retry all" sends every one back to where it came from.
#[test]
fn it_tells_where_the_older_failures_go_back_to() {
    let more = "INSERT INTO failed_jobs (uuid, connection, queue, payload, exception, failed_at)
        SELECT 'new-' || n, 'sqs', 'mail', '{}', 'No route', now() FROM generate_series(1, 60) n;";
    let report = report("origins", &format!("{PHP}{more}"), QUEUE);
    assert_eq!(report["failed"].as_array().unwrap().len(), 50);
    assert!(
        report["failed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|job| job["connection"] == "sqs")
    );
    let mut origins = report["origins"].as_array().unwrap().clone();
    origins.sort_by_key(ToString::to_string);
    assert_eq!(
        origins,
        [
            serde_json::json!({"connection":"database","queue":"mail"}),
            serde_json::json!({"connection":"sqs","queue":"mail"}),
        ]
    );
}

fn failures(name: &str, tables: &str, ask: Ask) -> Answer {
    serde_json::from_value(report(name, tables, &failures::postgresql(ask))).unwrap()
}

/// Two texts that only differ in what Laravel puts behind them, and one that differs in itself.
#[test]
fn failures_come_together_by_reason_in_the_tables_of_each_laravel() {
    for (name, tables, id, error, more) in [
        ("rust", RUST, "job_id", "error", ""),
        ("php", PHP, "uuid", "exception", ", connection"),
        ("old_php", OLD_PHP, "", "exception", ", connection"),
    ] {
        let (ids, id) = if id.is_empty() {
            (String::new(), "")
        } else {
            (format!("{id}, "), "n + 1000, ")
        };
        let from = if more.is_empty() { "" } else { ", 'redis'" };
        let rows = format!(
            "SET TIME ZONE 'UTC';
            DELETE FROM failed_jobs;
            INSERT INTO failed_jobs (id, {ids}queue, payload, {error}, failed_at{more})
                SELECT n, {id}'mail', '{{\"displayName\":\"App\\\\Jobs\\\\Sync\",\"data\":\"' || n || '\"}}',
                    'Order ' || n || ' is gone' || E'\\nStack trace:\\n#' || n,
                    '2026-12-01 08:00:00'::timestamp + n * interval '1 second'{from} FROM generate_series(10, 19) n;
            INSERT INTO failed_jobs (id, {ids}queue, payload, {error}, failed_at{more})
                SELECT n, {id}'mail', '{{\"job\":\"sync\"}}', 'HTTP ' || (CASE n WHEN 20 THEN 404 ELSE 500 END),
                    '2026-12-02 08:00:00'{from} FROM generate_series(20, 21) n;"
        );
        let tables = format!("{tables}{rows}");
        let answer = failures(&format!("reasons_{name}"), &tables, Ask::Together {});
        assert!(answer.ready, "{name}");
        let reasons = failures::by_reason(answer.rows);
        assert_eq!(reasons.len(), 3, "{name}: {reasons:?}");
        let most = &reasons[0].failures;
        assert_eq!((most.times, most.oldest, most.newest), (10, 10, 19), "{name}");
        assert_eq!(
            (most.head.as_str(), most.name.as_str()),
            ("Order 19 is gone", "App\\\\Jobs\\\\Sync"),
            "{name}"
        );
        assert_eq!(
            (most.first.as_str(), most.last.as_str()),
            ("2026-12-01T08:00:10+00:00", "2026-12-01T08:00:19+00:00"),
            "{name}"
        );
        assert_eq!(
            most.connection.as_deref(),
            (!more.is_empty()).then_some("redis"),
            "{name}"
        );

        // Exactly the jobs of this reason, although others stand between the two numbers.
        let ask = Ask::Each { oldest: 12, newest: 20 };
        let each = failures(&format!("each_{name}"), &tables, ask).rows;
        let (own, others): (Vec<_>, Vec<_>) = each.iter().partition(|row| failures::key(row) == reasons[0].key);
        assert_eq!((own.len(), others.len()), (8, 1), "{name}");
        assert!(
            own.iter().all(|row| row.times == 1 && row.oldest == row.newest),
            "{name}"
        );
        let first = if id.is_empty() { 12 } else { 1012 };
        assert_eq!(own[0].job_id, Some(first.to_string()), "{name}");

        let error = failures(&format!("error_{name}"), &tables, Ask::Error { id: 15 }).error;
        assert_eq!(error.as_deref(), Some("Order 15 is gone\nStack trace:\n#15"), "{name}");
        assert_eq!(
            failures(&format!("gone_{name}"), &tables, Ask::Error { id: 7 }).error,
            None,
            "{name}"
        );
    }
    let half = format!("{PHP}ALTER TABLE failed_jobs DROP COLUMN exception;");
    for (name, tables) in [("none", ""), ("half", half.as_str())] {
        assert!(
            !failures(&format!("reasons_{name}"), tables, Ask::Together {}).ready,
            "{name}"
        );
    }
}

/// The name stands in JSON that another program can write with spaces. Without a name two jobs are never one.
#[test]
fn two_jobs_never_become_one_because_of_how_their_json_is_written() {
    let more = r#"INSERT INTO failed_jobs (id, connection, queue, payload, exception)
        SELECT row_number() OVER (), 'redis', 'mail', payload, 'Connection refused' FROM unnest(ARRAY[
            '{"job": "SendInvoice"}', '{"job": "SendInvoice"}', '{"job": "SyncStock"}', '{"job" : "One"}', '{"job" : "Two"}',
            '{"displayName":"Say \"hi\""}', '{"displayName":"Say \"bye\""}',
            '{"data":{"id":1},"job":"Late"}', '{"data":{"id":1},"job":"Later"}']) payload;"#;
    let tables = format!("{PHP}DELETE FROM failed_jobs;{more}");
    let reasons = failures::by_reason(failures("spaces", &tables, Ask::Together {}).rows);
    let times: Vec<_> = reasons.iter().map(|reason| reason.failures.times).collect();
    assert_eq!(times, [2, 1, 1, 1, 1, 1, 1, 1], "{reasons:?}");
    assert_eq!(reasons[0].failures.name, "SendInvoice");
}

/// PHP puts the error that came of the first one behind its calls. That one can be the reason.
#[test]
fn an_error_that_led_to_another_one_counts_with_it() {
    let more = "INSERT INTO failed_jobs (connection, queue, payload, exception)
        SELECT 'redis', 'mail', '{}', E'Reset\nStack trace:\n#0 {main}' || next FROM unnest(ARRAY['', '',
            E'\n\nNext PaymentDeclined: Card declined\nStack trace:\n#0 {main}',
            E'\n\nNext PaymentDeclined: Card declined\nStack trace:\n#0 {main}',
            E'\n\nNext PaymentPending: Settlement unknown\nStack trace:\n#0 {main}']) next;";
    let tables = format!("{PHP}DELETE FROM failed_jobs;{more}");
    let reasons = failures::by_reason(failures("next", &tables, Ask::Together {}).rows);
    let times: Vec<_> = reasons.iter().map(|reason| reason.failures.times).collect();
    assert_eq!(times, [2, 2, 1], "{reasons:?}");
    assert!(reasons.iter().all(|reason| reason.failures.head == "Reset"));
}

/// Only the end of two long texts differs. The database compares the whole of both.
#[test]
fn long_errors_that_differ_at_their_end_stay_apart() {
    let more = "INSERT INTO failed_jobs (connection, queue, payload, exception)
        SELECT 'redis', 'mail', '{}', repeat('é', 3000) || n FROM unnest(ARRAY['a', 'a', 'b']) n;";
    let answer = failures(
        "long",
        &format!("{PHP}DELETE FROM failed_jobs;{more}"),
        Ask::Together {},
    );
    let mut times: Vec<_> = failures::by_reason(answer.rows)
        .iter()
        .map(|reason| reason.failures.times)
        .collect();
    times.sort_unstable();
    assert_eq!(times, [1, 2]);
}

/// The panel reads 1 MB of an answer. Thousands of long texts that all differ have more.
#[test]
fn an_answer_has_only_as_many_rows_as_the_panel_reads() {
    let more = "INSERT INTO failed_jobs (id, connection, queue, payload, exception)
        SELECT n, 'redis', 'mail', '{}', 'Order ' || n || repeat(' é', 400) FROM generate_series(100, 6000) n;";
    let tables = format!("{PHP}DELETE FROM failed_jobs;{more}");
    let answer = failures("room", &tables, Ask::Together {});
    assert!(answer.more && serde_json::to_string(&answer).unwrap().len() < 1_000_000);
    assert!(answer.rows.len() > 300 && answer.rows[0].newest == 6000);
    let ask = Ask::Each {
        oldest: 200,
        newest: 6000,
    };
    let answer = failures("room_each", &tables, ask);
    assert!(answer.more && answer.rows.iter().zip(200..).all(|(row, id)| row.newest == id));
    let ask = Ask::Each {
        oldest: 200,
        newest: 210,
    };
    let answer = failures("room_few", &tables, ask);
    assert_eq!((answer.rows.len(), answer.more), (11, false));
}

/// A migration can hold a table for minutes, and the command of the panel ends long before.
#[test]
fn neither_question_waits_long_for_a_locked_table() {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL is set");
    let (server, _) = url.rsplit_once('/').unwrap();
    let database = format!("sokmo_queue_locked_{}", std::process::id());
    psql(&url, &format!("CREATE DATABASE {database}"));
    let own = format!("{server}/{database}");
    let results = std::panic::catch_unwind(|| {
        psql(&own, RUST);
        let mut holder = start(&own);
        let mut input = holder.stdin.take().unwrap();
        input
            .write_all(b"BEGIN; LOCK TABLE jobs IN ACCESS EXCLUSIVE MODE; SELECT 'held';\n")
            .unwrap();
        let mut line = String::new();
        BufReader::new(holder.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "held");
        let results = [QUEUE, DATABASE].map(|sql| {
            let began = Instant::now();
            let mut asked = start(&own);
            asked.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
            while asked.try_wait().unwrap().is_none() && began.elapsed() < Duration::from_secs(15) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let late = asked.try_wait().unwrap().is_none();
            asked.kill().unwrap();
            let output = asked.wait_with_output().unwrap();
            (late, String::from_utf8_lossy(&output.stderr).into_owned())
        });
        drop(input);
        holder.wait().unwrap();
        results
    });
    psql(&url, &format!("DROP DATABASE {database} WITH (FORCE)"));
    for (late, error) in results.unwrap() {
        assert!(!late && error.contains("due to lock timeout"), "{late} {error}");
    }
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
