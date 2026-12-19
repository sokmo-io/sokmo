//! Starts a local process and streams its output, shared by the SSH and local runners.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

use super::{CommandExit, OutputLine, OutputStream, RunningCommand};
use crate::error::RunnerError;

/// Lines longer than this are cut, so one runaway line cannot fill memory.
const MAX_LINE_BYTES: usize = 16 * 1024;

/// How long to wait for the output pipes to close after the process exits. A background process
/// that kept the pipes open would otherwise hold the step forever.
const DRAIN_GRACE: Duration = Duration::from_secs(5);

/// Starts `command` and returns its output stream. The process is killed when it outlives
/// `timeout`, or when the returned [`RunningCommand`] is dropped.
pub(crate) fn spawn(
    mut command: Command,
    program: &str,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<RunningCommand, RunnerError> {
    command
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|source| RunnerError::Spawn {
        program: program.to_owned(),
        source,
    })?;

    let (line_tx, lines) = mpsc::channel(256);
    let mut readers = Vec::with_capacity(2);
    if let Some(stdout) = child.stdout.take() {
        readers.push(tokio::spawn(forward_lines(
            stdout,
            OutputStream::Stdout,
            line_tx.clone(),
        )));
    }
    if let Some(stderr) = child.stderr.take() {
        readers.push(tokio::spawn(forward_lines(stderr, OutputStream::Stderr, line_tx)));
    }
    if let (Some(mut pipe), Some(bytes)) = (child.stdin.take(), stdin) {
        tokio::spawn(async move {
            // A command that exits without reading its input closes the pipe; that is not an error.
            let _ = pipe.write_all(&bytes).await;
            let _ = pipe.shutdown().await;
        });
    }

    let (exit_tx, exit) = oneshot::channel();
    tokio::spawn(async move {
        let mut exit_tx = exit_tx;
        let result = supervise(&mut child, timeout, &mut exit_tx).await;
        for mut reader in readers {
            if tokio::time::timeout(DRAIN_GRACE, &mut reader).await.is_err() {
                reader.abort();
            }
        }
        let _ = exit_tx.send(result);
    });

    Ok(RunningCommand::new(lines, exit))
}

/// Waits for the child, killing it on timeout or when nobody waits for the result any more.
async fn supervise(
    child: &mut Child,
    timeout: Duration,
    exit_tx: &mut oneshot::Sender<Result<CommandExit, RunnerError>>,
) -> Result<CommandExit, RunnerError> {
    tokio::select! {
        status = child.wait() => status
            .map(|status| CommandExit { code: status.code() })
            .map_err(RunnerError::Wait),
        () = tokio::time::sleep(timeout) => {
            let _ = child.kill().await;
            Err(RunnerError::Timeout(timeout))
        }
        () = exit_tx.closed() => {
            let _ = child.kill().await;
            Err(RunnerError::Lost)
        }
    }
}

/// Sends each line of `pipe`. A line longer than [`MAX_LINE_BYTES`] is sent cut as soon as that
/// much has arrived, and the rest of it is dropped, so memory stays bounded.
async fn forward_lines(pipe: impl AsyncRead + Unpin, stream: OutputStream, lines: mpsc::Sender<OutputLine>) {
    let mut reader = BufReader::new(pipe);
    let mut line = Vec::new();
    // Dropping the rest of a line that was already sent cut.
    let mut dropping = false;
    loop {
        let chunk = match reader.fill_buf().await {
            Ok([]) | Err(_) => break,
            Ok(chunk) => chunk,
        };
        let end = chunk.iter().position(|&b| b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        if !dropping {
            let room = MAX_LINE_BYTES - line.len();
            line.extend_from_slice(&part[..part.len().min(room)]);
        }
        let used = end.map_or(chunk.len(), |at| at + 1);
        reader.consume(used);

        let complete = if end.is_some() {
            !std::mem::take(&mut dropping)
        } else if !dropping && line.len() >= MAX_LINE_BYTES {
            dropping = true;
            true
        } else {
            false
        };
        if complete && send_line(&lines, stream, std::mem::take(&mut line)).await.is_err() {
            return;
        }
    }
    if !line.is_empty() && !dropping {
        let _ = send_line(&lines, stream, line).await;
    }
}

async fn send_line(
    lines: &mpsc::Sender<OutputLine>,
    stream: OutputStream,
    mut line: Vec<u8>,
) -> Result<(), mpsc::error::SendError<OutputLine>> {
    while matches!(line.last(), Some(b'\r')) {
        line.pop();
    }
    let text = String::from_utf8_lossy(&line).into_owned();
    lines.send(OutputLine { stream, text }).await
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;

    /// A line is cut at `MAX_LINE_BYTES` as soon as that much has arrived, without holding the
    /// rest of it in memory while waiting for its end.
    #[tokio::test]
    async fn a_runaway_line_is_cut_without_waiting_for_its_end() {
        let (mut writer, reader) = tokio::io::duplex(256 * 1024);
        let (tx, mut rx) = mpsc::channel(8);
        tokio::spawn(forward_lines(reader, OutputStream::Stdout, tx));
        writer.write_all(&vec![b'a'; MAX_LINE_BYTES * 3]).await.unwrap();
        let line = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("the cut line arrives before the line ends")
            .unwrap();
        assert_eq!(line.text.len(), MAX_LINE_BYTES);
        assert!(line.text.bytes().all(|b| b == b'a'));

        // The rest of that line is dropped; the next line arrives whole.
        writer.write_all(b"aaa\r\nnext\r\nlast").await.unwrap();
        drop(writer);
        assert_eq!(rx.recv().await.unwrap().text, "next");
        assert_eq!(rx.recv().await.unwrap().text, "last");
        assert!(rx.recv().await.is_none());
    }
}
