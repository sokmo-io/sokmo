//! A runner that answers from a script, for tests.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{CommandExit, OutputLine, RemoteCommand, Runner, RunningCommand};
use crate::error::RunnerError;

/// What a [`FakeRunner`] answers to a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeResponse {
    /// The lines the command prints.
    pub output: Vec<OutputLine>,
    /// The exit code. `None` means a signal stopped it.
    pub code: Option<i32>,
}

impl FakeResponse {
    /// Exits with status 0 and no output.
    pub fn ok() -> Self {
        Self {
            output: Vec::new(),
            code: Some(0),
        }
    }

    /// Exits with `code`.
    pub fn exit(code: i32) -> Self {
        Self {
            output: Vec::new(),
            code: Some(code),
        }
    }

    /// Ended by a signal.
    pub fn killed() -> Self {
        Self {
            output: Vec::new(),
            code: None,
        }
    }

    /// Adds a line on standard output.
    pub fn stdout(mut self, text: impl Into<String>) -> Self {
        self.output.push(OutputLine::stdout(text));
        self
    }

    /// Adds a line on standard error.
    pub fn stderr(mut self, text: impl Into<String>) -> Self {
        self.output.push(OutputLine::stderr(text));
        self
    }
}

type Matcher = Box<dyn Fn(&RemoteCommand) -> bool + Send + Sync>;

#[derive(Default)]
struct State {
    rules: Vec<(Matcher, FakeResponse)>,
    history: Vec<RemoteCommand>,
}

/// A [`Runner`] that records every command and answers from rules.
///
/// Rules are checked in the order they were added; the first match answers. A command no rule
/// matches succeeds with no output. Clones share their rules and history.
///
/// ```
/// use sokmo_engine::{FakeResponse, FakeRunner};
///
/// let runner = FakeRunner::new();
/// runner.on_key("deploy.migrate", FakeResponse::exit(1).stderr("SQLSTATE[42P01]"));
/// ```
#[derive(Clone, Default)]
pub struct FakeRunner {
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for FakeRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeRunner")
            .field("history", &self.lock().history)
            .finish_non_exhaustive()
    }
}

impl FakeRunner {
    /// A runner where every command succeeds.
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers commands whose key equals `key`, such as `deploy.migrate`.
    pub fn on_key(&self, key: &str, response: FakeResponse) -> &Self {
        let key = key.to_owned();
        self.on(move |command| command.key == key, response)
    }

    /// Forgets the answers so far, so that a test can give others later. The history stays.
    pub fn forget_answers(&self) -> &Self {
        self.lock().rules.clear();
        self
    }

    /// Answers commands whose script contains `text`.
    pub fn on_script(&self, text: &str, response: FakeResponse) -> &Self {
        let text = text.to_owned();
        self.on(move |command| command.script.contains(&text), response)
    }

    /// Answers commands that `matcher` accepts.
    pub fn on(
        &self,
        matcher: impl Fn(&RemoteCommand) -> bool + Send + Sync + 'static,
        response: FakeResponse,
    ) -> &Self {
        self.lock().rules.push((Box::new(matcher), response));
        self
    }

    /// Every command run so far, oldest first.
    pub fn history(&self) -> Vec<RemoteCommand> {
        self.lock().history.clone()
    }

    /// The keys of every command run so far, oldest first.
    pub fn keys(&self) -> Vec<String> {
        self.lock().history.iter().map(|command| command.key.clone()).collect()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A test that panicked while holding the lock leaves the data intact; keep using it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait::async_trait]
impl Runner for FakeRunner {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        let mut state = self.lock();
        state.history.push(command.clone());
        let response = state
            .rules
            .iter()
            .find(|(matcher, _)| matcher(command))
            .map_or_else(FakeResponse::ok, |(_, response)| response.clone());
        Ok(RunningCommand::finished(
            response.output,
            CommandExit { code: response.code },
        ))
    }
}

/// Writes a program for a test and makes it executable.
///
/// A shell writes it, so this process never has the file open for writing. If it had, a test that starts a
/// program at the same moment would hand the open file to its child for an instant, and Linux refuses to
/// run a file that is open like that ("Text file busy").
pub fn write_program(path: impl AsRef<std::path::Path>, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    let mut shell = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(path.as_ref())
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    if let Some(mut input) = shell.stdin.take() {
        input.write_all(text.as_ref())?;
    }
    if shell.wait()?.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("the shell could not write the program"))
    }
}
