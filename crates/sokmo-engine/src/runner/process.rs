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
pub(super) const DRAIN_GRACE: Duration = Duration::from_secs(5);

/// What a started process gets on its standard input.
pub(crate) enum Input {
    /// These bytes and then the end, or only the end.
    Whole(Option<Vec<u8>>),
    /// Nothing, but no end either while someone listens. The system closes it when this program dies,
    /// so the other side notices that too.
    Held,
}

/// Starts `command` and returns its output stream. The process is killed when it outlives
/// `timeout`, or when the returned [`RunningCommand`] is dropped.
///
/// On Unix the command runs in a process group of its own, and stopping it kills the whole group.
/// `sh -c` (dash on Debian and Ubuntu) does not replace itself with the last command, so killing
/// only the shell would leave its children running and holding the output pipes open.
pub(crate) fn spawn(
    mut command: Command,
    program: &str,
    input: Input,
    timeout: Duration,
) -> Result<RunningCommand, RunnerError> {
    command
        .stdin(match input {
            Input::Whole(None) => Stdio::null(),
            _ => Stdio::piped(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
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
    let mut held = child.stdin.take();
    if let Input::Whole(Some(bytes)) = input
        && let Some(mut pipe) = held.take()
    {
        tokio::spawn(async move {
            // A command that exits without reading its input closes the pipe; that is not an error.
            let _ = pipe.write_all(&bytes).await;
            let _ = pipe.shutdown().await;
        });
    }

    let mut group = ProcessGroup::of(&child);
    let (exit_tx, exit) = oneshot::channel();
    tokio::spawn(async move {
        let mut exit_tx = exit_tx;
        let result = supervise(&mut child, &mut group, timeout, &mut exit_tx).await;
        drop(held);
        for mut reader in readers {
            if tokio::time::timeout(DRAIN_GRACE, &mut reader).await.is_err() {
                reader.abort();
            }
        }
        let _ = exit_tx.send(result);
    });

    Ok(RunningCommand::new(lines, exit))
}

/// Waits for the child, killing its process group on timeout or when nobody waits for the result
/// any more.
async fn supervise(
    child: &mut Child,
    group: &mut ProcessGroup,
    timeout: Duration,
    exit_tx: &mut oneshot::Sender<Result<CommandExit, RunnerError>>,
) -> Result<CommandExit, RunnerError> {
    tokio::select! {
        status = child.wait() => {
            // The child is reaped, so its ID may be reused: never signal the group after this.
            group.forget();
            status
                .map(|status| CommandExit { code: status.code() })
                .map_err(RunnerError::Wait)
        }
        () = tokio::time::sleep(timeout) => {
            group.kill();
            let _ = child.kill().await;
            Err(RunnerError::Timeout(timeout))
        }
        () = exit_tx.closed() => {
            group.kill();
            let _ = child.kill().await;
            Err(RunnerError::Lost)
        }
    }
}

/// The process group a child leads. Killing it stops the child and everything it started, unless
/// that moved to a group of its own. It is killed when dropped, such as when the runtime shuts
/// down before the child exits.
struct ProcessGroup {
    #[cfg(unix)]
    leader: Option<rustix::process::Pid>,
}

impl ProcessGroup {
    #[cfg_attr(not(unix), allow(unused_variables))]
    fn of(child: &Child) -> Self {
        Self {
            #[cfg(unix)]
            leader: child
                .id()
                .and_then(|id| i32::try_from(id).ok())
                .and_then(rustix::process::Pid::from_raw),
        }
    }

    /// Sends `SIGKILL` to every process in the group. Call it only before the leader is reaped:
    /// until then its ID, and so the group's, cannot belong to anyone else.
    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(leader) = self.leader.take() {
            // The group may already be gone; there is nothing more to do then.
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
    }

    /// Stops tracking the group, once the leader is reaped.
    fn forget(&mut self) {
        #[cfg(unix)]
        {
            self.leader = None;
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Sends each line of `pipe`. A line longer than [`MAX_LINE_BYTES`] is sent cut, and marked, as soon
/// as more than that has arrived. The rest of it is dropped, so memory stays bounded.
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
        let room = MAX_LINE_BYTES - line.len();
        let cut = !dropping && part.len() > room;
        if !dropping {
            line.extend_from_slice(&part[..part.len().min(room)]);
        }
        let used = end.map_or(chunk.len(), |at| at + 1);
        reader.consume(used);

        let complete = if end.is_some() {
            !std::mem::take(&mut dropping)
        } else {
            dropping |= cut;
            cut
        };
        if complete && send_line(&lines, stream, std::mem::take(&mut line), cut).await.is_err() {
            return;
        }
    }
    if !line.is_empty() && !dropping {
        let _ = send_line(&lines, stream, line, false).await;
    }
}

async fn send_line(
    lines: &mpsc::Sender<OutputLine>,
    stream: OutputStream,
    mut line: Vec<u8>,
    cut: bool,
) -> Result<(), mpsc::error::SendError<OutputLine>> {
    while matches!(line.last(), Some(b'\r')) {
        line.pop();
    }
    let text = String::from_utf8_lossy(&line).into_owned();
    lines.send(OutputLine { stream, text, cut }).await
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
        assert!(line.text.bytes().all(|b| b == b'a') && line.cut);

        // The rest of that line is dropped; the next line arrives whole.
        writer.write_all(b"aaa\r\nnext\r\n").await.unwrap();
        writer.write_all(&vec![b'b'; MAX_LINE_BYTES]).await.unwrap();
        writer.write_all(b"\nlast").await.unwrap();
        drop(writer);
        assert_eq!(rx.recv().await.unwrap(), OutputLine::stdout("next"));
        // A line that just fits is whole.
        assert_eq!(rx.recv().await.unwrap(), OutputLine::stdout("b".repeat(MAX_LINE_BYTES)));
        assert_eq!(rx.recv().await.unwrap(), OutputLine::stdout("last"));
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn the_answers_about_400_php_sites_arrive_whole() {
        use crate::php::extensions::PhpExtensions;
        use crate::php::settings::PhpSettings;
        use crate::php::usage::{self, Peak, PhpUsage, SiteUsage, Times};
        use crate::php::{ChosenPhp, InstalledPhp, PhpStatus, PhpVersion, SiteExtensions};

        async fn read(answer: &impl serde::Serialize) -> String {
            let text = crate::agent::answer(answer).unwrap();
            let (tx, mut rx) = mpsc::channel(8);
            let reader = tokio::spawn(async move { forward_lines(text.as_bytes(), OutputStream::Stdout, tx).await });
            let mut lines = Vec::new();
            while let Some(line) = rx.recv().await {
                lines.push(line.text);
            }
            reader.await.unwrap();
            lines.join("\n")
        }

        let sites = 1_000..1_400;
        let settings = PhpSettings {
            memory: Some(512),
            job_memory: Some(1024),
            ..PhpSettings::default()
        };
        let status = PhpStatus {
            terminal: Some(PhpVersion::V8_5),
            suggested: Some(PhpVersion::V8_5),
            other_php: None,
            versions: vec![InstalledPhp {
                version: PhpVersion::V8_5,
                release: Some("8.5.1".into()),
                ready: true,
                sites: sites.clone().collect(),
                in_use: true,
                differences: None,
            }]
            .into(),
            settings: sites
                .clone()
                .map(|site| ChosenPhp { site, settings })
                .collect::<Vec<_>>()
                .into(),
            extensions: Vec::new().into(),
            record_errors: Vec::new(),
            site_extensions: sites
                .clone()
                .map(|site| SiteExtensions {
                    site,
                    on: PhpExtensions::default(),
                    until: Some(1_766_556_000),
                    failing: vec!["redis".into()],
                })
                .collect::<Vec<_>>()
                .into(),
        };
        assert_eq!(PhpStatus::parse(&read(&status).await), Some(status));

        let (peak, times) = (Peak { most: 1, at: 2 }, Times { count: 3, last: 4 });
        let numbers: Vec<_> = sites
            .map(|site| SiteUsage {
                log_read_at: Some(1_766_556_000),
                failures_since: Some(1_766_556_000),
                log_file: Some(1_200_000_000),
                site,
                read_at: 1_766_556_000,
                running: Some(4),
                usage: PhpUsage {
                    memory: Some(peak),
                    busy: Some(peak),
                    slowest: Some(peak),
                    full: Some(times),
                    ..PhpUsage::default()
                },
            })
            .collect();
        assert_eq!(usage::parse(&read(&numbers).await), Some(numbers));
    }
}
