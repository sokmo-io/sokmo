//! Runs commands on this machine, for tests and local tools.

use std::ffi::OsString;
use std::path::PathBuf;

use tokio::process::Command;

use super::process::{self, Input};
use super::{RemoteCommand, Runner, RunningCommand};
use crate::error::RunnerError;

/// Runs each script with `sh -c` on this machine.
///
/// It runs the same scripts [`SshRunner`](super::SshRunner) sends to a server, so tests can check
/// what a deploy does to real files in a temporary directory.
#[derive(Debug, Clone, Default)]
pub struct LocalRunner {
    path: Option<OsString>,
    dir: Option<PathBuf>,
}

impl LocalRunner {
    /// A runner that uses this process's `PATH` and working directory.
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses `path` as the `PATH` of every command, such as a directory of stub programs.
    pub fn with_path(mut self, path: impl Into<OsString>) -> Self {
        self.path = Some(path.into());
        self
    }

    /// Runs every command in `dir`.
    pub fn in_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    fn start(&self, command: &RemoteCommand, input: Input) -> Result<RunningCommand, RunnerError> {
        let mut process = Command::new("sh");
        process.arg("-c").arg(&command.script);
        if let Some(path) = &self.path {
            process.env("PATH", path);
        }
        if let Some(dir) = &self.dir {
            process.current_dir(dir);
        }
        process::spawn(process, "sh", input, command.timeout)
    }
}

#[async_trait::async_trait]
impl Runner for LocalRunner {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.start(command, Input::Whole(command.stdin.clone()))
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.start(command, Input::Held)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::runner::{OutputLine, OutputStream};

    fn command(script: &str, timeout: Duration) -> RemoteCommand {
        RemoteCommand {
            key: "t".into(),
            script: script.into(),
            display: script.into(),
            stdin: None,
            timeout,
        }
    }

    #[tokio::test]
    async fn streams_both_streams_and_the_exit_code() {
        let runner = LocalRunner::new();
        let mut running = runner
            .run(&command(
                "echo one; echo two >&2; printf 'three'; exit 3",
                Duration::from_secs(5),
            ))
            .await
            .unwrap();
        let mut lines = Vec::new();
        while let Some(line) = running.next_line().await {
            lines.push(line);
        }
        let exit = running.wait().await.unwrap();
        assert_eq!(exit.code, Some(3));
        assert!(lines.contains(&OutputLine::stdout("one")));
        assert!(lines.contains(&OutputLine::stderr("two")));
        assert!(lines.contains(&OutputLine {
            stream: OutputStream::Stdout,
            text: "three".into()
        }));
    }

    #[tokio::test]
    async fn feeds_stdin() {
        let mut cmd = command("cat", Duration::from_secs(5));
        cmd.stdin = Some(b"secret value\n".to_vec());
        let mut running = LocalRunner::new().run(&cmd).await.unwrap();
        assert_eq!(running.next_line().await, Some(OutputLine::stdout("secret value")));
        assert!(running.wait().await.unwrap().success());
    }

    #[tokio::test]
    async fn stops_a_command_that_runs_too_long() {
        let running = LocalRunner::new()
            .run(&command("sleep 5", Duration::from_millis(200)))
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let error = running.wait().await.unwrap_err();
        assert!(matches!(error, RunnerError::Timeout(_)));
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    /// A timeout kills what the script started too, not only the shell. Otherwise a child that
    /// outlives the shell holds the output pipes open and keeps running on its own.
    #[tokio::test]
    async fn stops_the_children_of_a_command_that_runs_too_long() {
        let mut running = LocalRunner::new()
            .run(&command("sleep 30 & echo $!; wait", Duration::from_millis(300)))
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let pid = running
            .next_line()
            .await
            .expect("the script prints the child's ID")
            .text;
        assert!(pid.parse::<u32>().is_ok(), "not a process ID: {pid}");
        let error = running.wait().await.unwrap_err();
        assert!(matches!(error, RunnerError::Timeout(_)));
        assert!(started.elapsed() < Duration::from_secs(4));

        // The killed child is reaped by init shortly after; until then `kill -0` still finds it.
        let mut alive = true;
        for _ in 0..50 {
            let status = std::process::Command::new("kill")
                .args(["-0", &pid])
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            alive = status.success();
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!alive, "the background child {pid} is still running");
    }
}
