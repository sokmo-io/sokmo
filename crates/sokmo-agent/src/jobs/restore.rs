//! Restores a backup into a new database, and changes databases over.
//!
//! The site's database is only read until [`Restore::switch`], which renames two databases in one
//! transaction. Everything a restore makes carries the job's ID until it is complete, so
//! [`clean`] finds it again after a kill or a server restart.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::copies::{Cleared, temporary_name, unfinished_mark};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobProblem, JobStatus, JobStep};
use sokmo_engine::laravel_php::MAX_MISSING;
use sokmo_engine::restore::{Download, Restored, Space};

use super::download::{Got, Object, Plain, open};
use super::sweep::read_problem;
use super::{Cleanup, PROGRESS};
use crate::copies::{FINISHED, Unfinished, working_sql};
use crate::database::BUSY;
use crate::host::Host;
use crate::logins;
use crate::remote_db::{query, query_for, random, safely, signed_in};

/// Far more than the list of a very large database.
const LIST_LIMIT: usize = 64 * 1024 * 1024;
/// Room that the database program and the rest of the server keep.
pub const RESERVE: u64 = 512 * 1024 * 1024;
/// A compressed dump grows about this much, with its indexes.
const GROWTH: u64 = 4;
const SIZE_SECONDS: &str = "600";
/// A full scan can take hours. The job has its own limit.
pub(super) const COUNTING: &str = "21600";
const SWITCH_TRIES: usize = 3;
/// The end of a `CREATE DATABASE` for `\gexec`: like the database in the row `d` of `pg_database`, whatever the cluster
/// has. The names of two columns depend on the version (`daticulocale` until 16, `daticurules` from 16), so they are
/// read as JSON. `ops/restore.sh` has the same.
const LIKE_THIS_ONE: &str = "format(' TEMPLATE template0 ENCODING %L LC_COLLATE %L LC_CTYPE %L', \
    pg_encoding_to_char(encoding), datcollate, datctype) || CASE datlocprovider \
    WHEN 'i' THEN ' LOCALE_PROVIDER icu ICU_LOCALE ' \
    || quote_literal(coalesce(to_jsonb(d)->>'datlocale', to_jsonb(d)->>'daticulocale')) \
    || coalesce(' ICU_RULES ' || quote_literal(to_jsonb(d)->>'daticurules'), '') \
    WHEN 'b' THEN ' LOCALE_PROVIDER builtin BUILTIN_LOCALE ' || quote_literal(to_jsonb(d)->>'datlocale') \
    ELSE ' LOCALE_PROVIDER libc' END";

/// The PostgreSQL programs and how to reach them.
pub struct Programs {
    /// What runs a program as `postgres`.
    pub prefix: Vec<String>,
    /// The folder of the server's own major version.
    pub bin: String,
    pub host: String,
    pub port: u16,
}

impl Programs {
    pub fn of(version: &str) -> Self {
        Self {
            prefix: ["/usr/sbin/runuser", "-u", "postgres", "--"].map(Into::into).into(),
            bin: format!("/usr/lib/postgresql/{version}/bin"),
            host: "127.0.0.1".into(),
            port: 5432,
        }
    }

    fn command(&self, program: &str) -> Command {
        let program = format!("{}/{program}", self.bin);
        let mut command = match self.prefix.split_first() {
            Some((first, rest)) => {
                let mut command = Command::new(first);
                command.args(rest).arg(program);
                command
            }
            None => Command::new(program),
        };
        command.env("LC_ALL", "C");
        command
    }
}

pub struct Restore<'a, H> {
    pub host: &'a H,
    pub programs: Programs,
    pub version: u16,
    pub id: &'a str,
    pub database: &'a DatabaseIdentity,
}

struct SwitchOids {
    live: u32,
    copy: u32,
}

/// What the start of a dump says about the rest.
#[derive(Debug, Default, PartialEq, Eq)]
struct Contents {
    /// The major version it comes from.
    postgres: Option<u16>,
    tables: usize,
    extensions: Vec<String>,
}

pub type Tell<'t> = &'t mut dyn FnMut(&mut JobStatus) -> Result<()>;

/// Ends the restore with a reason.
macro_rules! check {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(problem) => return Ok(Some(problem)),
        }
    };
}
pub(super) use check;

impl<H: Host> Restore<'_, H> {
    pub fn run(
        &self,
        status: &mut JobStatus,
        download: &Download,
        keep_as: Option<&str>,
        tell: Tell<'_>,
    ) -> Result<Option<JobProblem>> {
        let got = Got::default();
        self.pour(status, Object::new(download, &got), &got, download, keep_as, tell)
    }

    fn pour(
        &self,
        status: &mut JobStatus,
        object: Object<'_>,
        got: &Got,
        download: &Download,
        keep_as: Option<&str>,
        tell: Tell<'_>,
    ) -> Result<Option<JobProblem>> {
        let mut plain = check!(open(object, download.key().context("no key")?));
        let (head, list) = match self.read_list(&mut plain)? {
            Ok(read) => read,
            Err(problem) => return Ok(Some(got.problem.get().unwrap_or(problem))),
        };
        let contents = contents(&list);
        status.postgres = contents.postgres;
        if contents.postgres.is_some_and(|version| version > self.version) {
            return Ok(Some(JobProblem::OlderPostgres));
        }
        let (problem, special) = self.extensions(&contents.extensions, status)?;
        if problem.is_some() {
            return Ok(problem);
        }
        let unavailable = JobProblem::DatabaseUnavailable;
        let folder = query_for(self.host, BUSY, "postgres", "SHOW data_directory;").context(unavailable)?;
        let folder = folder.trim();
        if let Some(space) = self.short_of(folder, download.bytes)? {
            status.space = Some(space);
            return Ok(Some(JobProblem::DiskSpace));
        }

        status.step = JobStep::RestoringData;
        tell(status)?;
        let password = self.create(&special)?;
        let child = self.pg_restore(&password, &list, &special)?;
        let problem = feed(self.host, child, status, got, folder, tell, |stdin| {
            send(stdin, &head, &mut plain, got)
        })?;
        if problem.is_some() {
            return Ok(problem);
        }
        // Only the end of the file proves that it is whole.
        if std::io::copy(&mut plain, &mut std::io::sink()).is_err() {
            return Ok(Some(got.problem.get().unwrap_or(JobProblem::BackupDamaged)));
        }

        status.step = JobStep::CountingRows;
        tell(status)?;
        let restored = check!(self.count(&contents, &password).context(unavailable)?);
        self.complete(keep_as)?;
        status.restored = Some(restored);
        Ok(None)
    }

    /// Lets `pg_restore` read the start of the dump until it has the list. Returns both: the start
    /// is needed again for the restore.
    fn read_list(&self, plain: &mut Plain<'_>) -> Result<Result<(Vec<u8>, String), JobProblem>> {
        let mut child = self
            .programs
            .command("pg_restore")
            .arg("--list")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().context("no input")?;
        let list = collect(child.stdout.take().context("no output")?, LIST_LIMIT);
        let said = collect(child.stderr.take().context("no messages")?, 4096);
        let mut head = Vec::new();
        let mut buffer = vec![0; 64 * 1024];
        let broken = loop {
            let Ok(read) = plain.read(&mut buffer) else { break true };
            head.extend_from_slice(&buffer[..read]);
            // It has the whole list and reads no further.
            if read == 0 || stdin.write_all(&buffer[..read]).is_err() || head.len() >= LIST_LIMIT {
                break false;
            }
        };
        drop(stdin);
        let ended = child.wait()?;
        let list = list.join().unwrap_or_default();
        // "unsupported version (1.16) in file header": a newer pg_dump wrote a kind of file that this one
        // does not know.
        let newer = said.join().unwrap_or_default().contains("unsupported version");
        Ok(match (ended.success(), broken) {
            _ if runuser_failed(ended) => Err(JobProblem::DatabaseUnavailable),
            (true, false) => Ok((head, list)),
            (false, false) if newer => Err(JobProblem::OlderPostgres),
            _ => Err(JobProblem::BackupDamaged),
        })
    }

    /// Whether the server has what the dump needs. Returns the extensions that only a superuser may
    /// add. The site's own database must have them already: a dump alone is no reason to add one.
    fn extensions(&self, wanted: &[String], status: &mut JobStatus) -> Result<(Option<JobProblem>, Vec<String>)> {
        if !wanted.iter().all(|name| is_extension(name)) {
            return Ok((Some(JobProblem::BackupDamaged), Vec::new()));
        }
        let trusted = "SELECT name || ' ' || bool_or(trusted) FROM pg_available_extension_versions GROUP BY name;";
        let trusted = query_for(self.host, BUSY, "postgres", trusted).context(JobProblem::DatabaseUnavailable)?;
        let sql = "SELECT extname FROM pg_catalog.pg_extension;";
        let live = query_for(self.host, BUSY, &self.database.name, sql)
            .with_context(|| read_problem(self.host, self.database))?;
        if live.trim().is_empty() && read_problem(self.host, self.database) == JobProblem::DatabaseMissing {
            return Err(JobProblem::DatabaseMissing.into());
        }
        let find = |name: &str| {
            trusted
                .lines()
                .filter_map(|line| line.trim().split_once(' '))
                .find(|(known, _)| *known == name)
        };
        let some = |keep: &dyn Fn(&str) -> bool| -> Vec<String> {
            wanted.iter().filter(|name| keep(name.as_str())).cloned().collect()
        };
        let missing = some(&|name| find(name).is_none());
        let special = some(&|name| find(name).is_some_and(|(_, trusted)| trusted != "true"));
        let refused: Vec<_> = special
            .iter()
            .filter(|name| !live.lines().any(|known| known.trim() == name.as_str()))
            .cloned()
            .collect();
        for (mut names, problem) in [
            (missing, JobProblem::MissingDatabaseExtensions),
            (refused, JobProblem::ExtensionsNotAllowed),
        ] {
            if !names.is_empty() {
                names.truncate(MAX_MISSING);
                status.missing = names;
                return Ok((Some(problem), Vec::new()));
            }
        }
        Ok((None, special))
    }

    /// The numbers when there is no room for a second copy.
    fn short_of(&self, folder: &str, compressed: u64) -> Result<Option<Space>> {
        let sizes = format!(
            "SELECT pg_database_size('{}'); \
             SELECT greatest(0, pg_size_bytes(current_setting('max_wal_size')) \
                 - (SELECT coalesce(sum(size), 0) FROM pg_ls_waldir()))::bigint;",
            self.database.name
        );
        let why = || read_problem(self.host, self.database);
        let sizes = query_for(self.host, SIZE_SECONDS, "postgres", &sizes).with_context(why)?;
        let mut sizes = sizes.lines().map(|line| line.trim().parse::<u64>().ok());
        let live = sizes.next().flatten().with_context(why)?;
        let log = sizes.next().flatten().with_context(why)?;
        let data = live.max(compressed.saturating_mul(GROWTH));
        let needed = data.saturating_add(log.min(data)).saturating_add(RESERVE);
        let free = free(self.host, folder)?;
        Ok((free < needed).then_some(Space { needed, free }))
    }

    /// Makes the empty database, and a login that has the rights of the site's role and no more.
    /// With a superuser's login, SQL inside a dump could become superuser too. The rows of the site's own tables that
    /// it hides from itself still count.
    ///
    /// It takes the place of the site's database, so it has the encoding and the locale of that one and not of the
    /// server. A database that never checked its text can hold some that is not UTF-8, and its backup still has to come
    /// back.
    fn create(&self, special: &[String]) -> Result<String> {
        const SETUP_SECONDS: &str = "60";
        let setup = JobProblem::DatabaseSetupFailed;
        clean(self.host, self.id, Cleanup::Work).context(setup)?;
        let password = random().context(setup)?;
        let (name, site) = (temporary(self.id), &self.database.name);
        let sql = format!(
            r#"{}BEGIN;
CREATE ROLE "{name}" LOGIN PASSWORD '{password}' CONNECTION LIMIT 5 BYPASSRLS IN ROLE "{site}";
ALTER ROLE "{name}" SET lc_messages = 'C';
COMMENT ON ROLE "{name}" IS '{mark}';
COMMIT;
SELECT 'CREATE DATABASE "{name}"' || {LIKE_THIS_ONE} FROM pg_database d WHERE datname = '{site}' \gexec
COMMENT ON DATABASE "{name}" IS '{mark}';
REVOKE ALL ON DATABASE "{name}" FROM PUBLIC;
"#,
            named(self.id),
            mark = unfinished_mark(&self.database.owner, self.id),
        );
        query_for(self.host, SETUP_SECONDS, "postgres", &sql).context(setup)?;
        // The superuser adds these, so the site gets the database only after them. They go where `CREATE EXTENSION`
        // puts one that has no place of its own.
        let special: String = special
            .iter()
            .map(|extension| format!("CREATE EXTENSION \"{extension}\";\n"))
            .collect();
        let sql = format!(
            "SET search_path = public;\n{special}RESET search_path;\n\
             ALTER DATABASE \"{name}\" OWNER TO \"{site}\";\nGRANT ALL ON DATABASE \"{name}\" TO \"{site}\";\n"
        );
        query_for(self.host, SETUP_SECONDS, &name, &sql).context(setup)?;
        let login = signed_in(self.programs.port, &name, &name, &password);
        query_for(self.host, BUSY, "postgres", &format!("{login}SELECT 1;")).context(setup)?;
        Ok(password)
    }

    fn pg_restore(&self, password: &str, list: &str, special: &[String]) -> Result<Child> {
        let name = temporary(self.id);
        let mut command = self.programs.command("pg_restore");
        command
            .args(["--no-owner", "--no-privileges", "--exit-on-error", "--no-password"])
            .args(["--format=custom", "--host", &self.programs.host])
            .args(["--port", &self.programs.port.to_string(), "--username", &name])
            .args(["--role", &self.database.name, "--dbname", &name])
            .env("PGPASSWORD", password)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // The site's role may not add these, nor their comments. They are there already.
        let file = if special.is_empty() {
            None
        } else {
            let mut file = shared_file()?;
            file.write_all(without(list, special).as_bytes())?;
            file.rewind()?;
            ensure!(
                // SAFETY: file owns the descriptor and F_SETFD takes an integer mask.
                unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) } == 0,
                "Could not prepare the list"
            );
            command.arg(format!("--use-list=/dev/fd/{}", file.as_raw_fd()));
            Some(file)
        };
        let child = command.spawn()?;
        drop(file);
        Ok(child)
    }

    /// Reads every table once. `pg_restore` ended well before this, so a difference means that Sokmo
    /// read the dump wrongly. The site may be in there meanwhile, so all of it happens with the login of the restore.
    fn count(&self, contents: &Contents, password: &str) -> Result<Result<Restored, JobProblem>> {
        const TABLES: &str = "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema' \
             AND NOT EXISTS (SELECT FROM pg_depend d WHERE d.classid = 'pg_class'::regclass \
                 AND d.objid = c.oid AND d.deptype = 'e')";
        let name = temporary(self.id);
        let login = signed_in(self.programs.port, &name, &name, password);
        let sql = format!(
            "{login}\
             SELECT count(*) {TABLES} AND c.relkind IN ('r', 'p');\n\
             SELECT count(*) FROM pg_extension;\n\
             SELECT format('SELECT count(*) FROM ONLY %I.%I', n.nspname, c.relname) {TABLES} AND c.relkind = 'r' \\gexec\n"
        );
        let said = query_for(self.host, COUNTING, "postgres", &sql)?;
        let mut numbers = said.lines().map(|line| line.trim().parse::<u64>());
        let tables = numbers.next().context("no tables")??;
        let extensions = numbers.next().context("no extensions")??;
        let rows = numbers.sum::<Result<u64, _>>()?;
        // Every database has plpgsql, which a dump does not list.
        if tables != contents.tables as u64 || extensions < contents.extensions.len() as u64 {
            return Ok(Err(JobProblem::RestoreIncomplete));
        }
        // Without this the first pages after a switch are slow.
        let sql = format!("{login}SET client_min_messages = error;\nANALYZE;");
        query_for(self.host, COUNTING, "postgres", &sql)?;
        let size = format!("SELECT pg_database_size('{name}');");
        let bytes = query_for(self.host, SIZE_SECONDS, "postgres", &size)?;
        Ok(Ok(Restored {
            tables: tables.try_into()?,
            rows,
            bytes: bytes.trim().parse()?,
        }))
    }

    /// Gives the database its name and its mark, and removes the login, all or nothing.
    fn complete(&self, keep_as: Option<&str>) -> Result<()> {
        let name = temporary(self.id);
        let Some(keep_as) = keep_as else {
            return clean(self.host, self.id, Cleanup::Work);
        };
        let sql = format!(
            "BEGIN;\nALTER DATABASE \"{name}\" RENAME TO \"{keep_as}\";\n\
             COMMENT ON DATABASE \"{keep_as}\" IS '{}';\nDROP ROLE \"{name}\";\nCOMMIT;\n",
            self.mark()
        );
        query(self.host, "postgres", &sql)?;
        Ok(())
    }

    fn mark(&self) -> String {
        format!("sokmo:{}:{}", self.database.owner, self.id)
    }

    /// Whether this is a copy that Sokmo made for this site, in this job when there is one.
    fn has(&self, copy: &str, job: Option<&str>) -> Result<bool> {
        let DatabaseIdentity { name, owner, .. } = self.database;
        let mark = match job {
            Some(job) => format!("shobj_description(d.oid, 'pg_database') = 'sokmo:{owner}:{job}'"),
            None => format!("starts_with(shobj_description(d.oid, 'pg_database'), 'sokmo:{owner}:')"),
        };
        let sql = format!(
            "SELECT count(*) FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba \
             WHERE d.datname = '{copy}' AND r.rolname = '{name}' AND {mark};"
        );
        Ok(query(self.host, "postgres", &sql)?.trim() == "1")
    }

    /// Both databases change their names, or neither does. After an error, only [`switch_happened`]
    /// knows which.
    pub fn switch(&self, copy: &str, keep_as: &str) -> Result<Option<JobProblem>> {
        // Up to the first try nothing has happened, so an error is an answer too.
        match self.has(copy, None) {
            Ok(true) => {}
            Ok(false) => return Ok(Some(JobProblem::CopyMissing)),
            Err(_) => return Ok(Some(JobProblem::SwitchFailed)),
        }
        let Ok(oids) = self.switch_oids(copy) else {
            return Ok(Some(JobProblem::SwitchFailed));
        };
        let live = &self.database.name;
        // Before the switch, so that being cut off cannot leave people outside.
        if logins::admit(self.host, self.database, copy).is_err() {
            return Ok(Some(JobProblem::SwitchFailed));
        }
        let sql = format!(
            "{}BEGIN;\n{}\nSET LOCAL lock_timeout = '10s';\n\
             ALTER DATABASE \"{live}\" RENAME TO \"{keep_as}\";\n\
             ALTER DATABASE \"{copy}\" RENAME TO \"{live}\";\n\
             COMMENT ON DATABASE \"{keep_as}\" IS '{}';\n\
             COMMENT ON DATABASE \"{live}\" IS NULL;\nCOMMIT;\n",
            named(self.id),
            settings_sql(live, copy),
            self.mark(),
        );
        for _ in 0..SWITCH_TRIES {
            // A rename locks the name and then waits 5 seconds for the last connection to end. New
            // ones wait behind that lock, so what closes the old ones must run beside it.
            let mut closer = self.close_connections(&oids)?;
            let result = query(self.host, "postgres", &sql);
            closer.wait()?;
            // PostgreSQL can have done it although the answer was lost.
            if result.is_ok() || switch_happened(self.host, self.id, Cleanup::Unit)? {
                return Ok(None);
            }
        }
        Ok(Some(JobProblem::SwitchFailed))
    }

    fn switch_oids(&self, copy: &str) -> Result<SwitchOids> {
        let sql = format!(
            "SELECT live.oid, copy.oid FROM pg_database live, pg_database copy
             WHERE live.datname = '{}' AND copy.datname = '{copy}';",
            self.database.name
        );
        let said = query(self.host, "postgres", &sql)?;
        let (live, copy) = said.trim().split_once('|').context("Missing database numbers")?;
        Ok(SwitchOids {
            live: live.parse()?,
            copy: copy.parse()?,
        })
    }

    fn close_connections(&self, oids: &SwitchOids) -> Result<Child> {
        // Take the list before checking the name, so even a rename between statements cannot add new connections.
        // With another isolation level the block would never see the new name.
        let sql = format!(
            "{}SET default_transaction_isolation = 'read committed';
DO $sokmo$
DECLARE
  sessions integer[];
  until timestamptz := clock_timestamp() + interval '7 seconds';
BEGIN
  WHILE clock_timestamp() < until LOOP
    SELECT array_agg(pid) INTO sessions FROM pg_stat_activity WHERE datid IN ('{live}', '{copy}');
    EXIT WHEN NOT EXISTS (SELECT FROM pg_database WHERE oid = '{live}' AND datname = '{name}');
    PERFORM pg_terminate_backend(pid) FROM unnest(sessions) AS s(pid);
    PERFORM pg_stat_clear_snapshot();
    PERFORM pg_sleep(0.02);
  END LOOP;
END
$sokmo$;
",
            named(self.id),
            live = oids.live,
            copy = oids.copy,
            name = self.database.name,
        );
        let mut command = self.programs.command("psql");
        command.args([
            "-XAtqw",
            "-v",
            "ON_ERROR_STOP=1",
            "--port",
            &self.programs.port.to_string(),
            "--dbname",
            &safely("postgres"),
        ]);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        child.stdin.take().context("no input")?.write_all(sql.as_bytes())?;
        Ok(child)
    }

    pub fn remove(&self, copy: &str, job: Option<&str>) -> Result<Option<JobProblem>> {
        if self.has(copy, job)? {
            let sql = format!("DROP DATABASE \"{copy}\" WITH (FORCE);");
            if query(self.host, "postgres", &sql).is_err() {
                return Ok(Some(JobProblem::RemoveFailed));
            }
        }
        Ok(None)
    }
}

pub fn free(host: &impl Host, folder: &str) -> Result<u64> {
    let free = host.exec("/usr/bin/df", &["-B1", "--output=avail", folder])?;
    Ok(free.lines().last().context("no size")?.trim().parse()?)
}

/// A write can wait for an entire database operation, even the first or last write.
struct Input<'a> {
    pipe: ChildStdin,
    reported: Instant,
    report: &'a mut dyn FnMut() -> io::Result<()>,
}

impl Write for Input<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            if self.reported.elapsed() >= PROGRESS {
                (self.report)()?;
                self.reported = Instant::now();
            }
            match self.pipe.write(bytes) {
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                result => return result,
            }
            let mut fd = libc::pollfd {
                fd: self.pipe.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            };
            let left = PROGRESS.saturating_sub(self.reported.elapsed());
            // SAFETY: fd is one writable pollfd and the pipe stays open during the call.
            if unsafe { libc::poll(&raw mut fd, 1, left.as_millis() as libc::c_int) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pipe.flush()
    }
}

/// Passes the dump on to its end, which only age can confirm.
pub fn send(mut program: impl Write, head: &[u8], plain: &mut impl Read, got: &Got) -> Result<()> {
    program.write_all(head)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = plain
            .read(&mut buffer)
            .map_err(|_| got.problem.get().unwrap_or(JobProblem::BackupDamaged))?;
        if read == 0 {
            return Ok(());
        }
        program.write_all(&buffer[..read])?;
    }
}

pub fn feed(
    host: &impl Host,
    mut child: Child,
    status: &mut JobStatus,
    got: &Got,
    folder: &str,
    tell: Tell<'_>,
    send: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<Option<JobProblem>> {
    let result = (|| {
        let errors = collect(child.stderr.take().context("no errors")?, 64 * 1024);
        let pipe = child.stdin.take().context("no input")?;
        let fd = pipe.as_raw_fd();
        // SAFETY: pipe owns fd and F_GETFL needs no third argument.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        ensure!(
            // SAFETY: fd is still open and F_SETFL takes the integer flags read above.
            flags >= 0 && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == 0,
            io::Error::last_os_error()
        );
        let mut stopped = Ok(None);
        let mut input = Input {
            pipe,
            reported: Instant::now(),
            report: &mut || {
                status.bytes = got.bytes.get();
                stopped = report(host, status, folder, tell);
                match stopped {
                    Ok(None) => Ok(()),
                    _ => Err(ErrorKind::Other.into()),
                }
            },
        };
        let sent = send(&mut input);
        let reported = input.reported;
        drop(input.pipe);
        if !matches!(stopped, Ok(None)) {
            return stopped;
        }
        status.bytes = got.bytes.get();
        match sent {
            Ok(()) => status.step = JobStep::BuildingIndexes,
            // It ended early. Its own words say why.
            Err(error) if broken_pipe(&error) => {}
            other => return super::problem(other),
        }
        tell(status)?;
        wait(host, &mut child, errors, status, folder, tell, reported)
    })();
    if !matches!(result, Ok(None)) && child.try_wait()?.is_none() {
        terminate(&mut child)?;
    }
    result
}

fn broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == ErrorKind::BrokenPipe)
}

/// Waits for the program after its last byte, which can take long: `pg_restore` builds the indexes.
fn wait(
    host: &impl Host,
    child: &mut Child,
    errors: std::thread::JoinHandle<String>,
    status: &mut JobStatus,
    folder: &str,
    tell: Tell<'_>,
    mut reported: Instant,
) -> Result<Option<JobProblem>> {
    let ended = loop {
        if let Some(ended) = child.try_wait()? {
            break ended;
        }
        std::thread::sleep(Duration::from_millis(100));
        if reported.elapsed() >= PROGRESS {
            if let Some(problem) = report(host, status, folder, tell)? {
                return Ok(Some(problem));
            }
            reported = Instant::now();
        }
    };
    let errors = errors.join().unwrap_or_default();
    outcome(host, ended, &errors, status, folder)
}

fn runuser_failed(ended: ExitStatus) -> bool {
    matches!(ended.code(), Some(126 | 127))
}

fn outcome(
    host: &impl Host,
    ended: ExitStatus,
    errors: &str,
    status: &mut JobStatus,
    folder: &str,
) -> Result<Option<JobProblem>> {
    if ended.success() {
        return Ok(None);
    }
    if status.database == DatabaseKind::Postgresql && runuser_failed(ended) {
        return Ok(Some(JobProblem::DatabaseUnavailable));
    }
    let free = free(host, folder).ok();
    // MySQL says 1114 for a full disk, and also for a table in memory that reached its own limit.
    let full = errors.contains("ERROR 1114 ") && free.is_some_and(|free| free < 2 * RESERVE);
    if full || errors.contains("No space left on device") {
        status.space = free.map(|free| Space {
            needed: free.saturating_add(RESERVE),
            free,
        });
        return Ok(Some(JobProblem::DiskSpace));
    }
    Ok(Some(JobProblem::RestoreFailed))
}

/// Writes the status. The site's own database must never run out of disk because of a copy.
fn report(host: &impl Host, status: &mut JobStatus, folder: &str, tell: Tell<'_>) -> Result<Option<JobProblem>> {
    tell(status)?;
    let free = free(host, folder)?;
    if free < RESERVE {
        status.space = Some(Space { needed: RESERVE, free });
        return Ok(Some(JobProblem::DiskSpace));
    }
    Ok(None)
}

/// Settings that belong to a database, such as its time zone, are not in a dump.
fn settings_sql(live: &str, copy: &str) -> String {
    format!(
        r"DO $sokmo$
DECLARE item record; had text;
BEGIN
  FOR item IN
    SELECT r.rolname, split_part(line, '=', 1) AS name, substr(line, strpos(line, '=') + 1) AS value
    FROM pg_db_role_setting s JOIN pg_database d ON d.oid = s.setdatabase
    LEFT JOIN pg_roles r ON r.oid = s.setrole CROSS JOIN unnest(s.setconfig) AS line
    WHERE d.datname = '{live}'
  LOOP
    CONTINUE WHEN item.name !~ '^[A-Za-z_][A-Za-z0-9_]*([.][A-Za-z_][A-Za-z0-9_]*)?$'
      OR item.name IN ('role', 'session_authorization');
    BEGIN
      had := pg_catalog.current_setting(item.name, true);
      PERFORM pg_catalog.set_config(item.name, item.value, true);
      IF item.rolname IS NULL THEN
        EXECUTE pg_catalog.format('ALTER DATABASE %I SET %s FROM CURRENT', '{copy}', item.name);
      ELSE
        EXECUTE pg_catalog.format('ALTER ROLE %I IN DATABASE %I SET %s FROM CURRENT', item.rolname, '{copy}', item.name);
      END IF;
      -- This session keeps its own: a time limit would end the switch, and its name is how `end_work` finds it.
      PERFORM pg_catalog.set_config(item.name, had, true);
    EXCEPTION WHEN OTHERS THEN NULL;
    END;
  END LOOP;
END
$sokmo$;
SET LOCAL search_path = pg_catalog;"
    )
}

/// The database and the login of a restore that is not complete.
pub fn temporary(id: &str) -> String {
    temporary_name(id)
}

/// Says whose work it is, for [`end_work`].
fn named(id: &str) -> String {
    format!("SET application_name = '{}';\n", temporary(id))
}

fn end_work_sql(id: &str) -> String {
    format!(
        "SELECT pg_terminate_backend(pid, 30000) FROM pg_stat_activity WHERE application_name = '{}';\n",
        temporary(id)
    )
}

/// PostgreSQL goes on with a statement after the program that asked for it is gone. This ends what it
/// still does for a job, and waits for it. A commit cannot be ended, and on a slow disk it can take longer
/// than the wait: then this is an error, and what the job did is not known yet.
fn end_work(host: &impl Host, id: &str, cleanup: Cleanup) -> Result<()> {
    let sql = format!(
        "{}SELECT count(*) FROM pg_stat_activity WHERE application_name = '{}';\n",
        end_work_sql(id),
        temporary(id)
    );
    let left = query_for(host, &cleanup.seconds()?, "postgres", &sql)?;
    ensure!(
        left.lines().last().map(str::trim) == Some("0"),
        "PostgreSQL still works on this job"
    );
    Ok(())
}

/// Removes everything this restore made, also when it was complete.
pub fn clean(host: &impl Host, id: &str, cleanup: Cleanup) -> Result<()> {
    let name = temporary(id);
    // Nobody sees a new database before it is complete.
    let sql = format!(
        "{}\
         SELECT format('DROP DATABASE %I WITH (FORCE)', datname) FROM pg_database \
         WHERE datname = '{name}' OR shobj_description(oid, 'pg_database') LIKE 'sokmo:%:{id}' \\gexec\n\
         DROP ROLE IF EXISTS \"{name}\";\n",
        end_work_sql(id),
    );
    query_for(host, &cleanup.seconds()?, "postgres", &sql)
        .context("PostgreSQL could not remove an unfinished restore")?;
    Ok(())
}

/// What there is with the temporary name of a job.
#[derive(Deserialize)]
struct Left {
    /// `None`: no unfinished database. Otherwise whether it is of the site.
    database: Option<bool>,
    /// The same for the login.
    login: Option<bool>,
    /// PostgreSQL does something for the job, or somebody is in the database.
    working: bool,
}

/// How PostgreSQL finds what a job left, for [`clear`]. Each look and each removal asks the same.
struct Leftover {
    /// The database, as `d` with its owner `r`. One with the mark of a finished copy is none of these.
    database: String,
    /// Whether the job of this site made them.
    proof: Unfinished,
    working: String,
}

impl Leftover {
    fn new(id: &str, site: &DatabaseIdentity) -> Self {
        let name = temporary(id);
        let database = format!(
            "FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname = '{name}' AND NOT {FINISHED}"
        );
        let working = format!(
            "({} OR EXISTS (SELECT FROM pg_stat_activity b WHERE b.backend_type = 'client backend' \
             AND b.datid = (SELECT d.oid {database})))",
            working_sql(&name)
        );
        Self {
            proof: Unfinished::of(site),
            database,
            working,
        }
    }
}

/// Removes the temporary database and login of a job of this site whose unit is gone. It ends nothing that still
/// works, and everything without the mark of that job stays, whatever its name is.
pub fn clear(host: &impl Host, id: &str, site: &DatabaseIdentity) -> Result<Cleared> {
    let name = temporary(id);
    let cleanup = Cleanup::locked();
    let Leftover {
        database,
        proof: Unfinished {
            database: of_site,
            login: of_login,
        },
        working,
    } = Leftover::new(id, site);
    let look = || -> Result<Option<Cleared>> {
        let sql = format!(
            "SELECT json_build_object('database', (SELECT {of_site} {database}), \
             'login', (SELECT {of_login} FROM pg_roles login WHERE login.rolname = '{name}'), 'working', {working});\n"
        );
        let said = query_for(host, &cleanup.seconds()?, "postgres", &sql)?;
        let left: Left = serde_json::from_str(said.trim()).context("Unexpected answer of PostgreSQL")?;
        Ok(match (left.database, left.login) {
            (Some(false), _) | (_, Some(false)) => Some(Cleared::Unproven),
            _ if left.working => Some(Cleared::Working),
            (None, None) => Some(Cleared::Gone),
            _ => None,
        })
    };
    if let Some(state) = look()? {
        return Ok(state);
    }
    // Each line looks once more. Without FORCE the database stays when somebody comes in after that.
    let sql = format!(
        "SELECT format('DROP DATABASE %I', d.datname) {database} AND {of_site} AND NOT {working} \\gexec\n\
         SELECT format('DROP ROLE %I', login.rolname) FROM pg_roles login WHERE login.rolname = '{name}' AND {of_login} \
         AND NOT EXISTS (SELECT {database}) AND NOT {working} \\gexec\n"
    );
    let removed = query_for(host, &cleanup.seconds()?, "postgres", &sql)
        .context("PostgreSQL could not remove an unfinished restore");
    match look()? {
        Some(state) => Ok(state),
        // Something began and ended meanwhile.
        None => removed.map(|_| Cleared::Working),
    }
}

/// Whether this switch happened, once nothing works on it any more. An error means that nobody knows.
pub fn switch_happened(host: &impl Host, id: &str, cleanup: Cleanup) -> Result<bool> {
    end_work(host, id, cleanup)?;
    switched(host, id, cleanup)
}

/// The mark is written in the same transaction as the names.
fn switched(host: &impl Host, id: &str, cleanup: Cleanup) -> Result<bool> {
    let sql =
        format!("SELECT count(*) FROM pg_database WHERE shobj_description(oid, 'pg_database') LIKE 'sokmo:%:{id}';");
    match query_for(host, &cleanup.seconds()?, "postgres", &sql)?.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => anyhow::bail!("Unexpected switch count from PostgreSQL"),
    }
}

fn is_extension(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// One entry of the list, without its three numbers: `TABLE public users shop`.
fn entry(line: &str) -> Option<(&str, &str)> {
    let (_, rest) = line.split_once("; ")?;
    let mut parts = rest.splitn(3, ' ');
    let class = parts.next()?;
    parts.next()?.parse::<u32>().ok()?;
    Some((class, parts.next()?))
}

fn contents(list: &str) -> Contents {
    let mut contents = Contents::default();
    for line in list.lines() {
        if let Some(said) = line.strip_prefix(";     Dumped from database version: ") {
            contents.postgres = said
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|major| major.parse().ok());
        }
        // 1259 is pg_class: it tells a table from the data of one.
        match entry(line) {
            Some(("1259", what)) if what.starts_with("TABLE ") => contents.tables += 1,
            Some((_, what)) => {
                if let Some(name) = what.strip_prefix("EXTENSION - ") {
                    contents.extensions.push(name.trim().to_owned());
                }
            }
            None => {}
        }
    }
    contents
}

/// The list without these extensions and their comments.
fn without(list: &str, extensions: &[String]) -> String {
    list.lines()
        .filter(|line| {
            entry(line).is_none_or(|(_, what)| {
                let name = what
                    .strip_prefix("EXTENSION - ")
                    .or_else(|| what.strip_prefix("COMMENT - EXTENSION "));
                name.is_none_or(|name| !extensions.iter().any(|known| known == name.trim().trim_matches('"')))
            })
        })
        .flat_map(|line| [line, "\n"])
        .collect()
}

/// A file in memory that `postgres` can open again by its number.
#[cfg(target_os = "linux")]
fn shared_file() -> Result<File> {
    use std::os::fd::FromRawFd;
    // SAFETY: the name is a static, nul-terminated C string.
    let fd = unsafe { libc::memfd_create(c"sokmo-restore".as_ptr(), libc::MFD_CLOEXEC) };
    ensure!(fd >= 0, std::io::Error::last_os_error());
    // SAFETY: the successful call gave us a fresh descriptor with no other owner.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(not(target_os = "linux"))]
fn shared_file() -> Result<File> {
    Ok(tempfile::tempfile()?)
}

/// Reads a pipe in the background, or a full one would block the program for ever.
fn collect(mut pipe: impl Read + Send + 'static, limit: usize) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = pipe.by_ref().take(limit as u64).read_to_end(&mut said);
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        String::from_utf8_lossy(&said).into_owned()
    })
}

/// runuser passes this on, which it cannot do with a kill.
pub fn terminate(child: &mut Child) -> Result<()> {
    drop(child.stdin.take());
    // SAFETY: the PID comes from this child and SIGTERM is a valid signal.
    unsafe { libc::kill(child.id().try_into()?, libc::SIGTERM) };
    child.wait()?;
    Ok(())
}

#[cfg(test)]
pub mod tests;
