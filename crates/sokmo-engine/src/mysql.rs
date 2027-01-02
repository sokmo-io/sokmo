//! What a site has in MySQL or MariaDB: one database, the account of its app, and one that only reads.
//!
//! Neither has an owner of a database and no rollback for these statements. So the mark that says whose
//! they are stands on the accounts, which are made first and removed last. Whatever is cut off halfway,
//! the next run finds the mark and goes on.
//!
//! An account belongs to the address that it comes from: `'shop'@'127.0.0.1'` is the app on the same
//! server, over TCP. `'shop'@'localhost'` is somebody else for MySQL, who comes over the socket without a
//! password, and can only read: root of the server, and a Unix user of the same name, which is the site
//! itself. It is what `SET SESSION AUTHORIZATION` is for PostgreSQL: a site can put a view in the place
//! of a table, and what that does must happen with the rights of the site.
//!
//! MySQL keeps the mark in the comment of an account. MariaDB has no such comment, and one of a database
//! can be changed by the site. There the mark is a second way in that nobody can use: the Unix user
//! `sokmo:…`, a name that Unix does not allow.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::database::{DatabaseKind, is_identifier, valid_owner};

/// The connections of one app, as with PostgreSQL.
const CONNECTIONS: u8 = 31;
/// Where the account for reading comes from: the socket.
const SOCKET: &str = "localhost";

/// The first sokmo-agent that makes databases for sites in MySQL.
pub const MYSQL_SITES_AGENT: (u64, u64, u64) = (0, 15, 0);
/// The first sokmo-agent that knows MariaDB: it installs it, makes databases in it and backs them up.
pub const MARIADB_AGENT: (u64, u64, u64) = (0, 17, 0);

/// The first agent that installs this program and keeps sites in it.
pub fn agent_for(kind: DatabaseKind) -> (u64, u64, u64) {
    match kind {
        DatabaseKind::Mariadb => MARIADB_AGENT,
        DatabaseKind::Postgresql | DatabaseKind::Mysql => MYSQL_SITES_AGENT,
    }
}

/// `9.7` as numbers. A dump of one main version reads into the same and into newer ones.
pub fn main_version(version: &str) -> Option<(u16, u16)> {
    let mut numbers = version.split('.').map(str::parse);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

fn valid(name: &str, owner: &str) -> Result<(), &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    if !valid_owner(owner) {
        return Err("Invalid database owner mark.");
    }
    Ok(())
}

/// One database in a grant, where `_` stands for any character: `shop_2` would open `shopx2` too.
pub fn all_tables(name: &str) -> String {
    format!("`{}`.*", name.replace('_', "\\_"))
}

/// Where the mark of an account of Sokmo that only comes over the socket stands: the table and the value.
pub fn account_mark(program: DatabaseKind) -> (&'static str, &'static str) {
    if program == DatabaseKind::Mariadb {
        // Of two ways in with the same plugin, MariaDB keeps the last one outside the list.
        ("mysql.global_priv", "JSON_VALUE(priv, '$.authentication_string')")
    } else {
        (
            "mysql.user",
            "JSON_UNQUOTE(JSON_EXTRACT(user_attributes, '$.metadata.comment'))",
        )
    }
}

/// Asks what the program has under a site's name. [`Found::read`] reads the answer.
pub fn find_sql(program: DatabaseKind, name: &str) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    let accounts = if program == DatabaseKind::Mariadb {
        // Of two ways in with the same plugin, MariaDB keeps the last one outside the list. Anything
        // else that stands there can be the hash of a password, so it does not leave the server.
        format!(
            "SELECT 'account', host, CASE
        WHEN JSON_VALUE(Priv, '$.auth_or[1].authentication_string') LIKE 'sokmo:%'
            THEN JSON_VALUE(Priv, '$.auth_or[1].authentication_string')
        WHEN JSON_VALUE(Priv, '$.authentication_string') LIKE 'sokmo:%'
            THEN JSON_VALUE(Priv, '$.authentication_string')
        ELSE '' END
    FROM mysql.global_priv WHERE user = '{name}';"
        )
    } else {
        format!(
            "SELECT 'account', host, COALESCE(JSON_UNQUOTE(JSON_EXTRACT(user_attributes, '$.metadata.comment')), '')
    FROM mysql.user WHERE user = '{name}';"
        )
    };
    Ok(format!(
        "SELECT 'database', '', '' FROM information_schema.schemata WHERE schema_name = '{name}'
UNION ALL
{accounts}
"
    ))
}

/// What the program has under a site's name.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing at all.
    Nothing,
    /// Accounts with the site's mark, and the addresses that they come from. The database can be missing.
    Own(Vec<String>),
    /// A database or an account that Sokmo did not make for this site.
    Foreign,
}

impl Found {
    /// Reads what the client printed with `--batch --skip-column-names` for [`find_sql`].
    pub fn read(answer: &str, owner: &str) -> Self {
        let mark = format!("sokmo:{owner}");
        let (mut database, mut hosts) = (false, Vec::new());
        for line in answer.lines() {
            match line.split('\t').collect::<Vec<_>>().as_slice() {
                ["database", ..] => database = true,
                ["account", host, comment] if *comment == mark => hosts.push((*host).to_owned()),
                _ => return Self::Foreign,
            }
        }
        match (hosts.is_empty(), database) {
            (false, _) => Self::Own(hosts),
            (true, true) => Self::Foreign,
            (true, false) => Self::Nothing,
        }
    }
}

/// The addresses go back into statements, so they are checked like any other value.
fn valid_host(host: &str) -> bool {
    host == SOCKET || host.parse::<IpAddr>().is_ok()
}

/// Makes the database and its accounts, or gives the app's account another password and address. `hosts`
/// are the addresses from [`Found::Own`]. Ask for them first: these statements check nothing.
///
/// MySQL replaces the password before it writes such a statement into any log. MariaDB does not, and its
/// client repeats a statement that failed. So MariaDB only gets the hash.
pub fn create_sql(
    program: DatabaseKind,
    name: &str,
    password: &str,
    owner: &str,
    source: IpAddr,
    encrypted: bool,
    hosts: &[String],
) -> Result<String, &'static str> {
    valid(name, owner)?;
    if password.is_empty() || !password.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("The database password must be letters and digits.");
    }
    if !hosts.iter().all(|host| valid_host(host)) {
        return Err("Unexpected database account.");
    }
    let app = format!("'{name}'@'{source}'");
    let reader = format!("'{name}'@'{SOCKET}'");
    let require = if encrypted { "SSL" } else { "NONE" };
    let tables = all_tables(name);
    let source = source.to_string();
    let old: String = hosts
        .iter()
        .filter(|host| *host != SOCKET && **host != source)
        .map(|host| format!("DROP USER IF EXISTS '{name}'@'{host}';\n"))
        .collect();
    if program == DatabaseKind::Mariadb {
        let mark = format!("OR unix_socket AS 'sokmo:{owner}'");
        let login = format!(
            "{app} IDENTIFIED VIA mysql_native_password USING '{}' {mark} REQUIRE {require} WITH MAX_USER_CONNECTIONS {CONNECTIONS}",
            native_hash(password)
        );
        return Ok(format!(
            "CREATE USER IF NOT EXISTS {login} ACCOUNT LOCK;
CREATE USER IF NOT EXISTS {reader} IDENTIFIED VIA unix_socket AS 'root' {mark} ACCOUNT LOCK;
{old}CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4;
GRANT ALL ON {tables} TO {app};
GRANT SELECT, SHOW VIEW ON {tables} TO {reader};
ALTER USER {reader} ACCOUNT UNLOCK;
ALTER USER {login} ACCOUNT UNLOCK;
"
        ));
    }
    let login = format!("{app} IDENTIFIED WITH caching_sha2_password BY '{password}'");
    Ok(format!(
        "CREATE USER IF NOT EXISTS {login} REQUIRE {require} ACCOUNT LOCK COMMENT 'sokmo:{owner}';
CREATE USER IF NOT EXISTS {reader} IDENTIFIED WITH auth_socket AS 'root' ACCOUNT LOCK COMMENT 'sokmo:{owner}';
{old}CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4;
GRANT ALL ON {tables} TO {app};
GRANT SELECT, SHOW VIEW ON {tables} TO {reader};
ALTER USER {reader} ACCOUNT UNLOCK;
ALTER USER {login} REQUIRE {require} WITH MAX_USER_CONNECTIONS {CONNECTIONS} ACCOUNT UNLOCK;
"
    ))
}

/// What MariaDB's `PASSWORD()` gives.
fn native_hash(password: &str) -> String {
    let hash = Sha1::digest(Sha1::digest(password));
    hash.iter()
        .fold(String::from("*"), |text, byte| format!("{text}{byte:02X}"))
}

/// Lets nobody in any more. The data stays.
pub fn lock_sql(name: &str, hosts: &[String]) -> Result<String, &'static str> {
    each_account(name, hosts, |account| {
        format!("ALTER USER IF EXISTS {account} ACCOUNT LOCK;\n")
    })
}

/// Asks for the open connections of a site. A locked account keeps those that it has.
pub fn connections_sql(name: &str) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    Ok(format!(
        "SELECT id FROM information_schema.processlist WHERE user = '{name}';\n"
    ))
}

/// Removes the data, and then the accounts with their mark. Close the connections first: the drop waits
/// for each one that is in the middle of something.
pub fn drop_sql(name: &str, hosts: &[String]) -> Result<String, &'static str> {
    let accounts = each_account(name, hosts, |account| format!("DROP USER IF EXISTS {account};\n"))?;
    Ok(format!("DROP DATABASE IF EXISTS `{name}`;\n{accounts}"))
}

fn each_account(name: &str, hosts: &[String], statement: impl Fn(String) -> String) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    if !hosts.iter().all(|host| valid_host(host)) {
        return Err("Unexpected database account.");
    }
    Ok(hosts
        .iter()
        .map(|host| statement(format!("'{name}'@'{host}'")))
        .collect())
}

/// The size of every database, as `name`, a tab and the bytes.
pub fn sizes_sql(program: DatabaseKind, names: &[&str]) -> Result<String, &'static str> {
    if names.is_empty() || !names.iter().all(|name| is_identifier(name)) {
        return Err("Invalid database name.");
    }
    let names = names
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "{}SELECT schema_name, (SELECT CAST(COALESCE(SUM(data_length + index_length), 0) AS UNSIGNED)
    FROM information_schema.tables t WHERE t.table_schema = s.schema_name)
    FROM information_schema.schemata s WHERE schema_name IN ({names});
",
        fresh_sizes(program)
    ))
}

/// MySQL remembers sizes for a day. MariaDB never does, and does not know the setting.
pub fn fresh_sizes(program: DatabaseKind) -> &'static str {
    if program == DatabaseKind::Mariadb {
        ""
    } else {
        "SET SESSION information_schema_stats_expiry = 0;\n"
    }
}

/// Stops a question after ten seconds.
fn time_limit(program: DatabaseKind) -> &'static str {
    if program == DatabaseKind::Mariadb {
        "SET SESSION max_statement_time = 10;"
    } else {
        "SET SESSION max_execution_time = 10000;"
    }
}

/// Asks for the numbers of the Database page, as root: only root sees the connections of others. It
/// reads the names and sizes of tables and nothing that is in them, so no view of the site runs.
pub fn facts_sql(program: DatabaseKind, name: &str) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    // MariaDB has a word of its own for tables that keep what was in them before.
    let kinds = if program == DatabaseKind::Mariadb {
        "IN ('BASE TABLE', 'SYSTEM VERSIONED')"
    } else {
        "= 'BASE TABLE'"
    };
    let tables = format!("information_schema.tables WHERE table_schema = '{name}' AND table_type {kinds}");
    Ok(format!(
        "{}{}
SELECT JSON_OBJECT(
    'version', CAST(SUBSTRING_INDEX(VERSION(), '.', 1) AS UNSIGNED),
    'release', SUBSTRING_INDEX(VERSION(), '.', 2),
    'bytes', CAST(COALESCE(SUM(data_length + index_length), 0) AS UNSIGNED),
    'connections', (SELECT COUNT(*) FROM information_schema.processlist
        WHERE user = '{name}' AND command <> 'Sleep'),
    'tables', COUNT(*)) FROM {tables};
SELECT JSON_OBJECT('name', table_name, 'bytes', CAST(COALESCE(data_length + index_length, 0) AS UNSIGNED))
    FROM {tables} ORDER BY COALESCE(data_length + index_length, 0) DESC, table_name LIMIT 5;
",
        fresh_sizes(program),
        time_limit(program)
    ))
}

/// The same fields as [`crate::database::DATABASE`] gives for PostgreSQL, and the whole version.
#[derive(Serialize, Deserialize)]
struct Facts {
    /// The first number only.
    version: u32,
    /// Such as `9.7`.
    release: String,
    bytes: u64,
    connections: u64,
    tables: u64,
    #[serde(default)]
    largest: Vec<Table>,
}

#[derive(Serialize, Deserialize)]
struct Table {
    name: String,
    bytes: u64,
}

/// Puts the answer to [`facts_sql`] together. It was printed with `--raw`: one JSON object on each line.
pub fn read_facts(answer: &str) -> Option<String> {
    let mut lines = answer.lines();
    let mut facts: Facts = serde_json::from_str(lines.next()?).ok()?;
    facts.largest = lines
        .map(|line| serde_json::from_str(line).ok())
        .collect::<Option<_>>()?;
    serde_json::to_string(&facts).ok()
}

/// Asks which columns the tables of a queue have, because each framework has its own.
pub fn columns_sql(name: &str) -> Result<String, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    Ok(format!(
        "SELECT LOWER(table_name), LOWER(column_name), LOWER(data_type) FROM information_schema.columns
    WHERE table_schema = '{name}' AND table_name IN ('jobs', 'failed_jobs');
"
    ))
}

/// The type of a column, from the answer to [`columns_sql`].
fn type_of<'a>(columns: &'a str, table: &str, column: &str) -> Option<&'a str> {
    columns.lines().find_map(|line| {
        let mut words = line.split('\t');
        (words.next() == Some(table) && words.next() == Some(column)).then(|| words.next())?
    })
}

/// What to ask about the failed jobs, like [`queue_sql`]. [`crate::failures::read_mysql`] reads the answer.
pub fn reasons_sql(
    program: DatabaseKind,
    name: &str,
    columns: &str,
    ask: crate::failures::Ask,
) -> Result<Option<String>, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    let question = crate::failures::mysql(name, |column| type_of(columns, "failed_jobs", column), ask);
    Ok(question.map(|question| {
        format!(
            "SET SESSION time_zone = '+00:00';\n{}\nSTART TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY;\n{question}COMMIT;\n",
            time_limit(program)
        )
    }))
}

/// What to ask about the queue, from the answer to [`columns_sql`]. `None` when there are no such
/// tables. Run it as the account that only reads.
pub fn queue_sql(program: DatabaseKind, name: &str, columns: &str) -> Result<Option<String>, &'static str> {
    if !is_identifier(name) {
        return Err("Invalid database name.");
    }
    let kind = |table: &str, column: &str| type_of(columns, table, column);
    let failed = |column: &str| kind("failed_jobs", column).is_some();
    // Another table can have the name too, such as `jobs` of a job board.
    let waits = ["queue", "reserved_at"]
        .iter()
        .all(|column| kind("jobs", column).is_some());
    let created = kind("jobs", "created_at").filter(|_| waits);
    let fails = ["id", "queue", "payload", "failed_at"].into_iter().all(failed)
        && ["exception", "error"].into_iter().any(failed);
    let jobs = created.map(|created| waiting_sql(name, created));
    let failures = fails.then(|| failures_sql(name, failed));
    let missing = match (&jobs, &failures) {
        (None, None) => return Ok(None),
        (None, _) => "SELECT JSON_OBJECT('missing_table', 'jobs');\n",
        (_, None) => "SELECT JSON_OBJECT('missing_table', 'failed_jobs');\n",
        _ => "",
    };
    Ok(Some(format!(
        "SET SESSION time_zone = '+00:00';
{}
START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY;
{missing}{}{}COMMIT;
",
        time_limit(program),
        jobs.unwrap_or_default(),
        failures.unwrap_or_default(),
    )))
}

fn waiting_sql(name: &str, created: &str) -> String {
    let waiting = "MIN(IF(reserved_at IS NULL, created_at, NULL))";
    let oldest = if matches!(created, "timestamp" | "datetime") {
        format!("TIMESTAMPDIFF(SECOND, {waiting}, UTC_TIMESTAMP())")
    } else {
        format!("UNIX_TIMESTAMP() - {waiting}")
    };
    format!(
        "SELECT JSON_OBJECT('queue', queue, 'pending', COUNT(*) - COUNT(reserved_at), 'reserved', COUNT(reserved_at),
    'oldest_seconds', GREATEST(0, {oldest})) FROM `{name}`.`jobs` GROUP BY queue;
"
    )
}

/// `failed` says whether the table has a column.
fn failures_sql(name: &str, failed: impl Fn(&str) -> bool) -> String {
    let id = if failed("job_id") {
        "CAST(job_id AS CHAR)"
    } else if failed("uuid") {
        "COALESCE(uuid, CAST(id AS CHAR))"
    } else {
        "CAST(id AS CHAR)"
    };
    let error = if failed("exception") { "exception" } else { "error" };
    let connection = if failed("connection") {
        "LEFT(`connection`, 1024)"
    } else {
        "NULL"
    };
    let text = |key: &str| {
        format!(
            "IF(JSON_TYPE(JSON_EXTRACT(payload, '$.{key}')) = 'STRING', JSON_UNQUOTE(JSON_EXTRACT(payload, '$.{key}')), NULL)"
        )
    };
    let title = ["displayName", "display_name", "job"].map(text).join(",\n        ");
    // Two queues can differ only in the size of a letter, and most collations take them for one.
    format!(
        "SELECT JSON_OBJECT('queue', queue, 'failed', COUNT(*)) FROM `{name}`.`failed_jobs` GROUP BY queue;
SELECT JSON_OBJECT('job_id', {id}, 'connection', {connection}, 'queue', queue,
    'failed_at', DATE_FORMAT(failed_at, '%Y-%m-%dT%H:%i:%s+00:00'), 'error', LEFT({error}, 8192),
    'name', LEFT(COALESCE(CASE WHEN OCTET_LENGTH(payload) <= 1048576 AND JSON_VALID(payload) THEN COALESCE(
        {title}) END, 'Unknown job'), 512))
    FROM `{name}`.`failed_jobs` ORDER BY failed_at DESC, id DESC LIMIT 50;
SELECT JSON_OBJECT('origin', JSON_OBJECT('connection', MIN({connection}), 'queue', MIN(queue)))
    FROM `{name}`.`failed_jobs` GROUP BY CAST({connection} AS BINARY), CAST(queue AS BINARY) LIMIT 51;
"
    )
}

#[derive(Default)]
struct Counts {
    pending: u64,
    reserved: u64,
    failed: u64,
    oldest_seconds: Option<i64>,
}

#[derive(Serialize, Deserialize)]
struct FailedJob {
    job_id: String,
    connection: Option<String>,
    queue: String,
    failed_at: String,
    error: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
struct Origin {
    connection: Option<String>,
    queue: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Line {
    Missing {
        missing_table: String,
    },
    Origin {
        origin: Origin,
    },
    Failure(FailedJob),
    Jobs {
        queue: String,
        pending: u64,
        reserved: u64,
        oldest_seconds: Option<i64>,
    },
    Failures {
        queue: String,
        failed: u64,
    },
}

/// Puts the answer to [`queue_sql`] together, in the form of [`crate::database::QUEUE`]. `None` as the
/// answer is a site without these tables.
pub fn read_queue(answer: Option<&str>) -> Option<String> {
    let mut queues: BTreeMap<String, Counts> = BTreeMap::new();
    let mut jobs = Vec::new();
    let mut origins = Vec::new();
    let mut missing = match answer {
        Some(_) => vec![],
        None => vec!["jobs".to_owned(), "failed_jobs".to_owned()],
    };
    for line in answer.unwrap_or_default().lines() {
        match serde_json::from_str(line).ok()? {
            Line::Missing { missing_table } => missing.push(missing_table),
            Line::Origin { origin } => origins.push(origin),
            Line::Failure(job) => jobs.push(job),
            Line::Jobs {
                queue,
                pending,
                reserved,
                oldest_seconds,
            } => {
                let counts = queues.entry(queue).or_default();
                (counts.pending, counts.reserved, counts.oldest_seconds) = (pending, reserved, oldest_seconds);
            }
            Line::Failures { queue, failed } => queues.entry(queue).or_default().failed = failed,
        }
    }
    let queues: Vec<_> = queues
        .into_iter()
        .map(|(queue, counts)| {
            serde_json::json!({
                "queue": queue,
                "pending": counts.pending,
                "reserved": counts.reserved,
                "failed": counts.failed,
                "oldest_seconds": counts.oldest_seconds,
            })
        })
        .collect();
    let state = if answer.is_some() { "ready" } else { "missing" };
    let mut report = serde_json::json!({
        "state": state, "missing_tables": missing, "queues": queues, "failed": jobs,
    });
    if answer.is_some() {
        report["origins"] = serde_json::json!(origins);
    }
    serde_json::to_string(&report).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "0193f2a1-7c4d";
    const MYSQL: DatabaseKind = DatabaseKind::Mysql;
    const MARIADB: DatabaseKind = DatabaseKind::Mariadb;

    fn local() -> IpAddr {
        "127.0.0.1".parse().unwrap()
    }

    #[test]
    fn a_grant_opens_one_database_and_not_its_neighbours() {
        let sql = create_sql(MYSQL, "shop_2", "Secret1", OWNER, local(), false, &[]).unwrap();
        assert!(sql.contains(r"GRANT ALL ON `shop\_2`.* TO 'shop_2'@'127.0.0.1';"));
        assert!(sql.contains(r"GRANT SELECT, SHOW VIEW ON `shop\_2`.* TO 'shop_2'@'localhost';"));
        // The name itself has no backslash.
        assert!(sql.contains("CREATE DATABASE IF NOT EXISTS `shop_2` CHARACTER SET utf8mb4;"));
        assert!(sql.contains("MAX_USER_CONNECTIONS 31"));
        assert!(!sql.contains("REQUIRE SSL") && !sql.contains("DROP"));
    }

    #[test]
    fn the_mark_is_there_before_the_data_and_goes_after_it() {
        let sql = create_sql(MYSQL, "shop", "Secret1", OWNER, local(), false, &[]).unwrap();
        let at = |sql: &str, text: &str| sql.find(text).unwrap_or_else(|| panic!("no {text}"));
        assert!(at(&sql, "COMMENT 'sokmo:0193f2a1-7c4d'") < at(&sql, "CREATE DATABASE"));
        // Nobody gets in before everything is there.
        assert!(at(&sql, "GRANT ALL") < at(&sql, "ACCOUNT UNLOCK"));
        let hosts = ["127.0.0.1".to_owned(), "localhost".to_owned()];
        let sql = drop_sql("shop", &hosts).unwrap();
        assert!(at(&sql, "DROP DATABASE IF EXISTS `shop`") < at(&sql, "DROP USER IF EXISTS 'shop'@'127.0.0.1'"));
        assert!(sql.contains("DROP USER IF EXISTS 'shop'@'localhost'"));
    }

    #[test]
    fn an_app_on_another_server_comes_from_one_address_and_encrypts_on_the_internet() {
        let hosts = ["203.0.113.7".to_owned(), "localhost".to_owned()];
        let source = "2001:db8::5".parse().unwrap();
        let sql = create_sql(MYSQL, "shop", "Secret1", OWNER, source, true, &hosts).unwrap();
        assert_eq!(sql.matches("REQUIRE SSL").count(), 2);
        assert!(sql.contains("GRANT ALL ON `shop`.* TO 'shop'@'2001:db8::5';"));
        assert!(sql.contains("DROP USER IF EXISTS 'shop'@'203.0.113.7';"));
        assert!(!sql.contains("DROP USER IF EXISTS 'shop'@'localhost'"));
    }

    #[test]
    fn mysql_gets_the_same_statements_as_before() {
        let sql = create_sql(MYSQL, "shop", "Secret1", OWNER, local(), false, &[]).unwrap()
            + &find_sql(MYSQL, "shop").unwrap()
            + &sizes_sql(MYSQL, &["shop"]).unwrap()
            + &facts_sql(MYSQL, "shop").unwrap()
            + &queue_sql(MYSQL, "shop", &format!("{JOBS}{FAILED}failed_jobs\terror\tlongtext\n"))
                .unwrap()
                .unwrap();
        assert_eq!(sql, include_str!("mysql/site.sql"));
    }

    #[test]
    fn mariadb_has_the_mark_in_the_accounts_and_never_the_password() {
        let hosts = ["203.0.113.7".to_owned(), "localhost".to_owned()];
        let sql = create_sql(
            MARIADB,
            "shop_2",
            "Secret1234567890abcdef",
            OWNER,
            local(),
            true,
            &hosts,
        )
        .unwrap();
        assert!(!sql.contains("Secret1234567890abcdef"));
        // What PASSWORD() gave on MariaDB 12.3.4 and 11.8.10.
        assert_eq!(
            native_hash("Secret1234567890abcdef"),
            "*856EAD2CF7052C422AB60AD5E34A8ED07BAADC2B"
        );
        assert_eq!(sql.matches("OR unix_socket AS 'sokmo:0193f2a1-7c4d'").count(), 3);
        assert_eq!(sql.matches("REQUIRE SSL WITH MAX_USER_CONNECTIONS 31").count(), 2);
        assert!(sql.contains(r"GRANT ALL ON `shop\_2`.* TO 'shop_2'@'127.0.0.1';"));
        assert!(sql.contains("DROP USER IF EXISTS 'shop_2'@'203.0.113.7';"));
        assert!(sql.find("CREATE USER") < sql.find("CREATE DATABASE"));
        assert!(sql.find("GRANT ALL") < sql.find("ACCOUNT UNLOCK"));
        for word in ["COMMENT", "caching_sha2_password", "auth_socket"] {
            assert!(!sql.contains(word), "{word}");
        }
    }

    #[test]
    fn mariadb_gets_no_setting_that_only_mysql_knows() {
        let columns = format!("{JOBS}{FAILED}");
        let sql = sizes_sql(MARIADB, &["shop"]).unwrap()
            + &facts_sql(MARIADB, "shop").unwrap()
            + &queue_sql(MARIADB, "shop", &columns).unwrap().unwrap()
            + &find_sql(MARIADB, "shop").unwrap();
        assert!(!sql.contains("information_schema_stats_expiry") && !sql.contains("max_execution_time"));
        assert!(!sql.contains("user_attributes"));
        assert_eq!(sql.matches("SET SESSION max_statement_time = 10;").count(), 2);
    }

    #[test]
    fn no_value_can_become_a_statement() {
        let host = local();
        for (name, password, owner) in [
            ("shop`; DROP", "Secret1", OWNER),
            ("mysql.user", "Secret1", OWNER),
            ("shop", "a'b", OWNER),
            ("shop", "", OWNER),
            ("shop", "Secret1", "x'; --"),
            ("shop", "Secret1", ""),
        ] {
            assert!(
                create_sql(MYSQL, name, password, owner, host, false, &[]).is_err(),
                "{name} {owner}"
            );
        }
        for host in ["%", "10.%", "x' OR", ""] {
            let hosts = [host.to_owned()];
            assert!(create_sql(MYSQL, "shop", "Secret1", OWNER, local(), false, &hosts).is_err());
            assert!(lock_sql("shop", &hosts).is_err() && drop_sql("shop", &hosts).is_err());
        }
        for name in ["", "a'b", "shop`"] {
            assert!(
                find_sql(MYSQL, name).is_err()
                    && facts_sql(MYSQL, name).is_err()
                    && queue_sql(MYSQL, name, "").is_err()
            );
            assert!(connections_sql(name).is_err() && sizes_sql(MYSQL, &[name]).is_err() && columns_sql(name).is_err());
        }
    }

    #[test]
    fn only_the_mark_of_the_site_makes_it_the_sites_own() {
        let own = "account\t127.0.0.1\tsokmo:0193f2a1-7c4d\n";
        let read = |answer: &str| Found::read(answer, OWNER);
        assert_eq!(read(""), Found::Nothing);
        assert_eq!(read(own), Found::Own(vec!["127.0.0.1".into()]));
        assert_eq!(
            read(&format!("database\t\t\n{own}account\tlocalhost\tsokmo:0193f2a1-7c4d\n")),
            Found::Own(vec!["127.0.0.1".into(), "localhost".into()])
        );
        for foreign in [
            "database\t\t\n",
            "account\t%\t\n",
            "account\t127.0.0.1\tsokmo:0193f2a1-7c4d-2\n",
            // Somebody added an account of their own beside the site's.
            &format!("{own}account\t%\tmine\n"),
            "ERROR",
        ] {
            assert_eq!(read(foreign), Found::Foreign, "{foreign}");
        }
    }

    #[test]
    fn the_facts_have_the_form_that_the_panel_reads() {
        let answer = "{\"version\": 9, \"release\": \"9.7\", \"bytes\": 98304, \"connections\": 1, \"tables\": 2}\n\
                      {\"name\": \"users\", \"bytes\": 65536}\n{\"name\": \"a\\tb\", \"bytes\": 32768}\n";
        assert_eq!(
            read_facts(answer).unwrap(),
            r#"{"version":9,"release":"9.7","bytes":98304,"connections":1,"tables":2,"largest":[{"name":"users","bytes":65536},{"name":"a\tb","bytes":32768}]}"#
        );
        assert_eq!(read_facts(""), None);
        assert_eq!(read_facts("ERROR 1045"), None);
    }

    const JOBS: &str = "jobs\tqueue\tvarchar\njobs\treserved_at\tint\njobs\tcreated_at\tint\n";
    const FAILED: &str = "failed_jobs\tid\tbigint\nfailed_jobs\tqueue\ttext\nfailed_jobs\tpayload\tlongtext\n\
                          failed_jobs\tfailed_at\ttimestamp\n";

    #[test]
    fn a_queue_is_read_with_the_columns_of_its_framework() {
        let php = format!("{JOBS}{FAILED}failed_jobs\tuuid\tvarchar\nfailed_jobs\texception\tlongtext\n");
        let sql = queue_sql(MYSQL, "shop", &php).unwrap().unwrap();
        assert!(sql.contains("UNIX_TIMESTAMP() - MIN(") && sql.contains("COALESCE(uuid, CAST(id AS CHAR))"));
        assert!(sql.contains("LEFT(exception, 8192)"));
        let jobs = JOBS.replace("created_at\tint", "created_at\tdatetime");
        let rust = format!("{jobs}{FAILED}failed_jobs\tjob_id\tvarchar\nfailed_jobs\terror\tlongtext\n");
        let sql = queue_sql(MYSQL, "shop", &rust).unwrap().unwrap();
        assert!(sql.contains("TIMESTAMPDIFF(SECOND, MIN(") && sql.contains("CAST(job_id AS CHAR)"));
        assert!(sql.contains("LEFT(error, 8192)"));
        // Without the column nobody knows where a job came from.
        assert!(sql.contains("'connection', NULL,"));
        let from = format!("{rust}failed_jobs\tconnection\ttext\n");
        let sql = queue_sql(MYSQL, "shop", &from).unwrap().unwrap();
        assert!(sql.contains("'connection', LEFT(`connection`, 1024),"));
        assert_eq!(queue_sql(MYSQL, "shop", "").unwrap(), None);
        // The table of a job board.
        assert_eq!(queue_sql(MYSQL, "shop", "jobs\tcreated_at\tint\n").unwrap(), None);
    }

    #[test]
    fn the_failures_are_asked_with_the_columns_of_the_framework() {
        use crate::failures::Ask;

        let ask = |columns: &str, ask| reasons_sql(MARIADB, "shop", columns, ask).unwrap();
        let php = format!("{FAILED}failed_jobs\tuuid\tvarchar\nfailed_jobs\texception\tlongtext\n");
        let together = ask(&php, Ask::Together {}).unwrap();
        assert!(together.contains("COALESCE(uuid, CAST(id AS CHAR))") && together.contains("LEFT(exception, 1000)"));
        assert!(together.contains("max_statement_time") && together.contains("READ ONLY"));
        assert!(!together.contains("WHERE id") && together.contains("LIMIT 5000"));
        let each = ask(&php, Ask::Each { oldest: 4, newest: 9 }).unwrap();
        assert!(each.contains("WHERE id BETWEEN 4 AND 9 ORDER BY id ASC") && each.contains("came))), id;"));
        assert!(
            ask(&php, Ask::Error { id: 7 })
                .unwrap()
                .contains("LEFT(exception, 8192)")
        );
        // Without an error, and with a number that is no number.
        assert_eq!(ask(FAILED, Ask::Together {}), None);
        assert_eq!(ask(&php.replace("bigint", "char"), Ask::Together {}), None);
        assert!(reasons_sql(MYSQL, "a`b", &php, Ask::Together {}).is_err());
    }

    #[test]
    fn each_table_is_read_without_the_other() {
        // Without its error it is another table with this name.
        assert_eq!(queue_sql(MYSQL, "shop", FAILED).unwrap(), None);
        let jobs = queue_sql(MYSQL, "shop", &format!("{JOBS}{FAILED}")).unwrap().unwrap();
        assert!(jobs.contains("JSON_OBJECT('missing_table', 'failed_jobs')") && !jobs.contains("`failed_jobs`"));
        let failed = format!("{FAILED}failed_jobs\terror\tlongtext\n");
        let failures = queue_sql(MYSQL, "shop", &failed).unwrap().unwrap();
        assert!(failures.contains("JSON_OBJECT('missing_table', 'jobs')"));
        assert!(!failures.contains("`jobs`") && failures.contains("`failed_jobs`"));
        let jobs = queue_sql(MYSQL, "shop", JOBS).unwrap().unwrap();
        assert!(jobs.contains("JSON_OBJECT('missing_table', 'failed_jobs')"));
        assert!(jobs.contains("`jobs`") && !jobs.contains("`failed_jobs`"));
        let answer = "{\"missing_table\": \"failed_jobs\"}\n\
                      {\"queue\": \"mail\", \"pending\": 2, \"reserved\": 0, \"oldest_seconds\": 4}\n";
        let report: serde_json::Value = serde_json::from_str(&read_queue(Some(answer)).unwrap()).unwrap();
        assert_eq!(report["state"], "ready");
        assert_eq!(report["missing_tables"], serde_json::json!(["failed_jobs"]));
        assert_eq!(report["queues"][0]["pending"], 2);
    }

    #[test]
    fn the_queues_come_together_from_both_tables() {
        let answer = r#"{"queue": "mail", "pending": 2, "reserved": 1, "oldest_seconds": 40}
{"queue": "default", "failed": 1}
{"queue": "mail", "failed": 3}
{"job_id": "7", "connection": "sqs", "queue": "mail", "failed_at": "2026-12-24T05:00:00+00:00", "error": "No\nroute", "name": "SendMail"}
{"origin": {"connection": "sqs", "queue": "mail"}}
{"origin": {"connection": null, "queue": "default"}}
"#;
        let report: serde_json::Value = serde_json::from_str(&read_queue(Some(answer)).unwrap()).unwrap();
        assert_eq!(
            report,
            serde_json::json!({
                "state": "ready",
                "missing_tables": [],
                "origins": [{"connection": "sqs", "queue": "mail"}, {"connection": null, "queue": "default"}],
                "queues": [
                    {"queue": "default", "pending": 0, "reserved": 0, "failed": 1, "oldest_seconds": null},
                    {"queue": "mail", "pending": 2, "reserved": 1, "failed": 3, "oldest_seconds": 40},
                ],
                "failed": [{"job_id": "7", "connection": "sqs", "queue": "mail", "failed_at": "2026-12-24T05:00:00+00:00",
                    "error": "No\nroute", "name": "SendMail"}],
            })
        );
        let missing: serde_json::Value = serde_json::from_str(&read_queue(None).unwrap()).unwrap();
        assert_eq!(
            missing,
            serde_json::json!({"state": "missing", "missing_tables": ["jobs", "failed_jobs"], "queues": [], "failed": []})
        );
        assert_eq!(read_queue(Some("ERROR 1146")), None);
    }
}
