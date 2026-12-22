//! `journal <site> <kind> <lines> follow [cursor]`: a site's log for as long as someone watches it.
//!
//! The caller keeps the input open and sends nothing. The words in [`sokmo_engine::agent::follow`]
//! say what happened, and every other line is one journal entry as JSON.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sokmo_engine::SiteTarget;
use sokmo_engine::agent::{follow as words, valid_journal_cursor};

use crate::host::Host;
use crate::{JOURNALCTL, SYSTEMCTL, journal_source};

/// How often it looks whether `journalctl` ended by itself.
const TICK: Duration = Duration::from_secs(1);

#[derive(Deserialize)]
struct Entry<'a> {
    #[serde(rename = "__CURSOR", borrow)]
    cursor: &'a str,
}

fn cursor_of(entry: Option<&str>) -> Option<&str> {
    serde_json::from_str::<Entry>(entry?).ok().map(|entry| entry.cursor)
}

pub fn follow(
    host: &impl Host,
    out: &mut impl Write,
    site: &SiteTarget,
    uid: u32,
    kind: &str,
    lines: u32,
    after: Option<&str>,
) -> Result<()> {
    let (filters, unit) = journal_source(site, uid, kind)?;
    let command = |options: &[&str]| -> Vec<String> {
        [
            "--no-pager",
            "-o",
            "json",
            "--quiet",
            "--output-fields=MESSAGE,_SYSTEMD_UNIT",
        ]
        .iter()
        .chain(options)
        .map(|&option| option.to_owned())
        .chain(filters.iter().cloned())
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
        if cursor_of(at.lines().next()) != Some(cursor) {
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
    let (start, after) = match newer {
        Some(entries) => (entries, after),
        None => {
            let limit = lines.clamp(1, words::MOST_ENTRIES).to_string();
            (read(&["-n", &limit])?, None)
        }
    };
    if start.trim().is_empty()
        && after.is_none()
        && host
            .exec(SYSTEMCTL, &["show", "--property=LoadState", "--value", &unit])?
            .trim()
            == "not-found"
    {
        writeln!(out, "{}", words::NOT_FOUND)?;
    }
    write!(out, "{start}")?;
    writeln!(out, "{}", words::FOLLOWING)?;
    out.flush()?;

    let args = match cursor_of(start.lines().last()).or(after) {
        // `--follow` alone looks only at this boot, and the cursor can be from the one before.
        Some(last) => command(&["--follow", "--merge", "--after-cursor", last]),
        None => command(&["--follow", "--no-tail"]),
    };
    host.follow(JOURNALCTL, &args, words::LONGEST)
}

/// Runs a program whose output goes straight to the caller. It ends when the caller is gone, which
/// closes the input or the output, or after `longest`.
pub fn supervise(program: &str, args: &[String], longest: Duration) -> Result<()> {
    let mut child = start(program, args)?;
    let deadline = Instant::now() + longest;
    let ended = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline || caller_is_gone(TICK)? {
            break None;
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

fn start(program: &str, args: &[String]) -> Result<Child> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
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

/// Waits up to `wait` for the end of the input or of the output's reader.
fn caller_is_gone(wait: Duration) -> Result<bool> {
    let mut ends = [(0, libc::POLLIN), (1, 0)].map(|(fd, events)| libc::pollfd { fd, events, revents: 0 });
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
        return Ok(false);
    }
    // The caller sends nothing, so the first thing to read is the end.
    Ok(ready > 0)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::{BufRead, BufReader};

    use super::*;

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
                self.entries[self.entries.len().saturating_sub(lines)..].to_vec()
            };
            Ok(shown
                .iter()
                .map(|n| format!("{{\"__CURSOR\":\"s={n}\",\"MESSAGE\":\"line {n}\"}}\n"))
                .collect())
        }

        fn follow(&self, _: &str, args: &[String], longest: Duration) -> Result<()> {
            assert_eq!(longest, words::LONGEST);
            self.history.borrow_mut().push(args.join(" "));
            Ok(())
        }
    }

    /// The words and the entries' numbers that it printed, and how `journalctl` follows.
    fn told(host: &Journal, lines: u32, after: Option<&str>) -> (Vec<String>, String) {
        let site = crate::tests::spec(1).target().unwrap();
        let mut out = Vec::new();
        follow(host, &mut out, &site, 1234, "web", lines, after).unwrap();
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
        let site = crate::tests::spec(1).target().unwrap();
        let host = journal(1..=5);
        assert!(follow(&host, &mut Vec::new(), &site, 1234, "web", 1, Some("--file=/x")).is_err());
        assert!(host.history.borrow().is_empty());
    }

    /// Runs only as the program that the tests below cut off.
    #[test]
    #[ignore = "a helper of the tests below"]
    fn followed_program() {
        let longest = std::env::var("LONGEST").unwrap().parse().unwrap();
        let script = "echo; echo pid $$; exec sleep 60".to_owned();
        supervise("/bin/sh", &["-c".to_owned(), script], Duration::from_secs(longest)).unwrap();
    }

    /// The agent, its open input and the process it follows.
    fn agent(longest: u32) -> (Child, impl BufRead, String) {
        let mut agent = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture", "follow::tests::followed_program"])
            .env("LONGEST", longest.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(agent.stdout.take().unwrap());
        let mut line = String::new();
        while !line.starts_with("pid ") {
            line.clear();
            assert!(output.read_line(&mut line).unwrap() > 0, "it says its process");
        }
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
