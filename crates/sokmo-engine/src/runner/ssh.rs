//! Runs commands over SSH with the system `ssh` binary.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

use super::{OutputStream, RemoteCommand, Runner, RunningCommand, process};
use crate::error::RunnerError;
use crate::shell::quote;
use crate::target::ServerTarget;

/// How long past a command's timeout the server gets to stop it before `ssh` is killed here. The
/// server sends `SIGTERM` at the timeout and `SIGKILL` 10 seconds later.
const REMOTE_GRACE: Duration = Duration::from_secs(30);

/// How `ssh` treats the server's host key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyCheck {
    /// Trust on first use: a host missing from `known_hosts` is added on first contact
    /// (`StrictHostKeyChecking=accept-new`). A changed key still stops the command.
    AcceptNew,
    /// Only a key already in `known_hosts` is accepted (`StrictHostKeyChecking=yes`). Use it once
    /// the panel has pinned the server's key.
    Pinned,
}

/// Settings for [`SshRunner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshOptions {
    /// The `ssh` program to run.
    pub program: PathBuf,
    /// The `known_hosts` file, such as one the panel writes for this server alone.
    pub known_hosts: PathBuf,
    /// Whether an unknown host key may be learned. A key that differs from the one in
    /// `known_hosts` always fails with [`RunnerError::HostKeyMismatch`].
    pub host_key_check: HostKeyCheck,
    /// How long to wait for the TCP connection and the SSH handshake.
    pub connect_timeout: Duration,
    /// How often to check that the server is still there while a command runs.
    pub keepalive_interval: Duration,
}

impl SshOptions {
    /// The default settings: learn an unknown host key into `known_hosts` on first contact.
    pub fn new(known_hosts: impl Into<PathBuf>) -> Self {
        Self {
            program: PathBuf::from("ssh"),
            known_hosts: known_hosts.into(),
            host_key_check: HostKeyCheck::AcceptNew,
            connect_timeout: Duration::from_secs(10),
            keepalive_interval: Duration::from_secs(15),
        }
    }

    /// Settings that accept only the host key already in `known_hosts`.
    pub fn pinned(known_hosts: impl Into<PathBuf>) -> Self {
        Self {
            host_key_check: HostKeyCheck::Pinned,
            ..Self::new(known_hosts)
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

/// Runs commands on one server through the system `ssh` binary.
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
        option(
            match options.host_key_check {
                HostKeyCheck::AcceptNew => "StrictHostKeyChecking=accept-new",
                HostKeyCheck::Pinned => "StrictHostKeyChecking=yes",
            }
            .into(),
        );
        // Plain host names in known_hosts, so the panel can read back the key it learned, and no
        // rewriting of the file behind the panel's back.
        option("HashKnownHosts=no".into());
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
}

#[async_trait::async_trait]
impl Runner for SshRunner {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        let mut process = Command::new(&self.options.program);
        process.args(self.args(command));
        let program = self.options.program.to_string_lossy().into_owned();
        let running = process::spawn(process, &program, command.stdin.clone(), command.timeout + REMOTE_GRACE)?;
        Ok(watch_host_key(running, self.server.host.clone()))
    }
}

/// Passes every line on, and turns `ssh`'s exit status 255 into
/// [`RunnerError::HostKeyMismatch`] when `ssh` said the host key failed verification.
fn watch_host_key(mut inner: RunningCommand, host: String) -> RunningCommand {
    let (line_tx, lines) = mpsc::channel(256);
    let (exit_tx, exit) = oneshot::channel();
    tokio::spawn(async move {
        let mut failed = false;
        while let Some(line) = inner.next_line().await {
            failed |= line.stream == OutputStream::Stderr && is_host_key_failure(&line.text);
            if line_tx.send(line).await.is_err() {
                break;
            }
        }
        drop(line_tx);
        let result = match inner.wait().await {
            Ok(exit) if failed && exit.code == Some(255) => Err(RunnerError::HostKeyMismatch { host }),
            other => other,
        };
        let _ = exit_tx.send(result);
    });
    RunningCommand::new(lines, exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(user: &str) -> SshRunner {
        let server = ServerTarget {
            host: "203.0.113.10".into(),
            port: 2222,
            user: user.into(),
            key_path: "/var/sokmo/keys/1".into(),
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
            "StrictHostKeyChecking=accept-new",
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
        let pinned = SshRunner::new(server, SshOptions::pinned("/var/sokmo/hosts/1")).unwrap();
        let args: Vec<String> = pinned
            .args(&command("true"))
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|arg| arg == "StrictHostKeyChecking=yes"));
        assert!(!args.iter().any(|arg| arg == "StrictHostKeyChecking=accept-new"));
        assert!(args.iter().any(|arg| arg == "UserKnownHostsFile=/var/sokmo/hosts/1"));
        assert!(args.iter().any(|arg| arg == "HashKnownHosts=no"));
    }

    /// `ssh` prints this and exits with 255 when the server's key is not the pinned one.
    #[tokio::test]
    async fn a_changed_host_key_is_a_security_error() {
        let dir = std::env::temp_dir().join(format!("sokmo-engine-ssh-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake_ssh = dir.join("ssh");
        std::fs::write(
            &fake_ssh,
            "#!/bin/sh\necho '@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@' >&2\n\
             echo '@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @' >&2\n\
             echo 'Host key verification failed.' >&2\nexit 255\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut options = SshOptions::pinned("/kh");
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
        std::fs::write(&fake_ssh, "#!/bin/sh\nsleep 1\necho 'timed out' >&2\nexit 124\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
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
