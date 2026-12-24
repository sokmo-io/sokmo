//! `journal <site> <kind> <lines> follow [cursor]` and `log <name> <lines> follow [cursor]`: a log for as
//! long as someone watches it.
//!
//! The caller keeps the input open and sends nothing. The words in [`sokmo_engine::agent::follow`]
//! say what happened, and every other line is one journal entry as JSON.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sokmo_engine::agent::{follow as words, valid_journal_cursor};

use crate::host::Host;
use crate::{JOURNALCTL, Source};

/// What the panel may see of a line, or `None` for nothing of it.
pub type Hide = fn(&str) -> Option<String>;

/// How often it looks whether `journalctl` ended by itself.
const TICK: Duration = Duration::from_secs(1);

#[derive(Deserialize)]
struct Entry<'a> {
    #[serde(rename = "__CURSOR", borrow)]
    cursor: &'a str,
}

#[derive(Deserialize)]
struct Time<'a> {
    #[serde(rename = "__REALTIME_TIMESTAMP", borrow)]
    micros: &'a str,
}

/// When an entry was written, in seconds since 1970.
pub fn second_of(entry: &str) -> Option<u64> {
    let time: Time = serde_json::from_str(entry).ok()?;
    Some(time.micros.parse::<u64>().ok()? / 1_000_000)
}

fn cursor_of(entry: Option<&str>) -> Option<&str> {
    serde_json::from_str::<Entry>(entry?).ok().map(|entry| entry.cursor)
}

pub fn follow(host: &impl Host, out: &mut impl Write, source: &Source, lines: u32, after: Option<&str>) -> Result<()> {
    let command = |options: &[&str]| -> Vec<String> {
        ["--no-pager", "-o", "json", "--quiet", source.fields]
            .iter()
            .chain(options)
            .map(|&option| option.to_owned())
            .chain(source.filters.iter().cloned())
            .collect()
    };
    let read = |options: &[&str]| {
        let args = command(options);
        host.exec(JOURNALCTL, &args.iter().map(String::as_str).collect::<Vec<_>>())
    };

    let most = words::MOST_ENTRIES.to_string();
    let mut newer = None;
    if let Some(cursor) = after {
        ensure!(valid_journal_cursor(cursor), "Invalid cursor");
        // journalctl goes to the nearest entry without a word when this one was cleaned up.
        let at = read(&["-n", "1", "--cursor", cursor])?;
        let at = at.lines().next().filter(|entry| source.has(entry));
        if cursor_of(at) != Some(cursor) {
            writeln!(out, "{}", words::CURSOR_GONE)?;
        } else {
            let entries = read(&["-n", &most, "--after-cursor", cursor])?;
            if entries.lines().count() < words::MOST_ENTRIES as usize {
                newer = Some(entries);
            } else {
                writeln!(out, "{}", words::CURSOR_BEHIND)?;
            }
        }
    }
    let since = source.start();
    let since = since.as_deref();
    let (start, after) = match newer {
        Some(entries) => (entries, after),
        None => {
            let limit = lines.clamp(1, words::MOST_ENTRIES).to_string();
            let options: Vec<&str> = ["-n", &limit].into_iter().chain(since).collect();
            (read(&options)?, None)
        }
    };
    if start.trim().is_empty() && after.is_none() && source.is_missing(host)? {
        writeln!(out, "{}", words::NOT_FOUND)?;
    }
    write!(out, "{}", source.shown(start.clone()))?;
    writeln!(out, "{}", words::FOLLOWING)?;
    out.flush()?;

    let args = match cursor_of(start.lines().last()).or(after) {
        // `--follow` alone looks only at this boot, and the cursor can be from the one before.
        Some(last) => command(&["--follow", "--merge", "--after-cursor", last]),
        None => command(&["--follow", "--no-tail"].into_iter().chain(since).collect::<Vec<_>>()),
    };
    host.follow(JOURNALCTL, &args, words::LONGEST, source.hide)
}

/// Runs a program whose output goes straight to the caller, or through `hide` line by line. It ends
/// when the caller is gone, which closes the input or the output, or after `longest`.
pub fn supervise(program: &str, args: &[String], longest: Duration, hide: Option<Hide>) -> Result<()> {
    let mut child = start(program, args, hide.is_some())?;
    let mut lines = child.stdout.take().zip(hide).map(|(pipe, hide)| Lines {
        pipe,
        hide,
        unfinished: Vec::new(),
    });
    let deadline = Instant::now() + longest;
    let ended = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        match wait(TICK, lines.as_ref().map(|lines| lines.pipe.as_raw_fd()))? {
            Event::Gone => break None,
            Event::Output => {
                if let Some(lines) = &mut lines
                    && lines.pass_on(&mut std::io::stdout().lock()).is_err()
                {
                    break None;
                }
            }
            Event::Nothing => {}
        }
    };
    let Some(status) = ended else {
        child.kill()?;
        child.wait()?;
        return Ok(());
    };
    ensure!(status.success(), "{program} failed ({status})");
    Ok(())
}

/// The output of a program that not everybody may see all of.
struct Lines {
    pipe: ChildStdout,
    hide: Hide,
    unfinished: Vec<u8>,
}

impl Lines {
    fn pass_on(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        let mut buffer = [0; 16 * 1024];
        let read = self.pipe.read(&mut buffer)?;
        self.unfinished.extend(&buffer[..read]);
        while let Some(end) = self.unfinished.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.unfinished.drain(..=end).collect();
            if let Some(line) = (self.hide)(String::from_utf8_lossy(&line).trim_end_matches('\n')) {
                writeln!(out, "{line}")?;
            }
        }
        out.flush()
    }
}

fn start(program: &str, args: &[String], piped: bool) -> Result<Child> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    if piped {
        command.stdout(Stdio::piped());
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let agent = std::process::id();
        // SAFETY: both calls are safe between fork and exec.
        unsafe {
            command.pre_exec(move || {
                // Also when this program is killed.
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() as u32 != agent {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                Ok(())
            });
        }
    }
    command.spawn().with_context(|| format!("starting {program}"))
}

enum Event {
    Nothing,
    /// The program's output can be read.
    Output,
    /// The caller closed the input or the output.
    Gone,
}

/// Waits up to `wait` for the end of the input or of the output's reader, or for something in `pipe`.
fn wait(wait: Duration, pipe: Option<i32>) -> Result<Event> {
    // poll() leaves out a negative one.
    let ends = [(0, libc::POLLIN), (1, 0), (pipe.unwrap_or(-1), libc::POLLIN)];
    let mut ends = ends.map(|(fd, events)| libc::pollfd { fd, events, revents: 0 });
    // SAFETY: `ends` lives longer than the call and its length is right.
    let ready = unsafe {
        libc::poll(
            ends.as_mut_ptr(),
            ends.len() as libc::nfds_t,
            wait.as_millis() as libc::c_int,
        )
    };
    if ready < 0 {
        let error = std::io::Error::last_os_error();
        ensure!(error.kind() == std::io::ErrorKind::Interrupted, error);
        return Ok(Event::Nothing);
    }
    // The caller sends nothing, so the first thing to read is the end.
    Ok(if ends[0].revents != 0 || ends[1].revents != 0 {
        Event::Gone
    } else if ends[2].revents & libc::POLLIN != 0 {
        Event::Output
    } else {
        if ends[2].revents != 0 {
            // The program closed its output and is about to end.
            std::thread::sleep(Duration::from_millis(50));
        }
        Event::Nothing
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::{BufRead, BufReader};

    use super::*;
    use crate::{SYSTEMCTL, journal_source};

    /// A journal in which every entry's cursor is `s=<number>`.
    struct Journal {
        entries: Vec<u32>,
        installed: bool,
        history: RefCell<Vec<String>>,
    }

    fn journal(entries: impl IntoIterator<Item = u32>) -> Journal {
        Journal {
            entries: entries.into_iter().collect(),
            installed: true,
            history: RefCell::default(),
        }
    }

    impl Host for Journal {
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            if program == SYSTEMCTL {
                return Ok(if self.installed { "loaded\n" } else { "not-found\n" }.to_owned());
            }
            self.history.borrow_mut().push(args.join(" "));
            let value = |name: &str| args.iter().position(|arg| *arg == name).map(|at| args[at + 1]);
            let number = |cursor: &str| cursor[2..].parse::<u32>().unwrap();
            let lines: usize = value("-n").unwrap().parse()?;
            let since = args.iter().find_map(|arg| arg.strip_prefix("--since=@"));
            assert!(
                since.is_none() || !args.iter().any(|arg| arg.ends_with("cursor")),
                "{args:?}"
            );
            let shown: Vec<u32> = if let Some(cursor) = value("--cursor") {
                let from = number(cursor);
                self.entries
                    .iter()
                    .copied()
                    .filter(|n| *n >= from)
                    .take(lines)
                    .collect()
            } else if let Some(cursor) = value("--after-cursor") {
                let after = number(cursor);
                self.entries
                    .iter()
                    .copied()
                    .filter(|n| *n > after)
                    .take(lines)
                    .collect()
            } else {
                let since = since.map_or(0, |second| second.parse().unwrap());
                let from = self.entries.len().saturating_sub(lines);
                self.entries[from..].iter().copied().filter(|n| *n >= since).collect()
            };
            Ok(shown
                .iter()
                .map(|n| {
                    format!(
                        "{{\"__CURSOR\":\"s={n}\",\"__REALTIME_TIMESTAMP\":\"{n}000000\",\"MESSAGE\":\"line {n}\"}}\n"
                    )
                })
                .collect())
        }

        fn follow(&self, _: &str, args: &[String], longest: Duration, _: Option<Hide>) -> Result<()> {
            assert_eq!(longest, words::LONGEST);
            self.history.borrow_mut().push(args.join(" "));
            Ok(())
        }
    }

    fn web() -> Source {
        source(None)
    }

    fn source(since: Option<u64>) -> Source {
        journal_source(&crate::tests::spec(1).target().unwrap(), 1234, "web", since).unwrap()
    }

    /// The words and the entries' numbers that it printed, and how `journalctl` follows.
    fn told(host: &Journal, lines: u32, after: Option<&str>) -> (Vec<String>, String) {
        told_since(host, None, lines, after)
    }

    fn told_since(host: &Journal, since: Option<u64>, lines: u32, after: Option<&str>) -> (Vec<String>, String) {
        let mut out = Vec::new();
        follow(host, &mut out, &source(since), lines, after).unwrap();
        let said = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|line| cursor_of(Some(line)).unwrap_or(line).to_owned())
            .collect();
        let last = host.history.borrow().last().unwrap().clone();
        (said, last)
    }

    const ONLY: &str = "_UID=1234 _SYSTEMD_UNIT=app-1-web.service";

    #[test]
    fn it_starts_with_the_newest_entries_and_follows_after_the_last_one() {
        let (said, follows) = told(&journal(1..=5), 2, None);
        assert_eq!(said, ["s=4", "s=5", "following"]);
        assert_eq!(
            follows,
            format!(
                "--no-pager -o json --quiet --output-fields=MESSAGE,_SYSTEMD_UNIT \
                 --follow --merge --after-cursor s=5 {ONLY}"
            )
        );
    }

    #[test]
    fn it_goes_on_after_a_cursor_without_gaps_or_doubles() {
        let (said, follows) = told(&journal(1..=5), 2, Some("s=2"));
        assert_eq!(said, ["s=3", "s=4", "s=5", "following"]);
        assert!(follows.contains("--after-cursor s=5 "));
        let (said, follows) = told(&journal(1..=5), 2, Some("s=5"));
        assert_eq!(said, ["following"]);
        assert!(follows.contains("--after-cursor s=5 "));
    }

    #[test]
    fn a_cursor_that_is_gone_or_far_behind_starts_at_the_newest_entries() {
        let (said, follows) = told(&journal(10..=15), 2, Some("s=3"));
        assert_eq!(said, ["cursor-gone", "s=14", "s=15", "following"]);
        assert!(follows.contains("--after-cursor s=15 "));
        let (said, _) = told(&journal([]), 2, Some("s=3"));
        assert_eq!(said, ["cursor-gone", "following"]);
        let (said, _) = told(&journal(1..=2001), 1, Some("s=1"));
        assert_eq!(said, ["cursor-behind", "s=2001", "following"]);
        let (said, _) = told(&journal(1..=2000), 1, Some("s=1"));
        assert_eq!(said.len(), 2000);
    }

    #[test]
    fn it_shows_nothing_from_before_the_site() {
        let (said, _) = told_since(&journal(1..=5), Some(4), 10, None);
        assert_eq!(said, ["s=4", "s=5", "following"]);
        let (said, _) = told_since(&journal(1..=5), Some(4), 10, Some("s=4"));
        assert_eq!(said, ["s=5", "following"]);
        // A cursor of the site before.
        let (said, _) = told_since(&journal(1..=5), Some(4), 10, Some("s=2"));
        assert_eq!(said, ["cursor-gone", "s=4", "s=5", "following"]);
        let (said, follows) = told_since(&journal(1..=3), Some(4), 10, None);
        assert_eq!(said, ["following"]);
        assert!(
            follows.ends_with(&format!("--follow --no-tail --since=@4 {ONLY}")),
            "{follows}"
        );
    }

    #[test]
    fn an_empty_log_is_followed_from_its_first_entry() {
        let mut host = journal([]);
        let (said, follows) = told(&host, 200, None);
        assert_eq!(said, ["following"]);
        assert!(follows.ends_with(&format!("--follow --no-tail {ONLY}")), "{follows}");
        host.installed = false;
        assert_eq!(told(&host, 200, None).0, ["not-found", "following"]);
    }

    #[test]
    fn a_cursor_is_never_an_option() {
        let host = journal(1..=5);
        assert!(follow(&host, &mut Vec::new(), &web(), 1, Some("--file=/x")).is_err());
        assert!(host.history.borrow().is_empty());
    }

    /// Runs only as the program that the tests below cut off.
    #[test]
    #[ignore = "a helper of the tests below"]
    fn followed_program() {
        let longest = std::env::var("LONGEST").unwrap().parse().unwrap();
        let script = "echo; echo a secret; echo pid $$; exec sleep 60".to_owned();
        let hide: Option<Hide> = std::env::var("HIDE").ok().map(|_| {
            let hide: Hide = |line| (!line.contains("secret")).then(|| line.to_owned());
            hide
        });
        supervise(
            "/bin/sh",
            &["-c".to_owned(), script],
            Duration::from_secs(longest),
            hide,
        )
        .unwrap();
    }

    fn agent(longest: u32) -> (Child, impl BufRead, String) {
        agent_that(longest, false)
    }

    /// The agent, its open input and the process it follows.
    fn agent_that(longest: u32, hides: bool) -> (Child, impl BufRead, String) {
        let mut agent = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture", "follow::tests::followed_program"])
            .env("LONGEST", longest.to_string())
            .envs(hides.then_some(("HIDE", "1")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(agent.stdout.take().unwrap());
        let mut line = String::new();
        let mut secrets = 0;
        while !line.starts_with("pid ") {
            line.clear();
            assert!(output.read_line(&mut line).unwrap() > 0, "it says its process");
            secrets += u32::from(line == "a secret\n");
        }
        assert_eq!(secrets, u32::from(!hides));
        let pid = line[4..].trim().to_owned();
        assert!(is_running(&pid));
        (agent, output, pid)
    }

    fn is_running(pid: &str) -> bool {
        // SAFETY: signal 0 only asks.
        unsafe { libc::kill(pid.parse().unwrap(), 0) == 0 }
    }

    fn ends(what: &str, pid: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while is_running(pid) {
            assert!(Instant::now() < deadline, "still there 5 seconds after {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn nothing_stays_behind_when_the_panel_closes_the_input() {
        let (mut agent, _output, pid) = agent(60);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(is_running(&pid), "an open input is not the end");
        drop(agent.stdin.take());
        ends("the input closed", &pid);
        assert!(agent.wait().unwrap().success());
    }

    #[test]
    fn what_is_hidden_never_leaves_the_server() {
        let (mut agent, _output, pid) = agent_that(60, true);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(is_running(&pid));
        drop(agent.stdin.take());
        ends("the input closed", &pid);
        assert!(agent.wait().unwrap().success());
    }

    /// Other systems do not report a closed reader without a write.
    #[test]
    #[cfg(target_os = "linux")]
    fn nothing_stays_behind_when_nobody_reads_the_output() {
        let (mut agent, output, pid) = agent(60);
        drop(output);
        ends("the output closed", &pid);
        agent.wait().unwrap();
    }

    #[test]
    fn it_ends_by_itself_after_the_longest_time() {
        let (mut agent, _output, pid) = agent(2);
        ends("its time", &pid);
        assert!(agent.wait().unwrap().success());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn journalctl_dies_with_a_killed_agent() {
        let (mut agent, _output, pid) = agent(60);
        agent.kill().unwrap();
        agent.wait().unwrap();
        ends("the agent was killed", &pid);
    }
}
