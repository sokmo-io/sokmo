//! Reads the panel's own database with `pg_dump` and locks what comes out for one `age` key.
//!
//! The dump goes through a pipe into the memory of this process, so nothing of it is ever on the disk. The
//! password goes to `pg_dump` in its environment, because everybody on a server can read a command line.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use laravel::config::database::Source;
use laravel::container::singleton;
use laravel::db;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStdout, Command};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use url::{Url, form_urlencoded};

/// `pg_dump` waits so long for a table that something else holds.
const LOCK_WAIT: &str = "--lock-wait-timeout=60000";
/// So long nothing may come out of it.
const SILENCE: Duration = Duration::from_secs(10 * 60);
const MOST_ERRORS: u64 = 64 * 1024;

/// What waits, runs or is remembered for a moment. Coming back must not run old work again or sign anybody in.
const WITHOUT_ROWS: [&str; 6] = [
    "jobs",
    "job_batches",
    "job_batch_jobs",
    "sessions",
    "cache",
    "cache_locks",
];

/// Why there is no whole dump, in words safe to show. The words of `pg_dump` itself stay out of every page and
/// log, because they can repeat rows of the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DumpProblem {
    #[error("The panel's server has no pg_dump for its PostgreSQL. Run the installer again, it adds the program.")]
    NoProgram,
    #[error("Another task held a table of the panel's database for more than a minute.")]
    Locked,
    #[error("The panel's database refused pg_dump. Check DATABASE_URL in the .env of the panel.")]
    Refused,
    #[error("pg_dump took too long to read the panel's database.")]
    TooSlow,
    #[error("pg_dump could not read all of the panel's database.")]
    Failed,
}

/// How the panel copies its database.
#[derive(Clone)]
pub struct PanelDumper {
    /// Only for tests: this program in place of the one that belongs to the server.
    program: Option<PathBuf>,
    /// The rests before each new try to send a part.
    pub rests: [Duration; 3],
}

#[singleton]
async fn panel_dumper() -> laravel::Result<PanelDumper> {
    Ok(PanelDumper {
        program: None,
        rests: [2, 10, 30].map(Duration::from_secs),
    })
}

impl PanelDumper {
    /// One that runs this program and rests for a moment only, for tests.
    pub fn with_program(program: PathBuf) -> Self {
        Self {
            program: Some(program),
            rests: [Duration::from_millis(1); 3],
        }
    }

    pub async fn start(&self) -> laravel::Result<Result<Dump, DumpProblem>> {
        let program = match &self.program {
            Some(program) => program.clone(),
            None => program_of_server().await?,
        };
        let mut command = Command::new(program);
        command
            .args(["--format=custom", "--no-password", LOCK_WAIT])
            .args(WITHOUT_ROWS.map(|table| format!("--exclude-table-data=public.{table}")))
            .env_clear()
            .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
            // Its words are compared below.
            .env("LC_ALL", "C")
            .envs(connection(&database_url()?)?)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let Ok(mut child) = command.spawn() else {
            return Ok(Err(DumpProblem::NoProgram));
        };
        let (Some(output), Some(errors)) = (child.stdout.take(), child.stderr.take()) else {
            return Ok(Err(DumpProblem::Failed));
        };
        Ok(Ok(Dump {
            child,
            output,
            errors: tokio::spawn(read_errors(errors)),
            started: false,
        }))
    }
}

/// PostgreSQL refuses a `pg_dump` that is older than itself, so take the one that came with it.
async fn program_of_server() -> laravel::Result<PathBuf> {
    let version = postgres_version().await?;
    let own = PathBuf::from(format!("/usr/lib/postgresql/{version}/bin/pg_dump"));
    Ok(if own.exists() {
        own
    } else {
        Path::new("pg_dump").to_owned()
    })
}

pub(crate) async fn postgres_version() -> laravel::Result<i16> {
    let (version,): (i32,) = db::query!("SELECT current_setting('server_version_num')::int")
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("the database did not say its version"))?;
    Ok(i16::try_from(version / 10_000)?)
}

fn database_url() -> laravel::Result<String> {
    let database = &laravel::config().database;
    match database
        .connections
        .get(&database.default)
        .map(|connection| &connection.source)
    {
        Some(Source::Url(url)) => Ok(url.clone()),
        _ => Err(laravel::Error::msg("the panel's database has no URL")),
    }
}

/// The variables that `pg_dump` reads, from the URL that the panel itself uses.
fn connection(url: &str) -> laravel::Result<Vec<(&'static str, String)>> {
    // Without the reason, which can repeat the password.
    let url = Url::parse(url).map_err(|_| laravel::Error::msg("the URL of the panel's database is not valid"))?;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let mut found = vec![
        ("PGHOST", decoded(host)),
        ("PGPORT", url.port().map(|port| port.to_string()).unwrap_or_default()),
        ("PGUSER", decoded(url.username())),
        ("PGPASSWORD", decoded(url.password().unwrap_or_default())),
        ("PGDATABASE", decoded(url.path().trim_start_matches('/'))),
    ];
    for (name, value) in url.query_pairs() {
        let variable = match &*name {
            "host" | "hostaddr" => "PGHOST",
            "port" => "PGPORT",
            "user" => "PGUSER",
            "password" => "PGPASSWORD",
            "dbname" => "PGDATABASE",
            "sslmode" | "ssl-mode" => "PGSSLMODE",
            "sslrootcert" | "ssl-root-cert" | "ssl-ca" => "PGSSLROOTCERT",
            "sslcert" | "ssl-cert" => "PGSSLCERT",
            "sslkey" | "ssl-key" => "PGSSLKEY",
            _ => continue,
        };
        found.retain(|(known, _)| *known != variable);
        found.push((variable, value.into_owned()));
    }
    found.retain(|(_, value)| !value.is_empty());
    Ok(found)
}

/// What stands for a part of a URL. In a form, `+` is a space and `&` ends a value.
fn decoded(part: &str) -> String {
    let one = part.replace('+', "%2B").replace('&', "%26");
    form_urlencoded::parse(format!("v={one}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

/// Only what is compared leaves this module.
async fn read_errors(errors: impl AsyncRead + Unpin) -> String {
    let mut errors = errors;
    let mut kept = Vec::new();
    // Read to the end, or `pg_dump` waits for ever for room.
    let _ = (&mut errors).take(MOST_ERRORS).read_to_end(&mut kept).await;
    let _ = tokio::io::copy(&mut errors, &mut tokio::io::sink()).await;
    String::from_utf8_lossy(&kept).into_owned()
}

/// A dump that runs. Dropping it ends `pg_dump`.
pub struct Dump {
    child: Child,
    output: ChildStdout,
    errors: JoinHandle<String>,
    started: bool,
}

impl Dump {
    /// The next bytes, or `None` once `pg_dump` said that it wrote all of them.
    pub async fn next(&mut self, buffer: &mut [u8]) -> Result<Option<usize>, DumpProblem> {
        let read = timeout(SILENCE, self.output.read(buffer))
            .await
            .map_err(|_| DumpProblem::TooSlow)?
            .map_err(|_| DumpProblem::Failed)?;
        if read > 0 {
            self.started = true;
            return Ok(Some(read));
        }
        let status = timeout(SILENCE, self.child.wait())
            .await
            .map_err(|_| DumpProblem::TooSlow)?
            .map_err(|_| DumpProblem::Failed)?;
        let errors = (&mut self.errors).await.unwrap_or_default();
        match problem(status, &errors) {
            // A program that says nothing and ends well made no dump.
            None if self.started => Ok(None),
            None => Err(DumpProblem::Failed),
            Some(problem) => {
                tracing::warn!(code = status.code(), ?problem, "pg_dump did not finish");
                Err(problem)
            }
        }
    }
}

fn problem(status: ExitStatus, errors: &str) -> Option<DumpProblem> {
    if status.success() {
        return None;
    }
    Some(if errors.contains("server version mismatch") {
        DumpProblem::NoProgram
    } else if errors.contains("Query was: LOCK TABLE") {
        DumpProblem::Locked
    } else if errors.contains("connection to server") {
        DumpProblem::Refused
    } else {
        DumpProblem::Failed
    })
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Shared {
    fn with<T>(&self, use_it: impl FnOnce(&mut Vec<u8>) -> T) -> T {
        use_it(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.with(|all| all.extend_from_slice(bytes));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Locks a file for one key while it is written. What comes out is taken in pieces.
pub struct Sealer {
    writer: age::stream::StreamWriter<Shared>,
    sealed: Shared,
}

impl Sealer {
    // The newer post-quantum keys need age 1.3, and a copy must open with the age that Ubuntu has.
    #[expect(deprecated)]
    pub fn new(public_key: &str) -> laravel::Result<Self> {
        let recipient: age::x25519::Recipient = public_key
            .parse()
            .map_err(|_| laravel::Error::msg("the key for the copies of the panel is not valid"))?;
        let recipients = [&recipient as &dyn age::Recipient];
        let sealed = Shared::default();
        let writer = age::Encryptor::with_recipients(recipients.into_iter())?.wrap_output(sealed.clone())?;
        Ok(Self { writer, sealed })
    }

    pub fn write(&mut self, bytes: &[u8]) -> laravel::Result<()> {
        Ok(self.writer.write_all(bytes)?)
    }

    /// A piece of exactly this size, once there is that much.
    pub fn take(&self, size: usize) -> Option<Vec<u8>> {
        self.sealed.with(|all| {
            (all.len() >= size).then(|| {
                let rest = all.split_off(size);
                std::mem::replace(all, rest)
            })
        })
    }

    /// The end of the file. Without it, `age` opens nothing that came before as a whole file.
    pub fn finish(self) -> laravel::Result<Vec<u8>> {
        self.writer.finish()?;
        Ok(self.sealed.with(std::mem::take))
    }
}

#[cfg(test)]
mod tests {
    use super::connection;

    #[test]
    fn pg_dump_gets_the_connection_of_the_panel() {
        let of = |url: &str| {
            let mut found = connection(url).unwrap();
            found.sort_unstable();
            let found: Vec<_> = found.iter().map(|(name, value)| format!("{name}={value}")).collect();
            found.join(" ")
        };
        assert_eq!(
            of("postgres://sokmo:0a1b@127.0.0.1:5432/sokmo"),
            "PGDATABASE=sokmo PGHOST=127.0.0.1 PGPASSWORD=0a1b PGPORT=5432 PGUSER=sokmo"
        );
        assert_eq!(
            of(
                "postgresql://so%40kmo:a%2Fb+c&d%25@db.example.com/panel?sslmode=verify-full&sslrootcert=%2Fetc%2Fca.pem"
            ),
            "PGDATABASE=panel PGHOST=db.example.com PGPASSWORD=a/b+c&d% PGSSLMODE=verify-full \
             PGSSLROOTCERT=/etc/ca.pem PGUSER=so@kmo"
        );
        assert_eq!(
            of("postgres:///sokmo?host=/run/postgresql&user=sokmo"),
            "PGDATABASE=sokmo PGHOST=/run/postgresql PGUSER=sokmo"
        );
        let error = connection("postgres://sokmo:se cret@[::1/x").unwrap_err();
        assert!(!format!("{error:?}").contains("cret"));
    }
}
