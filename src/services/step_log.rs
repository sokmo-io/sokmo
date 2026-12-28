//! Storing the engine's step events while a plan runs.
//!
//! The engine calls its observer inline and synchronously, so [`channel`] hands it a queue and
//! [`record`] writes the events to the database from a second future on the same task (the
//! application context stays available to it). Output lines of one step that arrive together are
//! written in one update. While they wait they are one text with the limit of a step's output, so a
//! step that prints faster than the database writes costs no memory. Every other event stays.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use sokmo_engine::step::NEXT_COMMAND;
use sokmo_engine::{Observer, StepEvent, StepStatus as EngineStatus};
use tokio::sync::Notify;

use crate::models::StepStatus;

/// How much output one step keeps. Longer output keeps its end, where errors are.
const MAX_OUTPUT_BYTES: usize = 128 * 1024;

/// Stands where lines are missing, which can be in the middle.
const LEFT_OUT: &str = "[Sokmo left out lines here: this output is too long, and its end matters most.]\n";

/// Where step updates go: `deployment_steps` or `provision_steps`.
pub trait StepSink {
    /// Deployment logs distinguish the engine's explanation from the command's output.
    const MARK_FAILURE: bool = false;

    /// The step started running the command shown.
    fn started(&mut self, position: i16, label: &str, command: &str) -> impl Future<Output = laravel::Result<()>>;

    /// The step's output so far.
    fn output(&mut self, position: i16, output: &str) -> impl Future<Output = laravel::Result<()>>;

    /// The command to keep with a failed step that ran several.
    fn failed_command(&mut self, _position: i16, _command: &'static str) {}

    /// The step ended, or was skipped.
    fn finished(
        &mut self,
        position: i16,
        status: StepStatus,
        output: &str,
        duration_ms: i32,
    ) -> impl Future<Output = laravel::Result<()>>;

    /// The server restarts now, as a part of this step. Only a setup does this.
    fn restarting(&mut self, _position: i16) -> impl Future<Output = laravel::Result<()>> {
        async { Ok(()) }
    }

    /// The release says what compiled it, such as `Go 1.27.1`. Only a deploy reports this.
    fn built_with(&mut self, _version: &str) -> impl Future<Output = laravel::Result<()>> {
        async { Ok(()) }
    }
}

/// An engine observer that hands every event to [`record`].
pub struct ChannelObserver(Arc<Queue>);

/// The events that [`record`] did not take yet.
pub struct Events(Arc<Queue>);

#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    changed: Notify,
}

#[derive(Default)]
struct Waiting {
    events: VecDeque<Waits>,
    ended: bool,
}

enum Waits {
    /// Lines of one step that came right after each other.
    Output(i16, String),
    Event(StepEvent),
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Waiting {
    fn output(&mut self, position: u8, line: &str) {
        let position = i16::from(position);
        match self.events.back_mut() {
            Some(Waits::Output(same, text)) if *same == position => push_line(text, line),
            _ => self.events.push_back(Waits::Output(position, format!("{line}\n"))),
        }
    }
}

impl Observer for ChannelObserver {
    fn on_event(&mut self, event: StepEvent) {
        let mut waiting = self.0.lock();
        match event {
            StepEvent::Output { position, line, .. } => waiting.output(position, &line.text),
            StepEvent::NextCommand { position } => waiting.output(position, NEXT_COMMAND),
            event => waiting.events.push_back(Waits::Event(event)),
        }
        drop(waiting);
        self.0.changed.notify_one();
    }
}

impl Drop for ChannelObserver {
    fn drop(&mut self) {
        self.0.lock().ended = true;
        self.0.changed.notify_one();
    }
}

impl Events {
    /// Everything that came since the last time, or `None` after the observer is gone.
    async fn next(&mut self) -> Option<VecDeque<Waits>> {
        loop {
            {
                let mut waiting = self.0.lock();
                if !waiting.events.is_empty() {
                    return Some(std::mem::take(&mut waiting.events));
                }
                if waiting.ended {
                    return None;
                }
            }
            self.0.changed.notified().await;
        }
    }
}

/// An observer for the engine, and the events it receives for [`record`]. Run the plan and
/// `record` side by side with `tokio::join!`, and drop the observer when the plan ends: that ends
/// `record`.
pub fn channel() -> (ChannelObserver, Events) {
    let queue = Arc::new(Queue::default());

    (ChannelObserver(queue.clone()), Events(queue))
}

/// Writes events to `sink` as they arrive, until the observer is dropped. A database error does
/// not stop the reading: the remaining events are still read, and the first error is returned.
pub async fn record<S: StepSink>(mut events: Events, sink: &mut S) -> laravel::Result<()> {
    let mut outputs: HashMap<i16, String> = HashMap::new();
    let mut first_error = None;

    while let Some(batch) = events.next().await {
        let mut pending_output: Vec<i16> = Vec::new();

        for event in batch {
            let event = match event {
                Waits::Output(position, text) => {
                    let text = text.strip_suffix('\n').unwrap_or(&text);
                    push_line(outputs.entry(position).or_default(), text);
                    if !pending_output.contains(&position) {
                        pending_output.push(position);
                    }
                    continue;
                }
                Waits::Event(event) => event,
            };
            let result = match event {
                StepEvent::Started {
                    position,
                    label,
                    command,
                    ..
                } => {
                    let position = i16::from(position);
                    outputs.insert(position, String::new());
                    sink.started(position, label, &command).await
                }
                StepEvent::Output { .. } | StepEvent::NextCommand { .. } => Ok(()),
                StepEvent::FailedCommand { position, command } => {
                    sink.failed_command(position.into(), command);
                    Ok(())
                }
                StepEvent::Finished {
                    position,
                    status,
                    duration,
                    message,
                    ..
                } => {
                    let position = i16::from(position);
                    pending_output.retain(|pending| *pending != position);
                    let output = outputs.entry(position).or_default();
                    if let Some(message) = message {
                        if S::MARK_FAILURE && status == EngineStatus::Failed {
                            push_line(output, &failure_message(&message));
                        } else {
                            push_line(output, &message);
                        }
                    }
                    let duration_ms = i32::try_from(duration.as_millis()).unwrap_or(i32::MAX);
                    sink.finished(position, status_of(status), output, duration_ms).await
                }
                StepEvent::Restarting { position } => sink.restarting(position.into()).await,
                StepEvent::BuiltWith(version) => sink.built_with(&version).await,
            };
            keep_first(&mut first_error, result);
        }

        for position in pending_output {
            let output = outputs.get(&position).map(String::as_str).unwrap_or_default();
            let result = sink.output(position, output).await;
            keep_first(&mut first_error, result);
        }
    }

    first_error.map_or(Ok(()), Err)
}

const EXPLANATION: &str = "[Sokmo] ";

pub(crate) fn explanation(line: &str) -> Option<&str> {
    line.strip_prefix(EXPLANATION)
}

pub(crate) fn last_line(output: &str) -> Option<&str> {
    output
        .lines()
        .rev()
        .map(str::trim_start)
        .find(|line| *line != NEXT_COMMAND && !explanation(line).unwrap_or(line).trim().is_empty())
        .map(str::trim_end)
}

pub(crate) fn plain_output(output: &str) -> String {
    lines(output).map(|(line, _)| line).collect()
}

/// Visible text with line endings, and whether the last command printed it.
pub(crate) fn lines(output: &str) -> impl Iterator<Item = (&str, bool)> {
    let boundary = |line: &str| line.trim_end() == NEXT_COMMAND;
    let mut remaining = output.lines().filter(|line| boundary(line)).count();
    output.split_inclusive('\n').filter_map(move |line| {
        if boundary(line) {
            remaining -= 1;
            return None;
        }
        Some(match explanation(line) {
            Some(message) => (message, false),
            None => (line, remaining == 0),
        })
    })
}

pub(crate) fn failure_message(message: &str) -> String {
    format!("{EXPLANATION}{}", message.replace('\n', &format!("\n{EXPLANATION}")))
}

fn keep_first(first: &mut Option<laravel::Error>, result: laravel::Result<()>) {
    if let Err(error) = result
        && first.is_none()
    {
        tracing::error!(%error, "could not store a step update");
        *first = Some(error);
    }
}

fn push_line(output: &mut String, line: &str) {
    output.push_str(line);
    output.push('\n');

    if output.len() > MAX_OUTPUT_BYTES {
        let mut cut = output.len() - MAX_OUTPUT_BYTES / 2;
        while !output.is_char_boundary(cut) {
            cut += 1;
        }
        let mut rest = output[cut..].find('\n').map_or(cut, |newline| cut + newline + 1);
        // Lines that waited can begin with a gap of their own.
        if output[rest..].starts_with(LEFT_OUT) {
            rest += LEFT_OUT.len();
        }
        output.replace_range(..rest, LEFT_OUT);
    }
}

pub fn status_of(status: EngineStatus) -> StepStatus {
    match status {
        EngineStatus::Pending => StepStatus::Pending,
        EngineStatus::Running => StepStatus::Running,
        EngineStatus::Ok => StepStatus::Ok,
        EngineStatus::Failed => StepStatus::Failed,
        EngineStatus::Skipped => StepStatus::Skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Seen(Vec<String>);

    impl StepSink for Seen {
        const MARK_FAILURE: bool = true;

        async fn started(&mut self, position: i16, _: &str, _: &str) -> laravel::Result<()> {
            self.0.push(format!("started {position}"));
            Ok(())
        }

        async fn output(&mut self, position: i16, output: &str) -> laravel::Result<()> {
            self.0.push(format!("output {position} {}", output.len()));
            Ok(())
        }

        async fn finished(&mut self, position: i16, _: StepStatus, output: &str, _: i32) -> laravel::Result<()> {
            self.0.push(format!(
                "finished {position} {}",
                output.lines().last().unwrap_or_default()
            ));
            Ok(())
        }
    }

    #[test]
    fn saved_explanations_are_plain_in_alerts_and_logs() {
        let output = "sokmo:next\nDone\n[Sokmo] No access.\n[Sokmo] Check the app.\n[Sokmo] \n";
        assert_eq!(last_line(output).and_then(explanation), Some("Check the app."));
        assert_eq!(plain_output(output), "Done\nNo access.\nCheck the app.\n\n");
    }

    #[tokio::test]
    async fn a_failure_without_output_keeps_the_explanation_distinct() {
        let (mut observer, events) = channel();
        observer.on_event(StepEvent::Finished {
            position: 1,
            key: "build",
            status: EngineStatus::Failed,
            duration: std::time::Duration::ZERO,
            message: Some("A command of the build failed. The log says why.".into()),
        });
        drop(observer);
        let mut seen = Seen::default();
        record(events, &mut seen).await.unwrap();
        assert_eq!(
            seen.0,
            ["finished 1 [Sokmo] A command of the build failed. The log says why."]
        );
    }

    #[tokio::test]
    async fn output_that_waits_has_a_limit_and_no_step_is_lost() {
        let (mut observer, events) = channel();
        let queue = events.0.clone();
        for position in 1..=3 {
            observer.on_event(StepEvent::Started {
                position,
                key: "build",
                label: "Build",
                command: "build".into(),
            });
            for n in 0..20_000 {
                observer.on_event(StepEvent::Output {
                    position,
                    key: "build",
                    line: sokmo_engine::OutputLine::stdout(format!("line {n}")),
                });
            }
            observer.on_event(StepEvent::Finished {
                position,
                key: "build",
                status: EngineStatus::Ok,
                duration: std::time::Duration::ZERO,
                message: None,
            });
        }
        drop(observer);
        {
            let waiting = queue.lock();
            assert_eq!(waiting.events.len(), 9);
            for event in &waiting.events {
                assert!(!matches!(event, Waits::Output(_, text) if text.len() > MAX_OUTPUT_BYTES));
            }
        }
        let mut seen = Seen::default();
        record(events, &mut seen).await.unwrap();
        let expected: Vec<String> = (1..=3)
            .flat_map(|n| [format!("started {n}"), format!("finished {n} line 19999")])
            .collect();
        assert_eq!(seen.0, expected);
    }

    struct Text(String);
    impl StepSink for Text {
        async fn started(&mut self, _: i16, _: &str, _: &str) -> laravel::Result<()> {
            Ok(())
        }

        async fn output(&mut self, _: i16, output: &str) -> laravel::Result<()> {
            output.clone_into(&mut self.0);
            Ok(())
        }

        async fn finished(&mut self, _: i16, _: StepStatus, _: &str, _: i32) -> laravel::Result<()> {
            Ok(())
        }
    }
    #[tokio::test]
    async fn an_earlier_command_stays_in_the_log_but_cannot_explain_a_silent_failure() {
        let (mut observer, events) = channel();
        observer.on_event(StepEvent::Output {
            position: 1,
            key: "migrate",
            line: sokmo_engine::OutputLine::stdout("Error: handled"),
        });
        observer.on_event(StepEvent::NextCommand { position: 1 });
        drop(observer);
        let mut text = Text(String::new());
        record(events, &mut text).await.unwrap();
        assert_eq!(lines(&text.0).collect::<Vec<_>>(), [("Error: handled\n", false)]);
    }

    #[tokio::test]
    async fn empty_lines_stay_when_the_output_pauses() {
        let (mut observer, events) = channel();
        let mut text = Text(String::new());
        let prints = async move {
            for part in [&["Preparing", "", ""][..], &["Finished"]] {
                for line in part {
                    observer.on_event(StepEvent::Output {
                        position: 1,
                        key: "build",
                        line: sokmo_engine::OutputLine::stdout(*line),
                    });
                }
                // The recorder takes what is there.
                tokio::task::yield_now().await;
            }
        };
        let (_, recorded) = tokio::join!(prints, record(events, &mut text));
        recorded.unwrap();
        assert_eq!(text.0, "Preparing\n\n\nFinished\n");
    }

    #[test]
    fn two_gaps_next_to_each_other_are_one() {
        let mut waited = String::new();
        for n in 0..9 {
            push_line(&mut waited, &format!("{n}{}", "a".repeat(16_382)));
        }
        assert!(waited.starts_with(LEFT_OUT));
        let mut output = String::new();
        for _ in 0..5 {
            push_line(&mut output, &"b".repeat(16_373));
        }
        push_line(&mut output, waited.trim_end_matches('\n'));
        assert_eq!(output.matches(LEFT_OUT).count(), 1);
        assert!(!output.contains('b') && output.lines().last().unwrap().starts_with('8'));
    }

    #[test]
    fn long_output_keeps_its_end() {
        let mut output = String::new();
        for n in 0..20_000 {
            push_line(&mut output, &format!("line {n}"));
        }

        assert!(output.len() <= MAX_OUTPUT_BYTES);
        assert_eq!(output.matches(LEFT_OUT).count(), 1);
        assert!(output.starts_with(&format!("{LEFT_OUT}line ")));
        assert!(output.ends_with("line 19999\n"));
    }
}
