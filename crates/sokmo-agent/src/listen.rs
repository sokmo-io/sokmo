//! Runs programs such as apt, and passes on what they print while they work.

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use sokmo_engine::job::plain_line;

/// Hears each line, and `None` about once a second, also while nothing is printed.
pub type Hear<'a> = &'a dyn Fn(Option<&str>);

const TICK: Duration = Duration::from_secs(1);
/// For a program whose memory is looked at meanwhile.
pub const OFTEN: Duration = Duration::from_millis(250);
/// What comes after this in one line is dropped.
const LONGEST_LINE: usize = 4096;
/// apt's errors are short. More than this comes only from something broken.
const MOST_ERRORS: usize = 1024 * 1024;
/// How often to read after the end of the program, when something it started still prints.
const LAST_READS: u32 = 64;

/// One end of a pipe, and the line that is not complete yet.
struct Pipe {
    file: Option<File>,
    line: Vec<u8>,
    clean: fn(&str) -> String,
}

impl Pipe {
    fn new(end: Option<impl Into<OwnedFd>>, clean: fn(&str) -> String) -> Self {
        Self {
            file: end.map(|end| File::from(end.into())),
            line: Vec::new(),
            clean,
        }
    }

    /// Reads once and hears every line that ends. Returns what was read.
    fn read<'b>(&mut self, buffer: &'b mut [u8], hear: Hear) -> &'b [u8] {
        let read = match self.file.as_mut().map(|file| file.read(buffer)) {
            Some(Ok(read)) if read > 0 => read,
            Some(Err(error)) if error.kind() == ErrorKind::Interrupted => return &[],
            // apt must not be left alone because its words cannot be read.
            _ => {
                self.file = None;
                self.end_line(hear);
                return &[];
            }
        };
        let data = &buffer[..read];
        for byte in data {
            match byte {
                // Progress goes back to the start of its line.
                b'\n' | b'\r' => self.end_line(hear),
                byte if self.line.len() < LONGEST_LINE => self.line.push(*byte),
                _ => {}
            }
        }
        data
    }

    fn end_line(&mut self, hear: Hear) {
        let line = (self.clean)(&String::from_utf8_lossy(&self.line));
        self.line.clear();
        if !line.is_empty() {
            hear(Some(&line));
        }
    }
}

/// Whether the command ended well, and its errors. After the start nothing here gives up before the
/// command ended: a dpkg that nobody waits for leaves apt broken.
pub fn run(command: &mut Command, hear: Hear) -> Result<(bool, String)> {
    let (status, errors) = run_with(command, &[], TICK, plain_line, hear)?;
    Ok((status.success(), errors))
}

/// The same with an input, which has to fit into a pipe, with another pause between two silences, and with
/// what makes a line fit to be read.
pub fn run_with(
    command: &mut Command,
    input: &[u8],
    tick: Duration,
    clean: fn(&str) -> String,
    hear: Hear,
) -> Result<(ExitStatus, String)> {
    let mut child = command
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {}", command.get_program().display()))?;
    if let Some(mut stdin) = child.stdin.take()
        && let Err(error) = stdin.write_all(input)
        && error.kind() != ErrorKind::BrokenPipe
    {
        return Err(error.into());
    }
    let mut pipes = [
        Pipe::new(child.stdout.take(), clean),
        Pipe::new(child.stderr.take(), clean),
    ];
    let mut errors = Vec::new();
    let mut buffer = vec![0; 16 * 1024];
    let mut ticked = Instant::now();
    let mut last_reads = 0;
    while pipes.iter().any(|pipe| pipe.file.is_some()) {
        // A service that a package started can hold the pipes open for good.
        let ended = child.try_wait()?.is_some();
        if ended {
            last_reads += 1;
        }
        let wait = if ended { Duration::ZERO } else { tick };
        let ready = readable(&pipes, wait);
        if ended && (last_reads > LAST_READS || !ready.contains(&true)) {
            break;
        }
        for (at, pipe) in pipes.iter_mut().enumerate().filter(|(at, _)| ready[*at]) {
            let data = pipe.read(&mut buffer, hear);
            if at == 1 {
                let room = MOST_ERRORS.saturating_sub(errors.len());
                errors.extend_from_slice(&data[..data.len().min(room)]);
            }
        }
        if ticked.elapsed() >= tick {
            hear(None);
            ticked = Instant::now();
        }
    }
    for pipe in &mut pipes {
        pipe.end_line(hear);
    }
    let status = child.wait()?;
    Ok((status, String::from_utf8_lossy(&errors).into_owned()))
}

/// Which pipes have something to read, or their end.
fn readable(pipes: &[Pipe; 2], wait: Duration) -> [bool; 2] {
    let mut entries = [&pipes[0], &pipes[1]].map(|pipe| libc::pollfd {
        // A negative one is left out.
        fd: pipe.file.as_ref().map_or(-1, AsRawFd::as_raw_fd),
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: `entries` lives longer than the call and its length is right.
    let ready = unsafe {
        libc::poll(
            entries.as_mut_ptr(),
            entries.len() as libc::nfds_t,
            wait.as_millis() as libc::c_int,
        )
    };
    // An error is a signal that came meanwhile.
    entries.map(|entry| ready > 0 && entry.revents != 0)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    fn heard(script: &str) -> (Vec<String>, (bool, String)) {
        let lines = RefCell::new(Vec::new());
        let result = run(Command::new("/bin/sh").args(["-c", script]), &|line| {
            lines.borrow_mut().extend(line.map(String::from));
        });
        (lines.into_inner(), result.unwrap())
    }

    #[test]
    fn both_outputs_are_heard_line_by_line_and_errors_are_kept_as_they_are() {
        let (lines, (succeeded, errors)) = heard(
            r"printf 'Reading 1%%\rReading 2%%\r\n\033[1mbold\033[0m\n\nno end'; printf 'E: \033[31mbad\n' >&2; exit 3",
        );
        assert!(!succeeded);
        assert_eq!(errors, "E: \u{1b}[31mbad\n");
        for line in ["Reading 1%", "Reading 2%", "bold", "no end", "E: bad"] {
            assert!(lines.iter().any(|heard| heard == line), "{line}: {lines:?}");
        }
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn a_line_without_an_end_and_a_flood_take_no_memory_and_no_hang() {
        let (lines, (succeeded, errors)) = heard(
            "head -c 3000000 /dev/zero | tr '\\0' x; echo; head -c 3000000 /dev/zero | tr '\\0' y >&2; \
             yes 'Setting up a (1) ...' | head -n 20000",
        );
        assert!(succeeded);
        assert_eq!(errors.len(), MOST_ERRORS);
        assert_eq!(lines.len(), 20_002);
        assert!(lines.iter().all(|line| line.len() <= 160));
    }

    #[test]
    fn a_service_that_keeps_the_output_does_not_keep_the_job() {
        let begun = Instant::now();
        let (lines, (succeeded, _)) = heard("sleep 20 & echo done");
        assert!(succeeded && lines == ["done"]);
        assert!(begun.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn silence_is_heard_too() {
        let ticks = Cell::new(0);
        run(Command::new("/bin/sleep").arg("2.5"), &|line| {
            assert!(line.is_none());
            ticks.set(ticks.get() + 1);
        })
        .unwrap();
        assert!(ticks.get() >= 1);
    }
}
