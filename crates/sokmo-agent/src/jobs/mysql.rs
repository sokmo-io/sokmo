//! Backups of a site's database in MySQL or MariaDB, and tests of them.
//!
//! Nothing of a site is read or run with the rights of the program's root. A site can put a view in the place
//! of a table while a dump runs, and a function behind it would do what the reader may do. So each job
//! has an account of its own, that only root of the server can be: it comes over the socket and has no
//! password. For a backup it can only read the one database and run its functions. For a test it can only
//! change the copy.
//!
//! The account has the ID of the job as its name, which begins with a digit, and the copy a name that is
//! longer than a site's can be. A server runs one job at a time. The marked account is made first and
//! removed last, so [`clean`] can tell a job's copy from another database with a similar name.

use std::io::{self, Read};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobLimits, JobProblem, JobStatus, JobStep, plain_line};
use sokmo_engine::laravel_php::MAX_MISSING;
use sokmo_engine::mysql::{all_tables, fresh_sizes, main_version, sizes_sql};
use sokmo_engine::restore::{Download, Restored, Space};

use super::Cleanup;
use super::download::{Got, Object, open};
use super::restore::{COUNTING, RESERVE, Tell, check, feed, free, send, temporary};
use super::script::{Script, release, version};
use super::sweep::read_problem;
use crate::database::program::Program;
use crate::database::{BUSY, DATA, ask, ask_as, sites};
use crate::host::Host;

/// SQL as text with gzip grows about this much, with its indexes.
const GROWTH: u64 = 8;
/// What a dump says about itself is in its first lines.
const HEAD: u64 = 64 * 1024;
const MARK: &str = "sokmo:job";
/// The second kind is only in MariaDB: tables that keep what was in them before.
const TABLES: &str = "'BASE TABLE', 'SYSTEM VERSIONED'";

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

/// Whether this job left its account or its copy.
pub fn left(host: &impl Host, id: &str) -> Result<bool> {
    let (account, copy) = (account(id), temporary(id));
    let sql = format!(
        "SELECT (SELECT COUNT(*) FROM mysql.user WHERE user = '{account}')
    + (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{copy}');\n"
    );
    Ok(crate::database::look(host, &sql)?.trim() != "0")
}

/// Removes the accounts and copies of every job that is over, and closes what still works in them.
pub fn clean(host: &impl Host, program: DatabaseKind) -> Result<()> {
    clean_with(host, program, Cleanup::Unit)
}

pub(super) fn clean_with(host: &impl Host, program: DatabaseKind, cleanup: Cleanup) -> Result<()> {
    clean_before(host, program, cleanup, None)
}

fn clean_before(host: &impl Host, program: DatabaseKind, cleanup: Cleanup, next: Option<&str>) -> Result<()> {
    let ask = |sql: &str| crate::database::ask_for(host, sql, &cleanup.seconds()?);
    // MariaDB has no comments on accounts. There the mark is a second way in, which nobody can use.
    let accounts = if program == DatabaseKind::Mariadb {
        format!(
            "SELECT 'account', user FROM mysql.global_priv WHERE host = 'localhost'
    AND JSON_VALUE(priv, '$.authentication_string') = '{MARK}'"
        )
    } else {
        format!(
            "SELECT 'account', user FROM mysql.user WHERE host = 'localhost'
    AND JSON_UNQUOTE(JSON_EXTRACT(user_attributes, '$.metadata.comment')) = '{MARK}'"
        )
    };
    let left = format!(
        "{accounts}
UNION ALL
SELECT 'copy', schema_name FROM information_schema.schemata WHERE schema_name LIKE 'sokmo\\_restore\\_%';
"
    );
    let name = program.name();
    let left = ask(&left).with_context(|| format!("{name} does not answer"))?;
    // Even a dump would give an existing database a marked account of its own.
    if let Some(id) = next {
        let own = format!("copy\t{}", temporary(id));
        ensure!(!left.lines().any(|line| line == own), JobProblem::ForeignDatabase);
    }
    let accounts: Vec<_> = left
        .lines()
        .filter_map(|line| line.strip_prefix("account\t"))
        .filter(|name| is_account(name))
        .collect();
    if !accounts.is_empty() {
        let lock: String = accounts
            .iter()
            .map(|name| format!("ALTER USER IF EXISTS '{name}'@'localhost' ACCOUNT LOCK;\n"))
            .collect();
        ask(&lock)?;
        // A statement goes on after the program that asked for it is gone, and a database that is in use
        // is not removed.
        let names = accounts
            .iter()
            .map(|name| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let open = format!("SELECT id FROM information_schema.processlist WHERE user IN ({names});\n");
        sites::disconnect_with(host, program, &open, ask)?;
    }
    // Also for an account without a copy: one that was asked for can come after the list was read.
    let drop: String = accounts
        .iter()
        .map(|account| format!("DROP DATABASE IF EXISTS `{}`;\n", temporary(account)))
        .chain(
            accounts
                .iter()
                .map(|name| format!("DROP USER IF EXISTS '{name}'@'localhost';\n")),
        )
        .collect();
    if !drop.is_empty() {
        ask(&drop).with_context(|| format!("{name} could not remove what a job left"))?;
    }
    Ok(())
}

impl<H: Host> Mysql<'_, H> {
    fn mariadb(&self) -> bool {
        self.database.kind == DatabaseKind::Mariadb
    }

    fn version(&self) -> Result<String> {
        version(self.database.kind, &ask(self.host, "SELECT VERSION();")?).context("Unexpected version")
    }

    /// The account for this job, with these rights.
    fn admit(&self, grants: &str) -> Result<()> {
        let account = account(self.id);
        ensure!(is_account(&account), "Invalid job ID");
        clean_before(self.host, self.database.kind, Cleanup::Unit, Some(self.id))?;
        let identity = if self.mariadb() {
            format!("IDENTIFIED VIA unix_socket AS 'root' OR unix_socket AS '{MARK}'")
        } else {
            format!("IDENTIFIED WITH auth_socket AS 'root' COMMENT '{MARK}'")
        };
        let sql = format!("CREATE USER '{account}'@'localhost' {identity};\n{grants}");
        let name = self.database.kind.name();
        ask(self.host, &sql).with_context(|| format!("{name} did not make the account of the job"))?;
        Ok(())
    }

    /// Makes the account that reads for the dump.
    pub fn prepare(&self) -> Result<Source> {
        let name = &self.database.name;
        let release = self.version()?;
        // The same moment of every table is possible only with InnoDB.
        let unsteady = format!(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = '{name}'
    AND table_type IN ({TABLES}) AND engine <> 'InnoDB' ORDER BY table_name LIMIT {MAX_MISSING};\n"
        );
        let unsteady = ask(self.host, &unsteady)?.lines().map(plain_line).collect();
        let (tables, account) = (all_tables(name), account(self.id));
        // A view is shown only to who may run the functions in it, and how a routine is made only with the
        // last one. MariaDB has that right for one database.
        let rights = "SELECT, SHOW VIEW, EXECUTE, TRIGGER, EVENT";
        let grants = if self.mariadb() {
            format!("GRANT {rights}, SHOW CREATE ROUTINE ON {tables} TO '{account}'@'localhost';\n")
        } else {
            format!(
                "GRANT {rights} ON {tables} TO '{account}'@'localhost';
GRANT SHOW_ROUTINE ON *.* TO '{account}'@'localhost';
"
            )
        };
        self.admit(&grants)?;
        Ok(Source { release, unsteady })
    }

    fn command(&self, program: &Program, name: &str) -> Command {
        let mut command = Command::new(format!("{}/{name}", self.bin));
        command
            // Must come first. Without it, files of root could change what this does.
            .args(["--no-defaults", "--protocol=socket"])
            .arg(format!("--user={}", account(self.id)))
            .args(["--default-character-set=utf8mb4", "--max-allowed-packet=1G"])
            .args(program.socket_options)
            .env_clear()
            .env("LC_ALL", "C");
        command
    }

    fn allow_slow_reader(&self) -> Result<()> {
        let seconds = JobLimits::STREAMED_DUMP.seconds;
        let current = ask(self.host, "SELECT @@GLOBAL.net_write_timeout;")?;
        if current.trim().parse::<u32>()? < seconds {
            // Leave it raised so another dump starting now inherits the longer wait too.
            ask(self.host, &format!("SET GLOBAL net_write_timeout = {seconds};"))?;
        }
        Ok(())
    }

    /// Reads all tables as they were at one moment and locks none, one row at a time.
    pub fn dump(&self) -> Result<Command> {
        let program = Program::of(self.database.kind)?;
        if self.mariadb() {
            // The dump can do without it. Only a slow upload is then a risk.
            let _ = self.allow_slow_reader();
        }
        let mut command = self.command(program, program.dump);
        command
            .args(["--single-transaction", "--skip-lock-tables", "--quick"])
            .args(["--routines", "--triggers", "--events"])
            // Like the next one, it asks for rights on the whole server, and the file is for any other one.
            .arg("--no-tablespaces");
        // Without it, a table that keeps what was in it before would come back without that.
        command.arg(if self.mariadb() {
            "--dump-history"
        } else {
            "--set-gtid-purged=OFF"
        });
        command.arg(&self.database.name);
        Ok(command)
    }

    fn client(&self) -> Result<Command> {
        let program = Program::of(self.database.kind)?;
        let mut command = self.command(program, program.kind.key());
        command
            // `--binary-mode` also turns off the commands of the program itself, such as the one that
            // runs another program.
            .args(["--batch", "--binary-mode", "--local-infile=0", "--skip-reconnect"]);
        if self.mariadb() {
            // Says the same in one more way. And its errors would show the row that they are about.
            command.args(["--sandbox", "--skip-print-query-on-error"]);
        }
        command.arg(format!("--database={}", temporary(self.id)));
        Ok(command)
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
        let Some(release) = release(self.database.kind, &head) else {
            return damaged();
        };
        let here = self.version().context(JobProblem::DatabaseUnavailable)?;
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
        if let Some(problem) = super::problem(self.make_copy())? {
            return Ok(Some(problem));
        }
        let child = self
            .client()?
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let (mut whole, mut tables) = (false, 0);
        let problem = feed(self.host, child, status, got, DATA, tell, |stdin| {
            let mut script = Script::try_out(stdin);
            send(&mut script, &head, &mut unpacked, got)?;
            (whole, tables) = (script.whole(), script.tables());
            script.finish()?;
            Ok(())
        })?;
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
        clean(self.host, self.database.kind)?;
        status.restored = Some(restored);
        Ok(None)
    }

    /// The numbers when there is no room for a second copy.
    fn short_of(&self, compressed: u64) -> Result<Option<Space>> {
        let why = || read_problem(self.host, self.database);
        let sizes = ask(
            self.host,
            &sizes_sql(self.database.kind, &[&self.database.name]).map_err(anyhow::Error::msg)?,
        )
        .with_context(why)?;
        let live: u64 = sizes
            .split_whitespace()
            .nth(1)
            .and_then(|size| size.parse().ok())
            .with_context(why)?;
        let needed = live.max(compressed.saturating_mul(GROWTH)).saturating_add(RESERVE);
        let free = free(self.host, DATA)?;
        Ok((free < needed).then_some(Space { needed, free }))
    }

    /// An empty database, and an account that has it and nothing else. It may not make events: they
    /// would run.
    fn make_copy(&self) -> Result<()> {
        let (name, account) = (temporary(self.id), account(self.id));
        self.admit(&format!(
            "GRANT SELECT, INSERT, UPDATE, DELETE, CREATE, DROP, REFERENCES, INDEX, ALTER, CREATE TEMPORARY TABLES,
    LOCK TABLES, CREATE VIEW, SHOW VIEW, CREATE ROUTINE, ALTER ROUTINE, EXECUTE, TRIGGER
    ON {} TO '{account}'@'localhost';
CREATE DATABASE `{name}` CHARACTER SET utf8mb4;
",
            all_tables(&name)
        ))
        .map_err(|error| {
            error
                .downcast::<JobProblem>()
                .unwrap_or(JobProblem::DatabaseSetupFailed)
        })?;
        ask_as(self.host, &account, "SELECT 1;", BUSY, &[&format!("--database={name}")])
            .context(JobProblem::DatabaseSetupFailed)?;
        Ok(())
    }

    /// Reads every table once, with the rights of the job: the names come from the backup.
    fn count(&self, expected: usize) -> Result<Result<Restored, JobProblem>> {
        let (name, account) = (temporary(self.id), account(self.id));
        let unavailable = JobProblem::DatabaseUnavailable;
        let run = |sql: &str| ask_as(self.host, &account, sql, COUNTING, &["--raw"]).context(unavailable);
        // The program writes the questions itself. They go back as one text, whatever a name holds.
        let questions = run(&format!(
            "SELECT CONCAT('SELECT COUNT(*) FROM `{name}`.`', REPLACE(table_name, '`', '``'), '`;')
    FROM information_schema.tables WHERE table_schema = '{name}' AND table_type IN ({TABLES});
"
        ))?;
        // With more than one, a count takes the processor from the sites. MariaDB has never more.
        let one = if self.mariadb() {
            ""
        } else {
            "SET SESSION innodb_parallel_read_threads = 1;\n"
        };
        let counts = run(&format!("{one}{questions}"))?;
        let counts = counts
            .lines()
            .map(|line| line.trim().parse::<u64>())
            .collect::<Result<Vec<_>, _>>()
            .context(unavailable)?;
        if counts.len() != expected {
            return Ok(Err(JobProblem::RestoreIncomplete));
        }
        let files = if self.mariadb() {
            "innodb_sys_tablespaces"
        } else {
            "innodb_tablespaces"
        };
        let bytes = ask(
            self.host,
            &format!(
                "{}SELECT CAST(COALESCE(SUM(file_size), 0)
    + (SELECT COALESCE(SUM(data_length + index_length), 0) FROM information_schema.tables
        WHERE table_schema = '{name}' AND engine NOT IN ('InnoDB', 'MEMORY')) AS UNSIGNED)
    FROM information_schema.{files}
    WHERE name LIKE '{}/%';
",
                fresh_sizes(self.database.kind),
                name.replace('_', "\\_")
            ),
        )
        .context(unavailable)?;
        Ok(Ok(Restored {
            tables: counts.len().try_into()?,
            rows: counts.iter().sum(),
            bytes: bytes.trim().parse().context(unavailable)?,
        }))
    }
}

#[cfg(test)]
mod real;
#[cfg(test)]
mod tests;
