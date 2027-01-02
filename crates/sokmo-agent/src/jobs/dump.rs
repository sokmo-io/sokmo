//! Runs the program that dumps a database, and judges how it ended.

use std::cell::Cell;
use std::io::{self, ErrorKind, Write};
use std::process::Command;

use anyhow::{Result, ensure};
use flate2::{Compression, write::GzEncoder};
use sokmo_engine::job::JobProblem;

use super::script::Script;
use super::stream::follow;

/// PostgreSQL refuses a `pg_dump` older than itself, so take the one that came with it.
pub(super) fn pg_dump(version: &str, database: &str) -> Command {
    let mut command = Command::new("/usr/sbin/runuser");
    command.args(["-u", "postgres", "--"]);
    command.arg(format!("/usr/lib/postgresql/{version}/bin/pg_dump"));
    command.args(["--format=custom", "--lock-wait-timeout=60s"]);
    // 15 knows only gzip, which it uses by itself.
    if version != "15" {
        command.arg("--compress=zstd");
    }
    command.args(["--no-password", "--port=5432", "--dbname", database]);
    command
}

/// Passes on and counts what the command prints. An error means that the command was stopped
/// from outside, or that `out` takes no more.
pub(super) fn dump(
    command: Command,
    out: &mut impl Write,
    progress: impl FnMut(u64) -> Result<()>,
) -> Result<Option<JobProblem>> {
    let ended = follow(command, out, progress)?;
    let errors = ended.errors;
    // runuser reports a signal as 128 and more; pg_dump ends with 1 and this message.
    ensure!(
        ended.code.is_some_and(|code| code < 128) && !errors.contains("terminated by user"),
        "The dump was stopped"
    );
    Ok(match ended.code {
        Some(0) if ended.bytes > 0 => None,
        // mysqldump: "Table definition has changed, please retry transaction", or it counts the columns.
        _ if ["Table definition has changed", "Error in field count"]
            .iter()
            .any(|words| errors.contains(words)) =>
        {
            Some(JobProblem::TableChanged)
        }
        // pg_dump's own words. The server's part of the message depends on its language.
        _ if errors.contains("Query was: LOCK TABLE") => Some(JobProblem::TableLocked),
        _ => Some(JobProblem::DumpFailed),
    })
}

/// [`dump`] for `mysqldump`, which writes text. Its last line must be there, whatever its exit code is:
/// without that, a part of the database would look like all of it.
pub(super) fn dump_script(
    command: Command,
    out: &mut impl Write,
    progress: impl FnMut(u64) -> Result<()>,
) -> Result<Option<JobProblem>> {
    let closed = Cell::new(false);
    // Low, because the sites need the processor more than storage needs the room.
    let mut packed = GzEncoder::new(Tap { out, closed: &closed }, Compression::new(3));
    let mut script = Script::keep(&mut packed);
    let problem = dump(command, &mut script, progress);
    let whole = script.whole();
    match problem {
        Ok(None) if whole => {
            script.finish()?;
            packed.finish()?;
            Ok(None)
        }
        other => {
            closed.set(true);
            Ok(other?.or(Some(JobProblem::DumpFailed)))
        }
    }
}

/// gzip writes an end also when it is thrown away. A dump that failed must get none, and what cannot be
/// sent is not sent again.
struct Tap<'a, W> {
    out: W,
    closed: &'a Cell<bool>,
}

impl<W: Write> Write for Tap<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.closed.get() {
            return Err(ErrorKind::BrokenPipe.into());
        }
        let result = self.out.write(data);
        self.closed.set(result.is_err());
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Counts bytes and drops them.
pub(super) struct Counted<'a>(pub &'a Cell<u64>);

impl Write for Counted<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.set(self.0.get() + data.len() as u64);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
