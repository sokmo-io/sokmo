//! Steps, their statuses, and the events a plan reports while it runs.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use crate::runner::{OutputLine, OutputStream, RemoteCommand, Runner};

/// A step's status, as stored in `deployment_steps.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepStatus {
    /// Not started.
    Pending,
    /// Running now.
    Running,
    /// Finished without an error.
    Ok,
    /// Finished with an error.
    Failed,
    /// Not needed in this run.
    Skipped,
}

impl StepStatus {
    /// The stored name: `pending`, `running`, `ok`, `failed` or `skipped`.
    pub fn as_str(self) -> &'static str {
        match self {
            StepStatus::Pending => "pending",
            StepStatus::Running => "running",
            StepStatus::Ok => "ok",
            StepStatus::Failed => "failed",
            StepStatus::Skipped => "skipped",
        }
    }
}

/// A step as planned, before it runs. The panel can store these as `pending` rows up front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedStep {
    /// The step's place, from 1.
    pub position: u8,
    /// A stable key, such as `migrate`.
    pub key: &'static str,
    /// A label for people, such as `Run migrations`.
    pub label: &'static str,
    /// The command to show, with secrets left out.
    pub command: String,
}

/// What happened to a step. Positions and keys match [`PlannedStep`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEvent {
    /// The step started.
    Started {
        /// The step's place, from 1.
        position: u8,
        /// The step's key.
        key: &'static str,
        /// The step's label.
        label: &'static str,
        /// The command to show.
        command: String,
    },
    /// The step printed a line.
    Output {
        /// The step's place, from 1.
        position: u8,
        /// The step's key.
        key: &'static str,
        /// The line.
        line: OutputLine,
    },
    /// The step ended, or was skipped.
    Finished {
        /// The step's place, from 1.
        position: u8,
        /// The step's key.
        key: &'static str,
        /// `Ok`, `Failed` or `Skipped`.
        status: StepStatus,
        /// How long the step ran. Zero for a skipped step.
        duration: Duration,
        /// Why the step failed, or why it was skipped.
        message: Option<String>,
    },
    /// The server restarts now, once, as a part of this step.
    Restarting {
        /// The step's place, from 1.
        position: u8,
    },
    /// The release says what compiled it. Builds that do not say send no event.
    BuiltWith(
        /// Such as `Go 1.27.1`. See [`crate::target::parse_built_with`].
        String,
    ),
}

/// Receives [`StepEvent`]s while a plan runs.
///
/// Any `FnMut(StepEvent) + Send` closure is an observer. The callback runs inline, so keep it
/// quick: to store events in the database, send them into a channel and write from another task.
pub trait Observer: Send {
    /// Called for every event, in order.
    fn on_event(&mut self, event: StepEvent);
}

impl<F: FnMut(StepEvent) + Send> Observer for F {
    fn on_event(&mut self, event: StepEvent) {
        self(event);
    }
}

/// Standard output lines starting with this are messages from Sokmo's own scripts to the engine.
/// They are read, not shown. The engine only acts on them for steps whose script it wrote.
pub(crate) const CONTROL_PREFIX: &str = "sokmo:";

/// How many of the last output lines a failure message quotes from.
const TAIL_LINES: usize = 20;

/// What running one command step produced.
pub(crate) struct StepRun {
    /// `Ok` when the command exited with 0; otherwise the reason it failed.
    pub result: Result<(), String>,
    /// The connection ended before the command did, so it may have run or not.
    pub lost: bool,
    /// Control lines (`sokmo:...`), without the prefix.
    pub control: Vec<String>,
}

/// Runs `command` as the step at `position`, reporting `Started`, each output line and
/// `Finished` to the observer.
pub(crate) async fn run_command_step<R, O>(
    runner: &R,
    observer: &mut O,
    step: &PlannedStep,
    command: &RemoteCommand,
) -> StepRun
where
    R: Runner + ?Sized,
    O: Observer + ?Sized,
{
    let started = start(observer, step);
    let run = run_command(runner, observer, step, command).await;
    finish(observer, step, started, &run.result);
    run
}

pub(crate) async fn run_command(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
) -> StepRun {
    run(runner, observer, step, command, None).await
}

/// For a command whose standard output is an answer for the engine. Only its errors are shown.
pub(crate) async fn run_command_answer(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
) -> (StepRun, String) {
    let mut answer = String::new();
    let run = run(runner, observer, step, command, Some(&mut answer)).await;
    (run, answer)
}

async fn run(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
    mut answer: Option<&mut String>,
) -> StepRun {
    let mut tail = VecDeque::with_capacity(TAIL_LINES);
    let mut control = Vec::new();

    let mut lost = false;
    let result = match runner.run(command).await {
        Err(error) => {
            lost = true;
            Err(error.to_string())
        }
        Ok(mut running) => {
            while let Some(line) = running.next_line().await {
                if line.stream == OutputStream::Stdout
                    && let Some(answer) = &mut answer
                {
                    answer.push_str(&line.text);
                    answer.push('\n');
                    continue;
                }
                if line.stream == OutputStream::Stdout
                    && let Some(message) = line.text.strip_prefix(CONTROL_PREFIX)
                {
                    control.push(message.to_owned());
                    continue;
                }
                if !line.text.trim().is_empty() {
                    if tail.len() == TAIL_LINES {
                        tail.pop_front();
                    }
                    tail.push_back(line.text.clone());
                }
                observer.on_event(StepEvent::Output {
                    position: step.position,
                    key: step.key,
                    line,
                });
            }
            match running.wait().await {
                Ok(exit) if exit.success() => Ok(()),
                Ok(exit) => {
                    // 255 is ssh's own error. Without a code, a signal ended ssh, and the server goes on.
                    lost = matches!(exit.code, None | Some(255));
                    Err(failure_reason(&command.display, &exit.describe(), &tail))
                }
                Err(error) => {
                    lost = true;
                    Err(failure_reason(&command.display, &error.to_string(), &tail))
                }
            }
        }
    };

    StepRun { result, lost, control }
}

fn failure_reason(display: &str, how: &str, tail: &VecDeque<String>) -> String {
    // Our scripts say why they stopped in one line. A warning on standard output can arrive after it.
    let reason = tail.iter().rfind(|line| line.starts_with("[err] ")).or(tail.back());
    match reason {
        Some(last) => format!("`{display}` failed with {how}: {last}"),
        None => format!("`{display}` failed with {how}"),
    }
}

/// Reports `Started` and returns the start time.
pub(crate) fn start<O: Observer + ?Sized>(observer: &mut O, step: &PlannedStep) -> Instant {
    observer.on_event(StepEvent::Started {
        position: step.position,
        key: step.key,
        label: step.label,
        command: step.command.clone(),
    });
    Instant::now()
}

/// Reports `Finished` with `Ok` or `Failed`.
pub(crate) fn finish<O: Observer + ?Sized>(
    observer: &mut O,
    step: &PlannedStep,
    started: Instant,
    result: &Result<(), String>,
) {
    let (status, message) = match result {
        Ok(()) => (StepStatus::Ok, None),
        Err(reason) => (StepStatus::Failed, Some(reason.clone())),
    };
    observer.on_event(StepEvent::Finished {
        position: step.position,
        key: step.key,
        status,
        duration: started.elapsed(),
        message,
    });
}

/// Reports a step that did not run.
pub(crate) fn skip<O: Observer + ?Sized>(observer: &mut O, step: &PlannedStep, why: &str) {
    observer.on_event(StepEvent::Finished {
        position: step.position,
        key: step.key,
        status: StepStatus::Skipped,
        duration: Duration::ZERO,
        message: Some(why.to_owned()),
    });
}

/// Reports a line of the engine's own output for a step.
pub(crate) fn say<O: Observer + ?Sized>(observer: &mut O, step: &PlannedStep, text: String) {
    observer.on_event(StepEvent::Output {
        position: step.position,
        key: step.key,
        line: OutputLine::stdout(text),
    });
}

/// Runs command steps in order and stops at the first failure; the rest are reported as skipped.
/// Returns the failed step's position, key and reason.
pub(crate) async fn run_sequence<R, O>(
    runner: &R,
    observer: &mut O,
    steps: &[PlannedStep],
    commands: &[RemoteCommand],
) -> Option<(u8, &'static str, String)>
where
    R: Runner + ?Sized,
    O: Observer + ?Sized,
{
    let mut failed = None;
    for (planned, command) in steps.iter().zip(commands) {
        if failed.is_some() {
            skip(observer, planned, "An earlier step failed.");
        } else if let Err(reason) = run_command_step(runner, observer, planned, command).await.result {
            failed = Some((planned.position, planned.key, reason));
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_quotes_the_reason_and_not_a_late_warning() {
        let quote = |lines: &[&str]| {
            let tail = lines.iter().map(|line| (*line).to_owned()).collect();
            failure_reason("bash step.sh", "exit status 1", &tail)
        };

        assert_eq!(
            quote(&["[err] The lists cannot be read.", "[warn] Attempt 3 of 3 failed."]),
            "`bash step.sh` failed with exit status 1: [err] The lists cannot be read."
        );
        assert_eq!(
            quote(&["Reading package lists...", "E: Unable to locate package"]),
            "`bash step.sh` failed with exit status 1: E: Unable to locate package"
        );
        assert_eq!(quote(&[]), "`bash step.sh` failed with exit status 1");
    }
}
