//! Backups of a site's database in MySQL, and tests of them.
//!
//! Nothing of a site is read or run with the rights of MySQL's root. A site can put a view in the place
//! of a table while a dump runs, and a function behind it would do what the reader may do. So each job
//! has an account of its own, that only root of the server can be: it comes over the socket and has no
//! password. For a backup it can only read the one database and run its functions. For a test it can only
//! change the copy.
//!
//! The account has the ID of the job as its name, which begins with a digit, and the copy a name that is
//! longer than a site's can be. A server runs one job at a time, so whatever is there of either kind is
//! of this job or was left by one before it, and [`clean`] removes it.

use std::io::{self, Read};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobProblem, JobStatus, JobStep, plain_line};
use sokmo_engine::laravel_php::MAX_MISSING;
use sokmo_engine::mysql::{all_tables, main_version, sizes_sql};
use sokmo_engine::restore::{Download, Restored, Space};

use super::download::{Got, Object, open};
use super::restore::{RESERVE, Tell, check, feed, free, temporary, terminate, wait};
use super::script::{Script, release, version};
use crate::database::{DATA, ask, ask_as, sites};
use crate::host::Host;

/// SQL as text with gzip grows about this much, with its indexes.
const GROWTH: u64 = 8;
/// The longest that MySQL may take to count, in seconds. The job has its own limit.
const COUNTING: &str = "21600";
/// What a dump says about itself is in its first lines.
const HEAD: u64 = 64 * 1024;
const MARK: &str = "sokmo:job";

pub struct Mysql<'a, H> {
    pub host: &'a H,
    /// The folder of the programs.
    pub bin: &'a str,
    pub id: &'a str,
    pub database: &'a DatabaseIdentity,
}

/// What a backup says about the database.
#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub release: String,
    /// See [`JobStatus::unsteady`].
    pub unsteady: Vec<String>,
}

fn account(id: &str) -> String {
    id.replace('-', "")
}

fn is_account(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Removes the accounts and copies of every job that is over, and closes what still works in them.
pub fn clean(host: &impl Host) -> Result<()> {
    let left = format!(
        "SELECT 'account', user FROM mysql.user WHERE host = 'localhost'
    AND JSON_UNQUOTE(JSON_EXTRACT(user_attributes, '$.metadata.comment')) = '{MARK}'
UNION ALL
SELECT 'copy', schema_name FROM information_schema.schemata WHERE schema_name LIKE 'sokmo\\_restore\\_%';
"
    );
    let left = ask(host, &left).context("MySQL does not answer")?;
    let of = |kind: &str| -> Vec<&str> {
        left.lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(found, name)| {
                *found == kind && is_account(name.strip_prefix(temporary("").as_str()).unwrap_or(name))
            })
            .map(|(_, name)| name)
            .collect()
    };
    let (accounts, copies) = (of("account"), of("copy"));
    if !accounts.is_empty() {
        let lock: String = accounts
            .iter()
            .map(|name| format!("ALTER USER IF EXISTS '{name}'@'localhost' ACCOUNT LOCK;\n"))
            .collect();
        ask(host, &lock)?;
        // MySQL goes on with a statement after the program that asked for it is gone, and it does not
        // remove a database that is in use.
        let names = accounts
            .iter()
            .map(|name| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let open = format!("SELECT id FROM information_schema.processlist WHERE user IN ({names});\n");
        sites::disconnect(host, DatabaseKind::Mysql, &open)?;
    }
    let drop: String = copies
        .iter()
        .map(|name| format!("DROP DATABASE IF EXISTS `{name}`;\n"))
        .chain(
            accounts
                .iter()
                .map(|name| format!("DROP USER IF EXISTS '{name}'@'localhost';\n")),
        )
        .collect();
    if !drop.is_empty() {
        ask(host, &drop).context("MySQL could not remove what a job left")?;
    }
    Ok(())
}

impl<H: Host> Mysql<'_, H> {
    /// The account for this job, with these rights.
    fn admit(&self, before: &str, grants: &str) -> Result<()> {
        clean(self.host)?;
        let account = account(self.id);
        ensure!(is_account(&account), "Invalid job ID");
        let sql = format!(
            "{before}CREATE USER '{account}'@'localhost' IDENTIFIED WITH auth_socket AS 'root' COMMENT '{MARK}';\n{grants}"
        );
        ask(self.host, &sql).context("MySQL did not make the account of the job")?;
        Ok(())
    }

    /// Makes the account that reads for the dump.
    pub fn prepare(&self) -> Result<Source> {
        let name = &self.database.name;
        let release = version(&ask(self.host, "SELECT VERSION();")?).context("Unexpected version")?;
        // MySQL gives the same moment of every table only for InnoDB.
        let unsteady = format!(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = '{name}'
    AND table_type = 'BASE TABLE' AND engine <> 'InnoDB' ORDER BY table_name LIMIT {MAX_MISSING};\n"
        );
        let unsteady = ask(self.host, &unsteady)?.lines().map(plain_line).collect();
        let (tables, account) = (all_tables(name), account(self.id));
        // MySQL shows a view only to who may run the functions in it, and how a routine is made only with
        // the last one.
        self.admit(
            "",
            &format!(
                "GRANT SELECT, SHOW VIEW, EXECUTE, TRIGGER, EVENT ON {tables} TO '{account}'@'localhost';
GRANT SHOW_ROUTINE ON *.* TO '{account}'@'localhost';
"
            ),
        )?;
        Ok(Source { release, unsteady })
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(format!("{}/{program}", self.bin));
        command
            // Must come first. Without it, files of root could change what this does.
            .args(["--no-defaults", "--protocol=socket"])
            .arg(format!("--user={}", account(self.id)))
            .args(["--default-character-set=utf8mb4", "--max-allowed-packet=1G"])
            .env_clear()
            .env("LC_ALL", "C");
        command
    }

    /// Reads all tables as they were at one moment and locks none, one row at a time.
    pub fn mysqldump(&self) -> Command {
        let mut command = self.command("mysqldump");
        command
            .args(["--single-transaction", "--skip-lock-tables", "--quick"])
            .args(["--routines", "--triggers", "--events"])
            // Both ask for rights on the whole server, and the file is for any other one.
            .args(["--no-tablespaces", "--set-gtid-purged=OFF"])
            .arg(&self.database.name);
        command
    }

    fn mysql(&self) -> Command {
        let mut command = self.command("mysql");
        command
            // `--binary-mode` also turns off the commands of the program itself, such as the one that
            // runs another program.
            .args(["--batch", "--binary-mode", "--local-infile=0", "--skip-reconnect"])
            .arg(format!("--database={}", temporary(self.id)));
        command
    }

    /// Reads a backup into a copy, counts what is there and removes it again.
    pub fn test(&self, status: &mut JobStatus, download: &Download, tell: Tell<'_>) -> Result<Option<JobProblem>> {
        let got = Got::default();
        self.pour(status, Object::new(download, &got), &got, download, tell)
    }

    fn pour(
        &self,
        status: &mut JobStatus,
        object: Object<'_>,
        got: &Got,
        download: &Download,
        tell: Tell<'_>,
    ) -> Result<Option<JobProblem>> {
        let damaged = || Ok(Some(got.problem.get().unwrap_or(JobProblem::BackupDamaged)));
        let mut unpacked = GzDecoder::new(check!(open(object, download.key().context("no key")?)));
        let mut head = Vec::new();
        if unpacked.by_ref().take(HEAD).read_to_end(&mut head).is_err() {
            return damaged();
        }
        let Some(release) = release(&head) else {
            return damaged();
        };
        let here = version(&ask(self.host, "SELECT VERSION();")?).context("Unexpected version")?;
        let newer = main_version(&release) > main_version(&here);
        status.release = Some(release);
        if newer {
            return Ok(Some(JobProblem::OlderPostgres));
        }
        if let Some(space) = self.short_of(download.bytes)? {
            status.space = Some(space);
            return Ok(Some(JobProblem::DiskSpace));
        }

        status.step = JobStep::RestoringData;
        tell(status)?;
        self.make_copy()?;
        let mut child = self
            .mysql()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut script = Script::try_out(child.stdin.take().context("no input")?);
        let fed = feed(self.host, &mut script, &head, &mut unpacked, status, got, DATA, tell);
        let (whole, tables) = (script.whole(), script.tables());
        // Its end is what ends `mysql`.
        let _ = script.finish();
        drop(script);
        let problem = match fed {
            Ok(None) => wait(self.host, child, status, DATA, tell)?,
            other => {
                terminate(&mut child)?;
                other?
            }
        };
        if problem.is_some() {
            return Ok(problem);
        }
        // gzip checks its own sum at its end, and age says that nothing is missing after it.
        let rest = io::copy(&mut unpacked, &mut io::sink());
        if !whole || rest.is_err() || io::copy(&mut unpacked.into_inner(), &mut io::sink()).is_err() {
            return damaged();
        }

        status.step = JobStep::CountingRows;
        tell(status)?;
        let restored = check!(self.count(tables)?);
        clean(self.host)?;
        status.restored = Some(restored);
        Ok(None)
    }

    /// The numbers when there is no room for a second copy.
    fn short_of(&self, compressed: u64) -> Result<Option<Space>> {
        let sizes = ask(
            self.host,
            &sizes_sql(&[&self.database.name]).map_err(anyhow::Error::msg)?,
        )?;
        let live: u64 = sizes.split_whitespace().nth(1).context("no size")?.parse()?;
        let needed = live.max(compressed.saturating_mul(GROWTH)).saturating_add(RESERVE);
        let free = free(self.host, DATA)?;
        Ok((free < needed).then_some(Space { needed, free }))
    }

    /// An empty database, and an account that has it and nothing else. It may not make events: MySQL
    /// would run them.
    fn make_copy(&self) -> Result<()> {
        let (name, account) = (temporary(self.id), account(self.id));
        self.admit(
            &format!("CREATE DATABASE `{name}` CHARACTER SET utf8mb4;\n"),
            &format!(
                "GRANT SELECT, INSERT, UPDATE, DELETE, CREATE, DROP, REFERENCES, INDEX, ALTER, CREATE TEMPORARY TABLES,
    LOCK TABLES, CREATE VIEW, SHOW VIEW, CREATE ROUTINE, ALTER ROUTINE, EXECUTE, TRIGGER
    ON {} TO '{account}'@'localhost';
",
                all_tables(&name)
            ),
        )
    }

    /// Reads every table once, with the rights of the job: the names come from the backup.
    fn count(&self, expected: usize) -> Result<Result<Restored, JobProblem>> {
        let (name, account) = (temporary(self.id), account(self.id));
        let run = |sql: &str| ask_as(self.host, &account, sql, COUNTING, &["--raw"]);
        // MySQL writes the questions itself. They go back as one text, whatever a name holds.
        let questions = run(&format!(
            "SELECT CONCAT('SELECT COUNT(*) FROM `{name}`.`', REPLACE(table_name, '`', '``'), '`;')
    FROM information_schema.tables WHERE table_schema = '{name}' AND table_type = 'BASE TABLE';
"
        ))?;
        // With more than one, a count takes the processor from the sites.
        let counts = run(&format!("SET SESSION innodb_parallel_read_threads = 1;\n{questions}"))?;
        let counts = counts
            .lines()
            .map(|line| line.trim().parse::<u64>())
            .collect::<Result<Vec<_>, _>>()?;
        if counts.len() != expected {
            return Ok(Err(JobProblem::RestoreIncomplete));
        }
        let bytes = ask(
            self.host,
            &format!(
                "SELECT CAST(COALESCE(SUM(file_size), 0) AS UNSIGNED) FROM information_schema.innodb_tablespaces
    WHERE name LIKE '{}/%';
",
                name.replace('_', "\\_")
            ),
        )?;
        Ok(Ok(Restored {
            tables: counts.len().try_into()?,
            rows: counts.iter().sum(),
            bytes: bytes.trim().parse()?,
        }))
    }
}

#[cfg(test)]
mod real;
#[cfg(test)]
mod tests;
