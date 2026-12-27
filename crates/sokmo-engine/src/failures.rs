//! The failed jobs of a site by reason.
//!
//! The database only puts equal texts together, which is cheap in each of them. What is one reason is decided here,
//! once for all databases: [`reason`] takes out what differs from job to job, such as the number of an order. It
//! leaves everything that could tell two errors apart, because two rows for one reason do less harm than one row
//! for two.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Answers [`Ask`]. Older agents know only the latest 50 failures.
pub const FAILURES_AGENT: (u64, u64, u64) = (0, 17, 0);
/// A report looks at so many of the newest failures. More would be megabytes for each look at the page.
pub const LOOK_BACK: usize = 5_000;
/// The panel reads 1 MB of an answer, and nothing of a longer one. The rows of these failures alone can have more.
const ROOM: usize = 800_000;
/// So much of an error is compared as text. Of a longer one the sum of the whole counts too.
///
/// PostgreSQL counts bytes and not letters in a database in `SQL_ASCII`. A text with other letters than those of ASCII
/// is shorter there, and one of its letters can come broken.
const HEAD: usize = 1000;
/// Before the list of calls in an error of PHP, which has another order for each way into the same mistake.
const CALLS: &str = "Stack trace:";

/// Before an error of PHP that came of the one above it. That one can be the reason, so the sum of the whole counts.
const NEXT: &str = "Next ";

/// What to read about the failed jobs. The numbers are those of the column `id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    /// One row for all failures with the same text.
    Together {},
    /// One row for each failure from `oldest` to `newest`.
    Each {
        /// The first number.
        oldest: u64,
        /// The last number.
        newest: u64,
    },
    /// The error of one failure.
    Error {
        /// Its number.
        id: u64,
    },
}

/// The answer to [`Ask`].
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// Whether the database has such a table. Its numbers must be numbers.
    pub ready: bool,
    /// The failures, for [`Ask::Together`] and [`Ask::Each`].
    #[serde(default)]
    pub rows: Vec<Failures>,
    /// There were more rows than an answer holds. Of [`Ask::Each`] the next ones begin after the last row.
    #[serde(default)]
    pub more: bool,
    /// The error, for [`Ask::Error`], unless the job is gone.
    #[serde(default)]
    pub error: Option<String>,
}

/// Failures with the same text, of the same job, queue and connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failures {
    /// What `queue:retry` takes, for [`Ask::Each`].
    #[serde(default)]
    pub job_id: Option<String>,
    /// The start of the error.
    pub head: String,
    /// A sum of what `head` and `name` do not show: of the whole error when it is longer or led to another one, and of
    /// the job when it has no plain name. Otherwise empty.
    pub rest: String,
    /// The job, as it stands in JSON.
    pub name: String,
    /// The queue.
    pub queue: String,
    /// The connection.
    pub connection: Option<String>,
    /// How many.
    pub times: u64,
    /// When the first one failed.
    pub first: String,
    /// When the last one failed.
    pub last: String,
    /// The lowest number.
    pub oldest: u64,
    /// The highest number.
    pub newest: u64,
}

/// Failures for one reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    /// The same for the same reason, job, queue and connection, in every answer.
    pub key: String,
    /// The newest of them. `times`, `first`, `last`, `oldest` and `newest` are those of all.
    pub failures: Failures,
}

/// The question for PostgreSQL, for `psql`.
pub fn postgresql(ask: Ask) -> String {
    let (rows, body) = match ask {
        Ask::Together {} => rows_of("", "", "DESC"),
        Ask::Each { oldest, newest } => rows_of(&format!("WHERE id BETWEEN {oldest} AND {newest} "), ", id", "ASC"),
        Ask::Error { id } => (
            String::new(),
            format!("'error', (SELECT left(:error, 8192) FROM public.failed_jobs WHERE id = {id})"),
        ),
    };
    format!(
        r#"BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY;
SET LOCAL lock_timeout = '3s';
SET LOCAL statement_timeout = '8s';
SET LOCAL search_path = pg_catalog;
SET LOCAL TIME ZONE 'UTC';
SELECT coalesce(array_agg(attname::text) @> '{{id,queue,payload,failed_at}}' AND array_agg(attname::text) && '{{exception,error}}'
        AND bool_or(attname = 'id' AND atttypid IN ('int8'::regtype, 'int4'::regtype)), false) AS ready,
    CASE WHEN 'job_id' = ANY (array_agg(attname::text)) THEN 'job_id::text'
        WHEN 'uuid' = ANY (array_agg(attname::text)) THEN 'coalesce(uuid::text, id::text)' ELSE 'id::text' END AS job,
    CASE WHEN 'exception' = ANY (array_agg(attname::text)) THEN 'exception' ELSE 'error' END AS error,
    CASE WHEN 'connection' = ANY (array_agg(attname::text)) THEN 'left(connection::text, 1024)' ELSE 'NULL::text' END AS came
FROM pg_attribute WHERE attrelid = to_regclass('public.failed_jobs') AND attnum > 0 AND NOT attisdropped \gset
\if :ready
WITH {rows}report AS MATERIALIZED (SELECT json_build_object('ready', true, {body})::text AS body)
SELECT substr(body, pos, 3000) FROM report, generate_series(1, length(body), 3000) pos ORDER BY pos;
\else
SELECT json_build_object('ready', false);
\endif
COMMIT;
"#
    )
}

/// The rows that an answer has room for, and what the answer says about them. `each` is empty, or `, id` for a row of
/// its own for each failure.
fn rows_of(range: &str, each: &str, order: &str) -> (String, String) {
    let job = if each.is_empty() { "NULL" } else { "min(job)" };
    let rows = format!(
        r#"texts AS (
    SELECT max(id) AS at, json_build_object('job_id', {job}, 'head', head, 'rest', rest, 'name', name, 'queue', queue,
        'connection', connection, 'times', count(*), 'first', min(failed_at)::timestamptz,
        'last', max(failed_at)::timestamptz, 'oldest', min(id), 'newest', max(id))::text AS line
    FROM (
        SELECT id, job, queue, connection, failed_at, head, name,
            sum || CASE WHEN name = '' OR right(name, 1) = '\' THEN md5(payload) ELSE '' END AS rest
        FROM (
        SELECT id, job, queue, connection, failed_at, payload, split_part(cut, E'\n{CALLS}', 1) AS head,
            CASE WHEN length(cut) = {HEAD} AND strpos(cut, E'\n{CALLS}') = 0 OR strpos(error, E'\n\n{NEXT}') > 0
                THEN md5(error) ELSE '' END AS sum,
            left(split_part(CASE WHEN strpos(told, '"displayName":"') > 0 THEN split_part(told, '"displayName":"', 2)
                WHEN strpos(told, '"display_name":"') > 0 THEN split_part(told, '"display_name":"', 2)
                ELSE split_part(told, '"job":"', 2) END, '"', 1), 512) AS name
        FROM (
            SELECT id, :job AS job, left(queue::text, 1024) AS queue, :came AS connection, failed_at, :error AS error,
                left(:error, {HEAD}) AS cut, left(payload, 4000) AS payload,
                split_part(replace(left(payload, 4000), '": "', '":"'), '"data":', 1) AS told
            FROM public.failed_jobs {range}ORDER BY id {order} LIMIT {LOOK_BACK}
        ) latest
        ) named
    ) texts GROUP BY head, rest, name, queue, connection{each}
), sized AS (
    SELECT at, line, sum(octet_length(line) + 1) OVER (ORDER BY at {order}) AS size FROM texts
), "#
    );
    let body = format!(
        "'rows', ARRAY(SELECT line::json FROM sized WHERE size <= {ROOM} ORDER BY at {order}),
    'more', EXISTS (SELECT FROM sized WHERE size > {ROOM})"
    );
    (rows, body)
}

/// The question for MySQL and MariaDB. `kind` gives the type of a column of `failed_jobs`. [`read_mysql`] reads the
/// answer.
pub(crate) fn mysql<'a>(database: &str, kind: impl Fn(&str) -> Option<&'a str>, ask: Ask) -> Option<String> {
    let has = |column: &str| kind(column).is_some();
    let number = kind("id").is_some_and(|kind| matches!(kind, "bigint" | "int"));
    if !number || !["queue", "payload", "failed_at"].into_iter().all(has) {
        return None;
    }
    let error = match (has("exception"), has("error")) {
        (true, _) => "exception",
        (_, true) => "error",
        _ => return None,
    };
    let job = if has("job_id") {
        "CAST(job_id AS CHAR)"
    } else if has("uuid") {
        "COALESCE(uuid, CAST(id AS CHAR))"
    } else {
        "CAST(id AS CHAR)"
    };
    let connection = if has("connection") {
        "LEFT(`connection`, 1024)"
    } else {
        "NULL"
    };
    let (range, each, order) = match ask {
        Ask::Error { id } => {
            return Some(format!(
                "SELECT JSON_OBJECT('error', LEFT({error}, 8192)) FROM `{database}`.`failed_jobs` WHERE id = {id};\n"
            ));
        }
        Ask::Together {} => (String::new(), "", "DESC"),
        Ask::Each { oldest, newest } => (format!("WHERE id BETWEEN {oldest} AND {newest} "), ", id", "ASC"),
    };
    let job_of = if each.is_empty() { "NULL" } else { "MIN(job)" };
    let time = "'%Y-%m-%dT%H:%i:%s+00:00'";
    // The sum is of the bytes. For most collations two texts are equal when only the size of a letter differs.
    Some(format!(
        r#"SELECT JSON_OBJECT('job_id', {job_of}, 'head', MIN(head), 'rest', MIN(rest), 'name', MIN(name), 'queue', MIN(queue),
    'connection', MIN(came), 'times', COUNT(*), 'first', DATE_FORMAT(MIN(failed_at), {time}),
    'last', DATE_FORMAT(MAX(failed_at), {time}), 'oldest', MIN(id), 'newest', MAX(id))
FROM (
    SELECT id, job, queue, came, failed_at, head, name,
        CONCAT(sum, IF(name = '' OR RIGHT(name, 1) = '\\', MD5(payload), '')) AS rest
    FROM (
    SELECT id, job, queue, came, failed_at, payload, SUBSTRING_INDEX(cut, '\n{CALLS}', 1) AS head,
        IF(led OR CHAR_LENGTH(cut) = {HEAD} AND INSTR(cut, '\n{CALLS}') = 0, whole, '') AS sum,
        LEFT(SUBSTRING_INDEX(IF(INSTR(told, '"displayName":"') > 0, SUBSTRING_INDEX(told, '"displayName":"', -1),
            IF(INSTR(told, '"display_name":"') > 0, SUBSTRING_INDEX(told, '"display_name":"', -1),
            IF(INSTR(told, '"job":"') > 0, SUBSTRING_INDEX(told, '"job":"', -1), ''))), '"', 1), 512) AS name
    FROM (
        SELECT id, {job} AS job, LEFT(queue, 1024) AS queue, {connection} AS came, failed_at,
            LEFT({error}, {HEAD}) AS cut, INSTR({error}, '\n\n{NEXT}') > 0 AS led, MD5({error}) AS whole,
            LEFT(payload, 4000) AS payload,
            SUBSTRING_INDEX(REPLACE(LEFT(payload, 4000), '": "', '":"'), '"data":', 1) AS told
        FROM `{database}`.`failed_jobs` {range}ORDER BY id {order} LIMIT {LOOK_BACK}
    ) latest
    ) named
) texts GROUP BY MD5(CONCAT_WS(CHAR(31), head, rest, name, queue, IF(came IS NULL, CHAR(30), came))){each};
"#
    ))
}

/// Puts the lines of the answer to [`crate::mysql::reasons_sql`] together, as many as the panel reads. `None` as the
/// answer is a site without the table.
///
/// The agent has all rows here, so it can put those with one reason together before it leaves any out.
pub fn read_mysql(answer: Option<&str>, ask: Ask) -> Option<Answer> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Line {
        Row(Box<Failures>),
        Error { error: String },
    }
    let mut read = Answer {
        ready: answer.is_some(),
        ..Answer::default()
    };
    for line in answer.unwrap_or_default().lines() {
        match serde_json::from_str(line).ok()? {
            Line::Row(row) => read.rows.push(*row),
            Line::Error { error } => read.error = Some(error),
        }
    }
    if ask == (Ask::Together {}) {
        read.rows = by_reason(read.rows).into_iter().map(|reason| reason.failures).collect();
    } else {
        read.rows.sort_by_key(|row| row.newest);
    }
    let mut room = ROOM;
    let fits = read.rows.iter().take_while(|row| {
        let length = serde_json::to_string(row).map_or(usize::MAX, |row| row.len() + 1);
        room.checked_sub(length).inspect(|left| room = *left).is_some()
    });
    let fits = fits.count();
    read.more = fits < read.rows.len();
    read.rows.truncate(fits);
    Some(read)
}

/// One entry for each reason: the most frequent first, and of two with the same number the later one.
pub fn by_reason(rows: Vec<Failures>) -> Vec<Reason> {
    let mut reasons: HashMap<String, Failures> = HashMap::new();
    for row in rows {
        match reasons.entry(key(&row)) {
            std::collections::hash_map::Entry::Vacant(free) => {
                free.insert(row);
            }
            std::collections::hash_map::Entry::Occupied(mut same) => {
                let same = same.get_mut();
                let (mut newest, other) = if row.newest > same.newest {
                    (row, &*same)
                } else {
                    (same.clone(), &row)
                };
                newest.times += other.times;
                newest.oldest = newest.oldest.min(other.oldest);
                // The times have one form, so the order of the letters is the order of the times.
                newest.first = newest.first.min(other.first.clone());
                newest.last = newest.last.max(other.last.clone());
                *same = newest;
            }
        }
    }
    let mut reasons: Vec<_> = reasons
        .into_iter()
        .map(|(key, failures)| Reason { key, failures })
        .collect();
    reasons.sort_by_key(|reason| std::cmp::Reverse((reason.failures.times, reason.failures.newest)));
    reasons
}

/// What [`Reason::key`] is for these failures.
pub fn key(row: &Failures) -> String {
    let mut sum = Sha256::new();
    let connection = row.connection.as_deref();
    for part in [
        &row.name,
        &row.queue,
        connection.unwrap_or("\0"),
        &reason(&row.head),
        &row.rest,
    ] {
        sum.update(part.len().to_be_bytes());
        sum.update(part);
    }
    sum.finalize()[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Words with a number after them that says what is wrong: "status 404" is not "status 500".
const CODES: [&str; 16] = [
    "code", "err", "errno", "error", "exit", "http", "https", "line", "php", "port", "signal", "sqlstate", "status",
    "v", "ver", "version",
];

/// What can stand directly behind a number that differs from job to job: "after 10023ms".
const UNITS: [&str; 21] = [
    "", "b", "bytes", "d", "gb", "h", "kb", "m", "mb", "min", "ms", "nd", "ns", "px", "rd", "s", "sec", "st", "th",
    "us", "x",
];

/// The error without what differs from job to job. Two errors with the same reason are one.
///
/// - A number becomes `#`, unless it can be a code, a status of HTTP, a port, a version, an address or a line, or is
///   a part of a name such as `utf8`.
/// - So does a UUID, a ULID and a hexadecimal number with at least 16 digits.
/// - Of the errors of a database, the value that is there already and the statement with its values.
/// - Everything else stays: the name of a file, other words, another language.
pub fn reason(error: &str) -> String {
    let error = without_statement(error);
    let mut reason = String::with_capacity(error.len());
    let mut rest = error;
    // The last word, and what came after it.
    let (mut word, mut between) = ("", String::new());
    while let Some(first) = rest.chars().next() {
        if let Some((kept, length)) = value(rest) {
            reason.push_str(kept);
            reason.push('#');
            (word, between) = ("", String::new());
            rest = &rest[length..];
            continue;
        }
        if !reason.ends_with(|c| is_word(c) || matches!(c, '-' | '.'))
            && let Some(host) = host(rest)
        {
            reason.push_str(host);
            (word, between) = (host, String::new());
            rest = &rest[host.len()..];
            continue;
        }
        if let Some(address) = address(rest) {
            reason.push_str(address);
            (word, between) = (address, String::new());
            rest = &rest[address.len()..];
            continue;
        }
        if !is_word(first) {
            reason.push(first);
            between.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let length = match id(rest) {
            Some(length) => {
                reason.push('#');
                length
            }
            None => {
                let (part, differs) = number(rest, word, &between);
                if differs {
                    reason.push('#');
                    reason.push_str(part.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',')));
                } else {
                    reason.push_str(part);
                }
                part.len()
            }
        };
        word = &rest[..length];
        between.clear();
        rest = &rest[length..];
    }
    reason
}

const fn is_word(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '_'
}

/// The part that belongs together at the start of the text, and whether it is a number that differs from job to job.
fn number<'a>(text: &'a str, before: &str, between: &str) -> (&'a str, bool) {
    let end = |text: &str, inside: fn(char) -> bool| text.find(|c| !inside(c)).unwrap_or(text.len());
    if !text.starts_with(|c: char| c.is_ascii_digit()) {
        return (&text[..end(text, is_word)], false);
    }
    // `10.0.0.5` and `8.3.1` are names. `12.5` and `1,234` are numbers.
    let mut length = end(text, |c| c.is_ascii_digit());
    let mut parts = 1;
    while let Some(more) = text[length..].strip_prefix(['.', ',']) {
        let digits = end(more, |c| c.is_ascii_digit());
        if digits == 0 {
            break;
        }
        parts += usize::from(text[length..].starts_with('.'));
        length += 1 + digits;
    }
    let digits = &text[..length];
    let unit = &text[length..length + end(&text[length..], is_word)];
    let part = &text[..length + unit.len()];
    let code = between.chars().count() <= 4 && CODES.contains(&before.to_ascii_lowercase().as_str())
        // `db:5432`, `X.php:120`, `10.0.0.5:5432` and `[::1]:5432`, but not `10:00:00`.
        || matches!(between, ":" | "]:") && !before.bytes().all(|b| b.is_ascii_digit());
    // From `400 Bad Request` to `451`, and from `500` to `530`, which some services add.
    let status = digits
        .parse()
        .is_ok_and(|number| matches!(number, 400..=451 | 500..=530));
    let known = UNITS.contains(&unit.to_ascii_lowercase().as_str());
    (part, parts <= 2 && !code && !status && known)
}

/// The name of a host with its port at the start of the text, such as `redis-1:6379`.
fn host(text: &str) -> Option<&str> {
    if !text.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let name = text.find(|c| !is_word(c) && c != '-' && c != '.')?;
    let port = text[name..].strip_prefix(':')?;
    let digits = port.find(|c: char| !c.is_ascii_digit()).unwrap_or(port.len());
    let after = &port[digits..];
    // `a-1:10:00` is a time.
    let time = after
        .strip_prefix(':')
        .is_some_and(|c| c.starts_with(|c: char| c.is_ascii_digit()));
    (matches!(digits, 2..=5) && !time && !after.starts_with(is_word)).then(|| &text[..name + 1 + digits])
}

/// The address of version 6 at the start of the text. One of version 4 is a number with more than two parts.
fn address(text: &str) -> Option<&str> {
    // The longest one has 45 letters.
    let end = text
        .bytes()
        .take(46)
        .take_while(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
        .count();
    let run = text[..end].trim_end_matches('.');
    let run = run.strip_suffix(':').filter(|run| !run.ends_with(':')).unwrap_or(run);
    (run.contains(':') && run.parse::<std::net::Ipv6Addr>().is_ok()).then_some(run)
}

/// The length of a UUID, ULID or long hexadecimal number at the start of the text, when a whole word is one.
fn id(text: &str) -> Option<usize> {
    let word = &text[..text.find(|c| !is_word(c)).unwrap_or(text.len())];
    if word.len() == 8
        && let Some(uuid) = text.get(..36)
        && !text[36..].starts_with(is_word)
        && uuid.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    {
        return Some(36);
    }
    let long = word.len() >= 16 && word.bytes().all(|b| b.is_ascii_hexdigit());
    let ulid = word.len() == 26
        && word.starts_with(|c: char| matches!(c, '0'..='7'))
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() && !matches!(b.to_ascii_lowercase(), b'i' | b'l' | b'o' | b'u'));
    (long || ulid).then_some(word.len())
}

/// The value in "Duplicate entry 'x' for key" and "Key (email)=(x) already exists": what of it stays, and how long
/// it is.
fn value(text: &str) -> Option<(&str, usize)> {
    const MYSQL: &str = "Duplicate entry '";
    if let Some(value) = text.strip_prefix(MYSQL) {
        // A value can have a quote too, so the end is the words behind it.
        return Some((MYSQL, MYSQL.len() + value.find("' for key ")?));
    }
    let columns = text.strip_prefix("Key (")?;
    let kept = "Key (".len() + columns.find(")=(")? + ")=(".len();
    if columns.find('\n').is_some_and(|line| line < kept) {
        return None;
    }
    let end = [") already exists", ") is not present in table", ") is still referenced"]
        .iter()
        .filter_map(|end| text[kept..].find(end))
        .min()?;
    Some((&text[..kept], kept + end))
}

/// Laravel for PHP puts the statement with all its values behind the error of a database.
fn without_statement(error: &str) -> &str {
    let cut = match (error.find(" (Connection: "), error.find(" (SQL: ")) {
        (Some(connection), _) => error[connection..].find(", SQL: ").map(|at| connection + at),
        (None, Some(statement)) => Some(statement),
        _ => None,
    };
    &error[..cut.unwrap_or(error.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line is one reason.
    #[rustfmt::skip]
    const SAME: &[&[&str]] = &[
        &["Order 12345 not found", "Order 7 not found", "Order 99999999 not found", "Order 1,234 not found"],
        &["timed out after 10023 milliseconds", "timed out after 9 milliseconds"],
        &["took 12.5 seconds", "took 3 seconds"],
        &["took 12ms", "took 4031ms"],
        &["step a-1 ended at 10:00:00", "step a-2 ended at 23:59:01"],
        &["Photo 0190a1b2-aaaa-7bbb-8ccc-0123456789ab is gone", "Photo 7f3c9d10-1111-4222-9333-abcdefabcdef is gone"],
        &["Photo 01JF8Z3K4M5N6P7Q8R9S0T1V2W is gone", "Photo 01JF8Z3K4M5N6P7Q8R9S0T1V2X is gone"],
        &["commit 9fceb02d0ae598e95dc970b74767f19372d61af8", "commit 1111b02d0ae598e95dc970b74767f19372d61af8"],
        &["Duplicate entry '15' for key 'a.id'", "Duplicate entry 'jane@example.com' for key 'a.id'",
            "Duplicate entry 'it's' for key 'a.id'"],
        &["Key (email)=(a@example.com) already exists.", "Key (email)=(b (work)@example.com) already exists."],
        &["gone away (Connection: mysql, SQL: insert into a values (1, x))", "gone away (Connection: mysql, SQL: insert into a values (2, \n))"],
        &["gone away (SQL: select 1)", "gone away (SQL: select 2)"],
        &["订单12345不存在", "订单678不存在"],
        &["Заказ 15 не найден", "Заказ 16 не найден"],
        &["注文 #15 が見つかりません", "注文 #1600 が見つかりません"],
        &["at 2026-12-26 10:00:00 it broke", "at 2025-01-02 23:59:01 it broke"],
        &[r#"{"id":15,"x":true}"#, r#"{"id":16,"x":true}"#],
        &["a 1 2 3 b", "a 44 5 678 b"],
        &["", ""],
    ];

    /// No two in a line may ever become one.
    #[rustfmt::skip]
    const APART: &[&[&str]] = &[
        &["HTTP 404", "HTTP 500", "HTTP 503", "HTTP 418"],
        &["returned status code 404", "returned status code 429"],
        &["server said 502 again", "server said 503 again"],
        &["404 Not Found", "403 Not Found"],
        &["cURL error 28: x", "cURL error 6: x"],
        &["SQLSTATE[23000]: x", "SQLSTATE[23505]: x", "SQLSTATE[42S02]: x"],
        &["os error 111", "os error 110"],
        &["exit status: 1", "exit status: 137"],
        &["killed by signal 9", "killed by signal 15"],
        &["connect to db:5432 failed", "connect to db:6379 failed"],
        &["connect to 10.0.0.5 failed", "connect to 10.0.0.6 failed"],
        &["connect to 10.0.0.5:5432 x", "connect to 10.0.0.5:6379 x"],
        &["connect to [::1]:5432 x", "connect to [::1]:6379 x", "connect to [::2]:5432 x"],
        &["no way to 2001:db8::5.", "no way to 2001:db8::6.", "no way to 2002:db8::5."],
        &["connect to redis-1:6379 failed", "connect to redis-1:6380 failed", "connect to redis-2:6379 failed"],
        &["no route to db-1.internal:5432", "no route to db-2.internal:5432"],
        &["PHP 8.3 is needed", "PHP 8.4 is needed"],
        &["needs version 2.1.0", "needs version 2.2.0"],
        &["needs v2", "needs v3"],
        &["bad utf8 text", "bad utf16 text"],
        &["bucket S3 is full", "bucket S4 is full"],
        &["App\\Jobs\\Step2 failed", "App\\Jobs\\Step3 failed"],
        &["0x80070005", "0x80070006"],
        &["The file a.csv is empty", "The file b.csv is empty"],
        &["The file 'prices.csv' is empty", "The file 'stock.csv' is empty", "The file \"stock.csv\" is empty"],
        &["No such user", "no such user"],
        &["Größe", "Grösse"],
        &["resume", "résumé"],
        &["Report failed, SQL: a", "Report failed, SQL: b"],
        &["Client error", "Client error "],
        &["", "x", " "],
        &["No answer\n\nCaused by:\n    0: timed out", "No answer\n\nCaused by:\n    0: refused"],
        &["no in /home/a/X.php:12", "no in /home/a/X.php:13", "no in /home/a/Y.php:12"],
        &[r#"{"status":404}"#, r#"{"status":500}"#],
        &[r#"{"error":{"code":1001}}"#, r#"{"error":{"code":1002}}"#],
        &["port 5432 is closed", "port 6379 is closed"],
        &["Column 'a' cannot be null (Connection: mysql, SQL: x)", "Column 'b' cannot be null (Connection: mysql, SQL: x)"],
        &["refused (Connection: mysql, Host: 10.0.0.5, SQL: x)", "refused (Connection: mysql, Host: 10.0.0.6, SQL: x)"],
        &["Key (email)=(a) already exists", "Key (phone)=(a) already exists", "Key (email)=(a) is not present in table \"b\""],
        &["Duplicate entry 'a' for key 'x'", "Duplicate entry 'a' for key 'y'"],
        &["订单不存在", "订单已存在"],
        &["🙂 failed", "🙁 failed"],
    ];

    fn row(head: &str, newest: u64) -> Failures {
        Failures {
            job_id: None,
            head: head.into(),
            rest: String::new(),
            name: "SyncStock".into(),
            queue: "default".into(),
            connection: Some("database".into()),
            times: 1,
            first: format!("2026-12-01T00:00:{newest:02}+00:00"),
            last: format!("2026-12-01T00:00:{newest:02}+00:00"),
            oldest: newest,
            newest,
        }
    }

    #[test]
    fn what_differs_from_job_to_job_makes_no_reason_of_its_own() {
        for texts in SAME {
            let reasons: Vec<_> = texts.iter().map(|text| reason(text)).collect();
            assert!(reasons.iter().all(|reason| *reason == reasons[0]), "{reasons:?}");
        }
    }

    #[test]
    fn two_different_errors_never_become_one() {
        for texts in APART {
            for (at, one) in texts.iter().enumerate() {
                for other in &texts[at + 1..] {
                    assert_ne!(reason(one), reason(other), "{one:?} and {other:?}");
                }
            }
        }
    }

    #[test]
    fn a_reason_says_the_same_about_itself() {
        for text in SAME.iter().chain(APART).flat_map(|texts| texts.iter()) {
            let once = reason(text);
            assert_eq!(reason(&once), once);
        }
    }

    #[test]
    fn a_text_that_is_cut_counts_with_the_sum_of_the_whole() {
        let long = "x".repeat(HEAD);
        let cut = |rest: &str| Failures {
            rest: rest.into(),
            ..row(&long, 1)
        };
        assert_ne!(
            key(&cut("0cc175b9c0f1b6a831c399e269772661")),
            key(&cut("92eb5ffee6ae2fec3ad71c777531578f"))
        );
        assert_eq!(key(&cut("a")), key(&Failures { newest: 9, ..cut("a") }));
    }

    #[test]
    fn the_job_its_queue_and_its_connection_are_part_of_the_reason() {
        let one = row("No answer", 1);
        let others = [
            Failures {
                name: "SendInvoice".into(),
                ..one.clone()
            },
            Failures {
                queue: "mail".into(),
                ..one.clone()
            },
            Failures {
                connection: Some("sqs".into()),
                ..one.clone()
            },
            Failures {
                connection: None,
                ..one.clone()
            },
            Failures {
                connection: Some(String::new()),
                ..one.clone()
            },
            // The border between two parts counts.
            Failures {
                name: "SyncStockd".into(),
                queue: "efault".into(),
                ..one.clone()
            },
        ];
        let mut keys: Vec<_> = others.iter().chain([&one]).map(key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), others.len() + 1);
        assert!(keys.iter().all(|key| key.len() == 32));
    }

    #[test]
    fn the_newest_failure_speaks_for_its_reason_and_the_numbers_are_those_of_all() {
        let mut twice = row("Order 5 not found", 5);
        (twice.times, twice.oldest) = (2, 2);
        twice.first = "2026-12-01T00:00:02+00:00".into();
        let reasons = by_reason(vec![
            row("Order 3 not found", 3),
            row("Empty", 9),
            twice,
            row("Order 4 not found", 4),
        ]);
        assert_eq!(reasons.len(), 2);
        let most = &reasons[0].failures;
        assert_eq!((most.head.as_str(), most.times), ("Order 5 not found", 4));
        assert_eq!((most.oldest, most.newest), (2, 5));
        assert_eq!(
            (most.first.as_str(), most.last.as_str()),
            ("2026-12-01T00:00:02+00:00", "2026-12-01T00:00:05+00:00")
        );
        assert_eq!(reasons[1].failures.head, "Empty");
    }

    #[test]
    fn an_answer_has_only_as_many_rows_as_the_panel_reads() {
        let lines = |head: fn(u64) -> String| -> String {
            let rows = (1..=LOOK_BACK as u64).rev();
            rows.map(|id| serde_json::to_string(&row(&head(id), id)).unwrap() + "\n")
                .collect()
        };
        // Each text is another one, and all have one reason.
        let numbered = lines(|id| format!("Order {} {}", id + 1000, "é".repeat(900)));
        let answer = read_mysql(Some(&numbered), Ask::Together {}).unwrap();
        assert_eq!((answer.rows.len(), answer.more), (1, false));
        assert_eq!(answer.rows[0].times, LOOK_BACK as u64);
        // Their own rows do not fit. The first ones come, and the next question can begin after them.
        let ask = Ask::Each {
            oldest: 1,
            newest: 9000,
        };
        let answer = read_mysql(Some(&numbered), ask).unwrap();
        assert!(answer.more && serde_json::to_string(&answer).unwrap().len() < 1_000_000);
        assert!(answer.rows.len() > 300 && answer.rows.iter().zip(1..).all(|(row, id)| row.newest == id));
        // Of too many reasons those with the most failures stay.
        let mut others = lines(|id| "x".repeat(id as usize % 900) + &"é".repeat(id as usize / 900 + 1));
        others += &lines(|_| "No route".into());
        let answer = read_mysql(Some(&others), Ask::Together {}).unwrap();
        assert!(answer.more && answer.rows[0].head == "No route");
        assert_eq!(read_mysql(None, ask), Some(Answer::default()));
        assert_eq!(read_mysql(Some("no JSON"), ask), None);
    }

    #[test]
    fn as_many_long_errors_as_a_report_has_are_no_work() {
        let text = format!(
            "Order 15 {} (Connection: x",
            "Key (a)=( Duplicate entry ' 12.5.1 ".repeat(27)
        );
        let rows = (0..LOOK_BACK as u64)
            .map(|at| row(&text.replace("15", &(at + 1000).to_string()), at))
            .collect();
        let began = std::time::Instant::now();
        assert_eq!(by_reason(rows).len(), 1);
        assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
    }
}
