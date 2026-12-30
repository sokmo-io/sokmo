//! Runs commands over SSH with the system `ssh` binary.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use super::process::{self, Input};
use super::{OutputLine, OutputStream, RemoteCommand, Runner, RunningCommand};
use crate::error::RunnerError;
use crate::shell::quote;
use crate::target::ServerTarget;

/// How long past a command's timeout the server gets to stop it before `ssh` is killed here. The
/// server sends `SIGTERM` at the timeout and `SIGKILL` 10 seconds later.
const REMOTE_GRACE: Duration = Duration::from_secs(30);

/// Someone looks at what a followed command prints, so a server that went away is noticed within
/// four of these.
const FOLLOW_KEEPALIVE: Duration = Duration::from_secs(5);

/// The waits before a command goes out again that never reached the server.
const AGAIN: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)];
const CONNECT: Duration = Duration::from_secs(10);

impl RemoteCommand {
    /// Time on the panel with the default SSH settings. Only a refused handshake can be retried.
    /// Each process drains both output pipes. The last attempt includes the remote stop grace.
    pub fn ssh_time(&self) -> Duration {
        Self::over_ssh(self.timeout)
    }

    pub(crate) fn over_ssh(timeout: Duration) -> Duration {
        let drain = process::DRAIN_GRACE * 2;
        let retries: Duration = AGAIN.iter().map(|wait| CONNECT + *wait + drain).sum();
        retries + timeout + REMOTE_GRACE + drain
    }
}

/// Settings for [`SshRunner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshOptions {
    /// The `ssh` program to run.
    pub program: PathBuf,
    /// The `known_hosts` file, such as one the panel writes for this server alone.
    pub known_hosts: PathBuf,
    /// How long to wait for the TCP connection and the SSH handshake.
    pub connect_timeout: Duration,
    /// How often to check that the server is still there while a command runs.
    pub keepalive_interval: Duration,
}

impl SshOptions {
    /// Only accept host keys already in this server’s file.
    pub fn new(known_hosts: impl Into<PathBuf>) -> Self {
        Self {
            program: PathBuf::from("ssh"),
            known_hosts: known_hosts.into(),
            connect_timeout: CONNECT,
            keepalive_interval: Duration::from_secs(15),
        }
    }
}

/// Whether an `ssh` error line says the host key did not match `known_hosts`, or that strict
/// checking found no key for the host.
fn is_host_key_failure(line: &str) -> bool {
    line.contains("Host key verification failed")
        || line.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
        || (line.contains("host key is known for") && line.contains("strict checking"))
}

/// The function of `ssh` that reads the server's first line. `ssh` tells what happens there and nothing
/// else, and the runner takes these lines out again. Without them it often ends without a word.
const GREETING: &str = "kex.c:kex_exchange_identification():";

/// What `ssh` says before the server's first line. After that the command may start.
enum Greeting {
    /// Not a line about it.
    Other,
    Going,
    Done,
    /// The server hung up, with the words for people. An SSH server does that at random while many
    /// sign-ins are open (`MaxStartups`), as when somebody guesses passwords.
    TurnedAway(String),
}

impl Greeting {
    fn read(line: &str) -> Self {
        if line.starts_with("ssh: connect to host ") && line.ends_with(": Connection reset by peer") {
            return Self::TurnedAway(line.to_owned());
        }
        let Some((level, rest)) = line.split_once(GREETING) else {
            return Self::Other;
        };
        let words = rest.split_once("): ").map_or(rest, |(_, words)| words);
        if words.starts_with("Remote protocol version") {
            Self::Done
        } else if level.is_empty() && (words == "Connection closed by remote host" || words.starts_with("read: ")) {
            Self::TurnedAway(format!("The server hung up before the sign-in: {words}"))
        } else {
            Self::Going
        }
    }
}

/// Runs commands on one server through the system `ssh` binary.
///
/// A command goes out again, up to three times, when the server hung up before the sign-in: it cannot have
/// started. After any other failure it may have, so it never runs twice.
///
/// No local shell is involved: `ssh` gets its arguments directly. The remote side runs
/// `timeout --kill-after=10 <seconds> sh -c '<script>'`, with the script quoted as one word.
///
/// The server enforces each command's timeout itself: killing the local `ssh` closes the
/// connection, but without a PTY the server sends the command no signal, so it would keep running
/// (a second `migrate` could then start while the first is still going). The local process is
/// only killed if the server has not answered 30 seconds after the timeout.
#[derive(Debug, Clone)]
pub struct SshRunner {
    server: ServerTarget,
    options: SshOptions,
}

impl SshRunner {
    /// A runner for `server`. Fails when the server's fields are not valid.
    pub fn new(server: ServerTarget, options: SshOptions) -> Result<Self, RunnerError> {
        server.validate()?;
        Ok(Self { server, options })
    }

    /// The server this runner connects to.
    pub fn server(&self) -> &ServerTarget {
        &self.server
    }

    /// The arguments passed to `ssh` for `command`.
    pub fn args(&self, command: &RemoteCommand) -> Vec<OsString> {
        let options = &self.options;
        let mut args: Vec<OsString> = Vec::new();
        let mut option = |value: String| {
            args.push("-o".into());
            args.push(value.into());
        };
        option("BatchMode=yes".into());
        option("StrictHostKeyChecking=yes".into());
        option("GlobalKnownHostsFile=none".into());
        option("UpdateHostKeys=no".into());
        option("CheckHostIP=no".into());
        option("IdentitiesOnly=yes".into());
        option("PasswordAuthentication=no".into());
        option("KbdInteractiveAuthentication=no".into());
        option(format!("ConnectTimeout={}", options.connect_timeout.as_secs().max(1)));
        option(format!(
            "ServerAliveInterval={}",
            options.keepalive_interval.as_secs().max(1)
        ));
        option("ServerAliveCountMax=4".into());
        option("ControlMaster=no".into());
        option("ForwardAgent=no".into());
        option("LogLevel=ERROR".into());
        option(format!("LogVerbose={GREETING}*"));
        let mut known_hosts = OsString::from("UserKnownHostsFile=");
        known_hosts.push(&options.known_hosts);
        args.push("-o".into());
        args.push(known_hosts);
        // Ignore ~/.ssh/config, so the panel's user cannot change how Sokmo connects.
        args.extend(["-F".into(), "none".into(), "-T".into()]);
        args.extend(["-i".into(), self.server.key_path.clone().into_os_string()]);
        args.extend(["-p".into(), self.server.port.to_string().into()]);
        args.extend(["-l".into(), self.server.user.clone().into()]);
        args.push("--".into());
        args.push(self.server.host.clone().into());
        let seconds = command.timeout.as_millis().div_ceil(1000).max(1);
        args.push(format!("timeout --kill-after=10 {seconds} sh -c {}", quote(&command.script)).into());
        args
    }

    fn start(&self, command: &RemoteCommand, follow: bool) -> Result<RunningCommand, RunnerError> {
        let mut process = Command::new(&self.options.program);
        process.args(self.args(command));
        let program = self.options.program.to_string_lossy().into_owned();
        let input = if follow {
            Input::Held
        } else {
            Input::Whole(command.stdin.clone())
        };
        process::spawn(process, &program, input, command.timeout + REMOTE_GRACE)
    }

    /// Passes every line on, and turns `ssh`'s exit status 255 into
    /// [`RunnerError::HostKeyMismatch`] when `ssh` said the host key failed verification.
    ///
    /// A followed `ssh` ends as soon as nobody holds the result, also while the command prints nothing.
    /// Other commands finish on their own.
    fn watch(&self, command: &RemoteCommand, follow: bool) -> Result<RunningCommand, RunnerError> {
        let mut inner = self.start(command, follow)?;
        let (runner, command) = (self.clone(), command.clone());
        let (line_tx, lines) = mpsc::channel(256);
        let (mut exit_tx, exit) = oneshot::channel();
        tokio::spawn(async move {
            let mut waits = AGAIN.iter();
            let mut failed = false;
            let result = loop {
                let mut greeting = true;
                let mut turned_away = None;
                loop {
                    let line = tokio::select! {
                        line = inner.next_line() => line,
                        () = exit_tx.closed(), if follow => return,
                    };
                    let Some(line) = line else { break };
                    if greeting && line.stream == OutputStream::Stderr {
                        match Greeting::read(&line.text) {
                            Greeting::Other => {}
                            Greeting::Going => continue,
                            Greeting::Done => {
                                greeting = false;
                                continue;
                            }
                            Greeting::TurnedAway(text) => {
                                turned_away = Some(OutputLine { text, ..line });
                                continue;
                            }
                        }
                    }
                    failed |= line.stream == OutputStream::Stderr && is_host_key_failure(&line.text);
                    if line_tx.send(line).await.is_err() {
                        if follow {
                            return;
                        }
                        break;
                    }
                }
                let result = inner.wait().await;
                let Some(line) = turned_away else { break result };
                if matches!(&result, Ok(exit) if exit.code == Some(255))
                    && !exit_tx.is_closed()
                    && let Some(wait) = waits.next()
                {
                    tokio::time::sleep(if cfg!(test) { *wait / 100 } else { *wait }).await;
                    match runner.start(&command, follow) {
                        Ok(next) => inner = next,
                        Err(error) => break Err(error),
                    }
                    continue;
                }
                let _ = line_tx.send(line).await;
                break result;
            };
            drop(line_tx);
            let host = runner.server.host;
            let _ = exit_tx.send(match result {
                Ok(exit) if failed && exit.code == Some(255) => Err(RunnerError::HostKeyMismatch { host }),
                other => other,
            });
        });
        Ok(RunningCommand::new(lines, exit))
    }
}

#[async_trait::async_trait]
impl Runner for SshRunner {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.watch(command, false)
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        let mut runner = self.clone();
        runner.options.keepalive_interval = FOLLOW_KEEPALIVE;
        runner.watch(command, true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::write_program;
    use super::*;

    fn runner(user: &str) -> SshRunner {
        let server = ServerTarget {
            host: "203.0.113.10".into(),
            port: 2222,
            user: user.into(),
            key_path: "/var/sokmo/keys/1".into(),
            web_server: Default::default(),
        };
        SshRunner::new(server, SshOptions::new("/var/sokmo/known_hosts")).unwrap()
    }

    fn command(script: &str) -> RemoteCommand {
        RemoteCommand {
            key: "test".into(),
            script: script.into(),
            display: script.into(),
            stdin: None,
            timeout: Duration::from_secs(5),
        }
    }

    #[test]
    fn builds_strict_arguments() {
        let args: Vec<String> = runner("sokmo")
            .args(&command("echo 'hi'"))
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        for expected in [
            "BatchMode=yes",
            "StrictHostKeyChecking=yes",
            "GlobalKnownHostsFile=none",
            "IdentitiesOnly=yes",
            "ConnectTimeout=10",
            "UserKnownHostsFile=/var/sokmo/known_hosts",
        ] {
            assert!(args.iter().any(|arg| arg == expected), "missing {expected}");
        }
        let tail = &args[args.len() - 9..];
        assert_eq!(
            tail,
            [
                "-i",
                "/var/sokmo/keys/1",
                "-p",
                "2222",
                "-l",
                "sokmo",
                "--",
                "203.0.113.10",
                "timeout --kill-after=10 5 sh -c 'echo '\\''hi'\\'''"
            ]
        );
    }

    #[test]
    fn a_pinned_runner_accepts_only_the_known_key() {
        let server = runner("root").server().clone();
        let pinned = SshRunner::new(server, SshOptions::new("/var/sokmo/hosts/1")).unwrap();
        let args: Vec<String> = pinned
            .args(&command("true"))
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|arg| arg == "StrictHostKeyChecking=yes"));
        assert!(!args.iter().any(|arg| arg == "StrictHostKeyChecking=accept-new"));
        assert!(args.iter().any(|arg| arg == "UserKnownHostsFile=/var/sokmo/hosts/1"));
        assert!(args.iter().any(|arg| arg == "UpdateHostKeys=no"));
    }

    #[test]
    fn a_command_is_given_time_for_every_try_and_for_its_end() {
        let pipes = 2 * 5;
        let refused = 3 * (10 + pipes) + 1 + 2 + 4;
        let mut command = command("true");
        command.timeout = Duration::from_secs(120);
        assert_eq!(command.ssh_time().as_secs(), refused + 120 + 30 + pipes);
    }

    /// `ssh` prints this and exits with 255 when the server's key is not the pinned one.
    #[tokio::test]
    async fn a_changed_host_key_is_a_security_error() {
        let dir = std::env::temp_dir().join(format!("sokmo-engine-ssh-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake_ssh = dir.join("ssh");
        write_program(
            &fake_ssh,
            "#!/bin/sh\necho '@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@' >&2\n\
             echo '@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @' >&2\n\
             echo 'Host key verification failed.' >&2\nexit 255\n",
        )
        .unwrap();
        let mut options = SshOptions::new("/kh");
        options.program = fake_ssh.clone();
        let runner = SshRunner::new(runner("root").server().clone(), options).unwrap();
        let mut running = runner.run(&command("true")).await.unwrap();
        let mut lines = Vec::new();
        while let Some(line) = running.next_line().await {
            lines.push(line.text);
        }
        let error = running.wait().await.unwrap_err();
        assert_eq!(lines.len(), 3);
        assert!(matches!(&error, RunnerError::HostKeyMismatch { host } if host == "203.0.113.10"));
        assert!(
            error
                .to_string()
                .starts_with("SECURITY: the SSH host key of 203.0.113.10")
        );

        // A plain 255 (no route, refused login) stays an exit status.
        std::fs::write(
            &fake_ssh,
            "#!/bin/sh\necho 'Permission denied (publickey).' >&2\nexit 255\n",
        )
        .unwrap();
        let exit = runner.run(&command("true")).await.unwrap().wait().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(exit.unwrap().code, Some(255));
    }

    #[test]
    fn refuses_hosts_that_look_like_options() {
        let server = ServerTarget {
            host: "-oProxyCommand=touch /tmp/x".into(),
            port: 22,
            user: "root".into(),
            key_path: "/k".into(),
            web_server: Default::default(),
        };
        assert!(SshRunner::new(server, SshOptions::new("/kh")).is_err());
    }

    /// Killing the local `ssh` does not stop the remote command: without a PTY the server sends
    /// it no signal, so a timed-out `migrate` would keep running while the panel retries. The
    /// server must enforce the time limit itself.
    #[test]
    fn the_server_enforces_the_time_limit() {
        let mut slow = command("sleep 600");
        slow.timeout = Duration::from_millis(4500);
        let args = runner("sokmo").args(&slow);
        let remote = args.last().unwrap().to_string_lossy().into_owned();
        assert_eq!(remote, "timeout --kill-after=10 5 sh -c 'sleep 600'");
    }

    /// The server's own limit must fire first, so its exit status (124) arrives instead of the
    /// local kill, which would leave the remote side running.
    #[tokio::test]
    async fn waits_past_the_time_limit_for_the_server_to_stop_the_command() {
        let dir = std::env::temp_dir().join(format!("sokmo-engine-ssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake_ssh = dir.join("ssh");
        write_program(&fake_ssh, "#!/bin/sh\nsleep 1\necho 'timed out' >&2\nexit 124\n").unwrap();
        let mut options = SshOptions::new("/kh");
        options.program = fake_ssh;
        let runner = SshRunner::new(runner("sokmo").server().clone(), options).unwrap();
        let mut slow = command("sleep 600");
        slow.timeout = Duration::from_millis(200);
        let exit = runner.run(&slow).await.unwrap().wait().await;
        let _ = std::fs::remove_dir_all(&dir);
        let exit = exit.expect("the server's exit status, not a local timeout");
        assert_eq!(exit.code, Some(124));
        assert!(exit.describe().contains("time limit"), "{}", exit.describe());
    }

    /// An `ssh` that prints its process ID, writes a word to `ended` when its input closes, and says
    /// nothing in between.
    fn quiet_ssh(name: &str) -> (PathBuf, SshRunner) {
        let dir = std::env::temp_dir().join(format!("sokmo-engine-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("ssh");
        let ended = dir.join("ended");
        write_program(
            &program,
            format!(
                "#!/bin/sh\necho $$\ncat >/dev/null\necho closed > '{}'\n",
                ended.display()
            ),
        )
        .unwrap();
        let mut options = SshOptions::new("/kh");
        options.program = program;
        (dir, SshRunner::new(runner("sokmo").server().clone(), options).unwrap())
    }

    fn is_running(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    async fn within_5_seconds(what: &str, mut holds: impl FnMut() -> bool) {
        for _ in 0..100 {
            if holds() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("not within 5 seconds: {what}");
    }

    #[tokio::test]
    async fn a_followed_command_lives_with_its_reader_even_when_it_prints_nothing() {
        let (dir, runner) = quiet_ssh("follow");
        let mut follow = command("follow");
        follow.timeout = Duration::from_secs(60);
        let mut running = runner.follow(&follow).await.unwrap();
        let pid = running.next_line().await.unwrap().text;
        let more = tokio::time::timeout(Duration::from_millis(300), running.next_line()).await;
        assert!(more.is_err(), "its input stays open: {more:?}");
        assert!(is_running(&pid));

        drop(running);
        within_5_seconds("ssh stops", || !is_running(&pid)).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs only as the program that the next test kills.
    #[tokio::test]
    #[ignore = "a helper of the_panel_being_killed_closes_the_input_of_what_it_follows"]
    async fn follow_until_killed() {
        let (dir, runner) = quiet_ssh("killed");
        let mut follow = command("follow");
        follow.timeout = Duration::from_secs(60);
        let mut running = runner.follow(&follow).await.unwrap();
        println!(
            "\nfollowing {} {}",
            running.next_line().await.unwrap().text,
            dir.display()
        );
        let _ = running.next_line().await;
    }

    #[tokio::test]
    async fn the_panel_being_killed_closes_the_input_of_what_it_follows() {
        use std::io::BufRead;
        let mut panel = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture"])
            .arg("runner::ssh::tests::follow_until_killed")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let output = std::io::BufReader::new(panel.stdout.take().unwrap());
        let line = output
            .lines()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix("following ").map(str::to_owned))
            .unwrap();
        let (pid, dir) = line.split_once(' ').unwrap();
        assert!(is_running(pid));

        // SIGKILL: nothing in the panel can clean up.
        panel.kill().unwrap();
        panel.wait().unwrap();
        let ended = PathBuf::from(dir).join("ended");
        within_5_seconds("the input closes", || ended.exists()).await;
        within_5_seconds("ssh ends", || !is_running(pid)).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An `ssh` that writes down each start and runs `script` before it works.
    fn busy_ssh(name: &str, script: &str) -> (PathBuf, SshRunner) {
        let dir = std::env::temp_dir().join(format!("sokmo-engine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("ssh");
        let starts = dir.join("starts");
        let script = format!(
            "#!/bin/sh\nstarts='{}'\necho start >> \"$starts\"\nn=$(grep -c start \"$starts\")\n\
             say() {{ echo \"$1kex.c:kex_exchange_identification():1571 (pid=7): $2\" >&2; }}\n\
             say 'debug1: ' 'Local version string SSH-2.0-OpenSSH_9.6p1'\n{script}\n\
             say 'debug1: ' 'Remote protocol version 2.0, remote software version OpenSSH_9.6p1'\ncat\necho done\n",
            starts.display()
        );
        write_program(&program, script).unwrap();
        let mut options = SshOptions::new("/kh");
        options.program = program;
        (dir, SshRunner::new(runner("sokmo").server().clone(), options).unwrap())
    }

    async fn read(mut running: RunningCommand) -> (Vec<String>, Option<i32>) {
        let mut lines = Vec::new();
        while let Some(line) = running.next_line().await {
            lines.push(line.text);
        }
        (lines, running.wait().await.unwrap().code)
    }

    fn starts(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("starts")).unwrap().lines().count()
    }

    const HANG_UP: &str = "say '' 'Connection closed by remote host'; exit 255";
    const GREETED: &str = "say 'debug1: ' 'Remote protocol version 2.0, remote software version OpenSSH_9.6p1'";

    #[tokio::test]
    async fn a_command_that_the_server_turned_away_goes_out_again_with_its_input() {
        let (dir, runner) = busy_ssh("busy", &format!("if [ $n -lt 3 ]; then {HANG_UP}; fi"));
        let mut command = command("cat");
        command.stdin = Some(b"input\n".to_vec());
        let (lines, code) = read(runner.run(&command).await.unwrap()).await;
        assert_eq!((lines, code), (vec!["input".to_owned(), "done".to_owned()], Some(0)));
        assert_eq!(starts(&dir), 3);

        let (always, runner) = busy_ssh("always-busy", HANG_UP);
        let (lines, code) = read(runner.run(&command).await.unwrap()).await;
        let last = "The server hung up before the sign-in: Connection closed by remote host";
        assert_eq!((lines, code), (vec![last.to_owned()], Some(255)));
        assert_eq!(starts(&always), 1 + AGAIN.len());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&always);
    }

    #[tokio::test]
    async fn a_command_that_may_have_started_never_runs_twice() {
        for (name, script) in [
            ("silent", format!("{GREETED}; exit 255")),
            // A command on the server that uses `ssh` itself can say the same.
            ("the-same-words", format!("{GREETED}; {HANG_UP}")),
            (
                "cut-off",
                format!("{GREETED}; echo 'Read from remote host 203.0.113.10: Connection reset by peer' >&2; exit 255"),
            ),
            (
                "refused",
                "echo 'sokmo@203.0.113.10: Permission denied (publickey).' >&2; exit 255".into(),
            ),
        ] {
            let (dir, runner) = busy_ssh(name, &script);
            let (_, code) = read(runner.run(&command("true")).await.unwrap()).await;
            assert_eq!((code, starts(&dir)), (Some(255), 1), "{name}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The real `ssh`, with a server that hangs up at once, after its first line and with words first.
    #[tokio::test]
    async fn the_real_ssh_says_whether_a_server_hung_up_before_the_sign_in() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (words, tries) in [
            ("", 1 + AGAIN.len()),
            ("Exceeded MaxStartups\r\n", 1 + AGAIN.len()),
            ("SSH-2.0-OpenSSH_9.6\r\n", 1),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut target = runner("sokmo").server().clone();
            (target.host, target.port) = ("127.0.0.1".into(), listener.local_addr().unwrap().port());
            let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let count = seen.clone();
            let server = tokio::spawn(async move {
                loop {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let _ = stream.write_all(words.as_bytes()).await;
                    let _ = stream.read(&mut [0; 100]).await;
                }
            });
            let runner = SshRunner::new(target, SshOptions::new("/kh")).unwrap();
            let (lines, code) = read(runner.run(&command("true")).await.unwrap()).await;
            server.abort();
            assert_eq!(code, Some(255), "{words}");
            assert_eq!(
                seen.load(std::sync::atomic::Ordering::SeqCst),
                tries,
                "{words}: {lines:?}"
            );
            assert!(lines.iter().all(|line| !line.contains("kex.c")), "{lines:?}");
            let told = lines
                .iter()
                .any(|line| line.starts_with("The server hung up before the sign-in"));
            assert_eq!(told, tries > 1, "{lines:?}");
        }
    }

    #[tokio::test]
    async fn reports_a_missing_ssh_binary() {
        let mut options = SshOptions::new("/kh");
        options.program = "/nonexistent/ssh".into();
        let server = runner("root").server().clone();
        let runner = SshRunner::new(server, options).unwrap();
        let error = runner.run(&command("true")).await.unwrap_err();
        assert!(matches!(error, RunnerError::Spawn { .. }));
    }
}
