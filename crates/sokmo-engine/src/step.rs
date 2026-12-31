//! Steps, their statuses, and the events a plan reports while it runs.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use crate::runner::{OutputLine, OutputRoom, OutputStream, RemoteCommand, Runner};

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
    /// Output from here belongs to another command of this step.
    NextCommand {
        /// The step's place, from 1.
        position: u8,
    },
    /// One command of a step with several commands failed.
    FailedCommand {
        /// The step's place, from 1.
        position: u8,
        /// The command that stopped the step.
        command: &'static str,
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

/// Between the commands of one step. What the one before said is no reason for a failure of the next.
pub const NEXT_COMMAND: &str = "sokmo:next";

/// Sokmo's scripts print a handful of control lines, and one for each SSH key of a server. Of more than
/// this, as many of the first and of the last stay: a script says both how it began and how it ended.
const CONTROL_LINES: usize = 500;

/// An answer names a few pages and what they said.
const ANSWER_ROOM: OutputRoom = OutputRoom::new(20_000, 1024 * 1024);

/// Stands behind the beginning of a line that was too long.
const LINE_CUT: &str = " [Sokmo left out the rest of this line.]";

/// How many of the last output lines a failure message quotes from.
const TAIL_LINES: usize = 20;

/// What running one command step produced.
pub(crate) struct StepRun {
    /// `Ok` when the command exited with 0; otherwise the reason it failed.
    pub result: Result<(), String>,
    /// The connection ended before the command did, so it may have run or not.
    pub lost: bool,
    /// A nonzero exit code and the last diagnostic, for scripts with a reason for each code.
    pub failure: Option<(i32, Option<String>)>,
    /// The last command of the step said that it could not write because a disk is full.
    pub no_space: bool,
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
    run(runner, observer, step, command, None, &[]).await
}

/// Like [`run_command`]. The `wanted` control lines stay wherever they are, also in a very long list.
pub(crate) async fn run_command_wanting(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
    wanted: &[String],
) -> StepRun {
    run(runner, observer, step, command, None, wanted).await
}

/// For a command whose standard output is an answer for the engine. Only its errors are shown.
pub(crate) async fn run_command_answer(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
) -> (StepRun, String) {
    let mut answer = String::new();
    let run = run(runner, observer, step, command, Some(&mut answer), &[]).await;
    (run, answer)
}

async fn run(
    runner: &(impl Runner + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    step: &PlannedStep,
    command: &RemoteCommand,
    mut answer: Option<&mut String>,
    wanted: &[String],
) -> StepRun {
    let mut tail = VecDeque::with_capacity(TAIL_LINES);
    let mut control = Vec::new();
    let mut kept = Vec::new();
    let mut answer_room = ANSWER_ROOM;
    let mut too_long = false;

    let mut failure = None;
    let mut no_space = false;
    let mut lost = false;
    let result = match runner.run(command).await {
        Err(error) => {
            lost = true;
            Err(error.to_string())
        }
        Ok(mut running) => {
            while let Some(mut line) = running.next_line().await {
                if line.stream == OutputStream::Stdout
                    && let Some(answer) = &mut answer
                {
                    // The rest is still read, so that the command can end.
                    too_long |= !answer_room.take(&line);
                    if !too_long {
                        answer.push_str(&line.text);
                        answer.push('\n');
                    }
                    continue;
                }
                if line.stream == OutputStream::Stdout
                    && let Some(message) = line.text.strip_prefix(CONTROL_PREFIX)
                {
                    if line.text == NEXT_COMMAND {
                        tail.clear();
                        no_space = false;
                        observer.on_event(StepEvent::NextCommand {
                            position: step.position,
                        });
                        continue;
                    }
                    if control.len() == 2 * CONTROL_LINES {
                        let gone = control.remove(CONTROL_LINES);
                        if wanted.contains(&gone) && !kept.contains(&gone) {
                            kept.push(gone);
                        }
                    }
                    control.push(message.to_owned());
                    continue;
                }
                if line.cut {
                    line.text.push_str(LINE_CUT);
                }
                no_space |= says_no_space(&line.text);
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
                Ok(exit) if exit.success() && too_long => {
                    Err(format!("`{}` answered with more than Sokmo reads", command.display))
                }
                Ok(exit) if exit.success() => Ok(()),
                Ok(exit) => {
                    // 255 is ssh's own error. Without a code, a signal ended ssh, and the server goes on.
                    lost = matches!(exit.code, None | Some(255));
                    failure = exit.code.map(|code| (code, diagnostic(&tail).cloned()));
                    Err(failure_reason(&command.display, &exit.describe(), &tail))
                }
                Err(error) => {
                    lost = true;
                    Err(failure_reason(&command.display, &error.to_string(), &tail))
                }
            }
        }
    };

    control.extend(kept);
    StepRun {
        result,
        lost,
        control,
        failure,
        no_space,
    }
}

/// The error of a write as programs print it: after a colon, as PHP says it with the number, as a Rust error prints
/// itself, and as unzip says it. The same words in the name of a file are none.
fn says_no_space(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    [
        ": no space left on device",
        "errno=28 no space left on device",
        "message: \"no space left on device\"",
        "write error (disk full?)",
    ]
    .iter()
    .any(|words| line.contains(words))
}

fn diagnostic(tail: &VecDeque<String>) -> Option<&String> {
    // Our scripts say why they stopped in one line. A warning on standard output can arrive after it.
    tail.iter().rfind(|line| line.starts_with("[err] ")).or(tail.back())
}

fn failure_reason(display: &str, how: &str, tail: &VecDeque<String>) -> String {
    match diagnostic(tail) {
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

    async fn run_with(output: Vec<OutputLine>, answers: bool) -> (StepRun, String) {
        run_that(crate::FakeResponse::ok(), output, answers).await
    }

    async fn run_that(mut response: crate::FakeResponse, output: Vec<OutputLine>, answers: bool) -> (StepRun, String) {
        response.output = output;
        let runner = crate::FakeRunner::new();
        runner.on_key("test", response);
        let command = RemoteCommand {
            key: "test".to_owned(),
            script: String::new(),
            display: "ask".to_owned(),
            stdin: None,
            timeout: Duration::from_secs(1),
        };
        let step = PlannedStep {
            position: 1,
            key: "test",
            label: "Test",
            command: "ask".to_owned(),
        };
        let mut seen = |_: StepEvent| {};
        if answers {
            run_command_answer(&runner, &mut seen, &step, &command).await
        } else {
            (run_command(&runner, &mut seen, &step, &command).await, String::new())
        }
    }

    #[tokio::test]
    async fn control_lines_keep_the_first_and_the_last() {
        let lines = (0..5_000).map(|n| OutputLine::stdout(format!("{CONTROL_PREFIX}{n}")));
        let (run, _) = run_with(lines.collect(), false).await;
        assert!(run.result.is_ok());
        assert_eq!(run.control.len(), 2 * CONTROL_LINES);
        assert_eq!((run.control[0].as_str(), run.control[999].as_str()), ("0", "4999"));
    }

    #[tokio::test]
    async fn a_reason_that_was_cut_says_so() {
        let mut line = OutputLine::stderr("[err] a long reason");
        line.cut = true;
        let output = vec![line, OutputLine::stdout("later")];
        let (run, _) = run_that(crate::FakeResponse::exit(1), output, false).await;
        let reason = run.result.unwrap_err();
        assert!(
            reason.ends_with("a long reason [Sokmo left out the rest of this line.]"),
            "{reason}"
        );
    }

    #[tokio::test]
    async fn an_answer_that_is_too_long_fails_the_step() {
        let lines = |count| vec![OutputLine::stdout("x".repeat(1000)); count];
        let (run, answer) = run_with(lines(1_000), true).await;
        assert!(run.result.is_ok() && answer.len() == 1_001_000);
        let (run, answer) = run_with(lines(3_000), true).await;
        assert_eq!(run.result.unwrap_err(), "`ask` answered with more than Sokmo reads");
        assert!(answer.len() < 1_100_000);
    }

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
