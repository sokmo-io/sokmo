//! The agent gives each part of an answer a line of its own, whatever shape the test wrote it in. So a reader that
//! looks at one line only fails here too, and not first on a server.

use std::sync::Arc;

use serde_json::Value;
use sokmo_engine::agent::{HELPER, answer};
use sokmo_engine::{FakeResponse, OutputLine, OutputStream, RemoteCommand, Runner, RunnerError, RunningCommand};

/// The lines of a text, as the SSH runner hands them over.
pub fn lines(text: &str) -> FakeResponse {
    text.lines().fold(FakeResponse::ok(), FakeResponse::stdout)
}

pub struct InLines(pub Arc<dyn Runner>);

#[async_trait::async_trait]
impl Runner for InLines {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        let mut running = self.0.run(command).await?;
        // A log is a list of entries, one on a line.
        if !command.script.contains(HELPER) || command.key.contains("journal") || command.key.contains(".log") {
            return Ok(running);
        }
        let mut output = Vec::new();
        while let Some(line) = running.next_line().await {
            output.extend(parts(line));
        }
        Ok(RunningCommand::finished(output, running.wait().await?))
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.0.follow(command).await
    }
}

fn parts(line: OutputLine) -> Vec<OutputLine> {
    let said = match serde_json::from_str(&line.text) {
        Ok(said @ (Value::Object(_) | Value::Array(_))) if line.stream == OutputStream::Stdout && !line.cut => said,
        _ => return vec![line],
    };
    let text = answer(&said).unwrap();
    text.lines().map(OutputLine::stdout).collect()
}
