//! Storing the engine's step events while a plan runs.
//!
//! The engine calls its observer inline and synchronously, so [`run_observed`] hands it a channel
//! sender and writes the events to the database from a second future on the same task (the
//! application context stays available to it). Output lines of one step that arrive together are
//! written in one update.

use std::collections::HashMap;
use std::future::Future;

use sokmo_engine::{Observer, StepEvent, StepStatus as EngineStatus};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::models::StepStatus;

/// How much output one step keeps. Longer output keeps its end, where errors are.
const MAX_OUTPUT_BYTES: usize = 128 * 1024;

/// Where step updates go: `deployment_steps` or `provision_steps`.
pub trait StepSink {
    /// The step started running the command shown.
    fn started(&mut self, position: i16, label: &str, command: &str) -> impl Future<Output = laravel::Result<()>>;

    /// The step's output so far.
    fn output(&mut self, position: i16, output: &str) -> impl Future<Output = laravel::Result<()>>;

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

/// An engine observer that forwards every event to [`record`].
pub struct ChannelObserver(UnboundedSender<StepEvent>);

impl Observer for ChannelObserver {
    fn on_event(&mut self, event: StepEvent) {
        // The receiver lives until every event is read, so a send cannot fail here.
        let _ = self.0.send(event);
    }
}

/// An observer for the engine, and the events it receives for [`record`]. Run the plan and
/// `record` side by side with `tokio::join!`, and drop the observer when the plan ends: that ends
/// `record`.
pub fn channel() -> (ChannelObserver, UnboundedReceiver<StepEvent>) {
    let (sender, receiver) = mpsc::unbounded_channel();

    (ChannelObserver(sender), receiver)
}

/// Writes events to `sink` as they arrive, until the observer is dropped. A database error does
/// not stop the reading: the remaining events are still read, and the first error is returned.
pub async fn record<S: StepSink>(mut receiver: UnboundedReceiver<StepEvent>, sink: &mut S) -> laravel::Result<()> {
    let mut outputs: HashMap<i16, String> = HashMap::new();
    let mut first_error = None;
    let mut batch = Vec::new();

    while receiver.recv_many(&mut batch, 256).await > 0 {
        let mut pending_output: Vec<i16> = Vec::new();

        for event in batch.drain(..) {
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
                StepEvent::Output { position, line, .. } => {
                    let position = i16::from(position);
                    let output = outputs.entry(position).or_default();
                    push_line(output, &line.text);
                    if !pending_output.contains(&position) {
                        pending_output.push(position);
                    }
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
                        push_line(output, &message);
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
        let rest = output[cut..].find('\n').map_or(cut, |newline| cut + newline + 1);
        output.replace_range(..rest, "… earlier output trimmed …\n");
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

    #[test]
    fn long_output_keeps_its_end() {
        let mut output = String::new();
        for n in 0..20_000 {
            push_line(&mut output, &format!("line {n}"));
        }

        assert!(output.len() <= MAX_OUTPUT_BYTES);
        assert!(output.starts_with("… earlier output trimmed …\nline "));
        assert!(output.ends_with("line 19999\n"));
    }
}
