//! Running commands on a server.
//!
//! A [`Runner`] starts a [`RemoteCommand`] and hands back a [`RunningCommand`]: a stream of output
//! lines as they arrive, followed by the exit status. [`SshRunner`] uses the system `ssh` binary,
//! [`LocalRunner`] runs the same scripts on this machine, and [`FakeRunner`] answers from a script
//! for tests.

mod fake;
mod local;
mod process;
mod ssh;

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

pub use fake::{FakeResponse, FakeRunner, write_program};
pub use local::LocalRunner;
pub use ssh::{SshOptions, SshRunner};

use crate::error::RunnerError;

/// A shell script to run on a server.
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteCommand {
    /// A short name for the command, such as `deploy.migrate`. Fakes match on it.
    pub key: String,
    /// The POSIX `sh` script to run. Every interpolated value in it is validated and quoted.
    pub script: String,
    /// What to show people instead of the script, with any secret left out.
    pub display: String,
    /// Bytes to write to the command's standard input, such as a file's contents. Standard input
    /// is empty when this is `None`.
    pub stdin: Option<Vec<u8>>,
    /// How long the command may run before it is stopped.
    pub timeout: Duration,
}

impl std::fmt::Debug for RemoteCommand {
    // The script may hold a signed URL and stdin may hold secrets, so only `display` is shown.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteCommand")
            .field("key", &self.key)
            .field("display", &self.display)
            .field(
                "stdin",
                &self.stdin.as_ref().map(|bytes| format!("{} bytes", bytes.len())),
            )
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Which stream a line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// One line of a command's output, without its line ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// Where the line came from.
    pub stream: OutputStream,
    /// The text. Bytes that are not UTF-8 are replaced.
    pub text: String,
    /// The line was too long, and `text` is only its beginning.
    pub cut: bool,
}

impl OutputLine {
    /// A line on standard output.
    pub fn stdout(text: impl Into<String>) -> Self {
        Self {
            stream: OutputStream::Stdout,
            text: text.into(),
            cut: false,
        }
    }

    /// A line on standard error.
    pub fn stderr(text: impl Into<String>) -> Self {
        Self {
            stream: OutputStream::Stderr,
            text: text.into(),
            cut: false,
        }
    }
}

/// How much of a command's output a reader keeps in memory. A runner limits one line; this limits all of
/// them, because only the server decides how many it sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputRoom {
    lines: usize,
    bytes: usize,
}

impl OutputRoom {
    /// Room for so many lines, and for so many bytes in all of them together.
    pub const fn new(lines: usize, bytes: usize) -> Self {
        Self { lines, bytes }
    }

    /// Whether this line still fits. After one that does not, no other does.
    pub fn take(&mut self, line: &OutputLine) -> bool {
        let left = self.lines.checked_sub(1).zip(self.bytes.checked_sub(line.text.len()));
        (self.lines, self.bytes) = left.unwrap_or_default();
        left.is_some()
    }
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandExit {
    /// The exit code, or `None` when a signal stopped the process.
    pub code: Option<i32>,
}

impl CommandExit {
    /// Whether the command exited with status 0.
    pub fn success(self) -> bool {
        self.code == Some(0)
    }

    /// A short description, such as `exit status 1`.
    pub fn describe(self) -> String {
        match self.code {
            // ssh itself exits with 255 when it cannot connect or log in.
            Some(255) => "exit status 255 (ssh could not connect, or the command exited with 255)".to_owned(),
            // `timeout` on the server exits with 124 when it stopped the command.
            Some(124) => "exit status 124 (stopped at its time limit)".to_owned(),
            Some(code) => format!("exit status {code}"),
            None => "stopped by a signal".to_owned(),
        }
    }
}

/// A command that has started.
///
/// Read lines with [`next_line`](Self::next_line) or as a [`Stream`](futures_core::Stream), then
/// call [`wait`](Self::wait) for the exit status. Dropping it stops the command.
#[derive(Debug)]
pub struct RunningCommand {
    lines: mpsc::Receiver<OutputLine>,
    exit: oneshot::Receiver<Result<CommandExit, RunnerError>>,
}

impl RunningCommand {
    /// Builds a running command from a line channel and an exit channel, for custom runners. The
    /// line channel must close once the command's output ends.
    pub fn new(lines: mpsc::Receiver<OutputLine>, exit: oneshot::Receiver<Result<CommandExit, RunnerError>>) -> Self {
        Self { lines, exit }
    }

    /// A command that already finished with this output, for fakes.
    pub fn finished(output: Vec<OutputLine>, exit: CommandExit) -> Self {
        let (line_tx, lines) = mpsc::channel(output.len().max(1));
        for line in output {
            // The channel has room for every line, and its receiver is alive.
            let _ = line_tx.try_send(line);
        }
        let (exit_tx, exit_rx) = oneshot::channel();
        let _ = exit_tx.send(Ok(exit));
        Self { lines, exit: exit_rx }
    }

    /// The next line of output, or `None` once the output has ended.
    pub async fn next_line(&mut self) -> Option<OutputLine> {
        self.lines.recv().await
    }

    /// Waits for the command to end. Lines that were not read yet are dropped.
    pub async fn wait(mut self) -> Result<CommandExit, RunnerError> {
        while self.lines.recv().await.is_some() {}
        self.exit.await.map_err(|_| RunnerError::Lost)?
    }
}

impl futures_core::Stream for RunningCommand {
    type Item = OutputLine;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.lines.poll_recv(cx)
    }
}

/// Something that runs commands on one server.
#[async_trait::async_trait]
pub trait Runner: Send + Sync {
    /// Starts the command. Output arrives on the returned [`RunningCommand`] as it is printed.
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError>;

    /// Starts a command that goes on until someone stops it, such as one that follows a log. Its
    /// standard input stays open and ends together with the [`RunningCommand`] or with this program:
    /// a command that watches its input never stays behind on the server.
    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.run(command).await
    }
}

#[async_trait::async_trait]
impl<R: Runner + ?Sized> Runner for std::sync::Arc<R> {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        (**self).run(command).await
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        (**self).follow(command).await
    }
}

#[async_trait::async_trait]
impl<R: Runner + ?Sized> Runner for &R {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        (**self).run(command).await
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        (**self).follow(command).await
    }
}
