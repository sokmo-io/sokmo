//! The panel's end of ops/local-server.sh. Only the public line goes to root.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use laravel::container::singleton;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use super::ssh_keys;
use crate::models::WebServer;

pub struct LocalServer {
    socket: PathBuf,
    status: PathBuf,
    boot_id: PathBuf,
    hostname: PathBuf,
    host_key: PathBuf,
    log: PathBuf,
    agent_key: PathBuf,
}

#[singleton]
async fn local_server() -> laravel::Result<LocalServer> {
    Ok(LocalServer {
        socket: "/run/sokmo-local-server.sock".into(),
        status: "/var/lib/sokmo-local-server/status.json".into(),
        boot_id: "/proc/sys/kernel/random/boot_id".into(),
        hostname: "/proc/sys/kernel/hostname".into(),
        host_key: "/etc/ssh/ssh_host_ed25519_key.pub".into(),
        log: "/var/lib/sokmo-local-server/log".into(),
        agent_key: "/etc/ssh/sokmo/authorized_keys/sokmo".into(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ready,
    Running,
    Done,
    Failed,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Default, Deserialize)]
pub struct Report {
    version: u32,
    pub state: State,
    pub web_server: WebServer,
    address: Option<IpAddr>,
    pub memory_mib: u64,
    boot_id: String,
    key: Option<String>,
    port: Option<u16>,
    host_key: Option<String>,
    reason: Option<String>,
}

impl Report {
    pub fn public_address(&self) -> Option<IpAddr> {
        self.address.filter(|ip| super::public_http::is_own_public(*ip))
    }
}

/// How the panel reaches the agent that was set up.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub address: Option<IpAddr>,
    pub port: u16,
    pub host: String,
}

const NO_ANSWER: &str = "The setup service did not answer. Check the service and try again.";
const BUSY: &str = "The server is busy. Wait for the current work to finish and try again.";
const BAD_KEY: &str = "The service could not read the agent key. Update the panel and try again.";

impl LocalServer {
    pub fn in_directory(dir: PathBuf) -> Self {
        Self {
            socket: dir.join("socket"),
            status: dir.join("status.json"),
            boot_id: dir.join("boot_id"),
            hostname: dir.join("hostname"),
            host_key: dir.join("host.pub"),
            log: dir.join("log"),
            agent_key: dir.join("agent.pub"),
        }
    }

    pub fn is_installed(&self) -> bool {
        self.socket.exists()
    }

    /// An agent of some panel takes orders here.
    pub fn has_agent_key(&self) -> bool {
        self.agent_key.symlink_metadata().is_ok()
    }

    pub async fn hostname(&self) -> Option<String> {
        read(&self.hostname).await
    }

    pub async fn host_key(&self) -> Option<String> {
        canonical_key(&read(&self.host_key).await?)
    }

    pub async fn report(&self) -> Report {
        let Some(mut report) = read(&self.status)
            .await
            .and_then(|s| serde_json::from_str::<Report>(&s).ok())
        else {
            return Report::default();
        };
        if report.version != 1 || report.boot_id.is_empty() || report.web_server == WebServer::Unknown {
            return Report::default();
        }
        if report.state == State::Running {
            let Some(boot) = read(&self.boot_id).await.filter(|boot| !boot.is_empty()) else {
                return Report::default();
            };
            if boot != report.boot_id {
                report.state = State::Failed;
                report.reason = Some("interrupted".into());
            }
        }
        report
    }

    pub async fn install(&self, public: &str) -> Result<Found, String> {
        if public.len() >= 300 || public.contains(['\n', '\r', '\0']) || !public.starts_with("ssh-ed25519 ") {
            return Err(BAD_KEY.into());
        }
        let fingerprint = ssh_keys::fingerprint(public).ok_or(BAD_KEY)?;
        if let Err(reason) = self.request(public).await {
            // A worker that was stopped left its run alone. Go on with that one.
            let report = self.report().await;
            let goes_on = report.state == State::Running && report.key.as_deref() == Some(fingerprint.as_str());
            if !(reason == BUSY && goes_on) {
                return Err(reason.into());
            }
        }
        tokio::time::timeout(Duration::from_secs(3600), self.follow(&fingerprint))
            .await
            .unwrap_or(Err(NO_ANSWER.into()))
    }

    async fn request(&self, public: &str) -> Result<(), &'static str> {
        let request = async {
            let stream = UnixStream::connect(&self.socket).await.map_err(|_| NO_ANSWER)?;
            exchange(stream, public).await
        };
        tokio::time::timeout(Duration::from_secs(15), request)
            .await
            .map_err(|_| NO_ANSWER)?
    }

    async fn follow(&self, fingerprint: &str) -> Result<Found, String> {
        loop {
            let report = self.report().await;
            let Some(key) = report.key.as_deref() else {
                return Err(NO_ANSWER.into());
            };
            if key != fingerprint {
                return Err("The setup report does not match this key. Check the service and try again.".into());
            }
            match report.state {
                State::Running => tokio::time::sleep(Duration::from_secs(1)).await,
                State::Done => {
                    let port = report.port.filter(|port| *port > 0);
                    let host = report.host_key.as_deref().and_then(canonical_key);
                    let address = report.public_address();
                    return port
                        .zip(host)
                        .map(|(port, host)| Found { address, port, host })
                        .ok_or_else(|| "SSH details are missing. Check SSH and try again.".to_owned());
                }
                State::Failed => {
                    return Err(match report.reason.as_deref() {
                        Some("interrupted") => "Setup was interrupted. Try again with the saved key.",
                        Some("ssh_unverified") => "SSH did not confirm this server’s key. Check SSH and try again.",
                        Some("agent_unconfirmed") => {
                            "The agent did not confirm setup. Check its installation and try again."
                        }
                        _ => return Err(self.said().await),
                    }
                    .into());
                }
                State::Ready | State::Unknown => return Err(NO_ANSWER.into()),
            }
        }
    }

    /// Why a step stopped, in its own words.
    async fn said(&self) -> String {
        let log = read(&self.log).await.unwrap_or_default();
        log.lines().rev().find_map(|line| line.strip_prefix(SAID)).map_or_else(
            || "Sokmo could not install its agent. Look at /var/lib/sokmo-local-server/log and try again.".into(),
            str::to_owned,
        )
    }
}

/// A sentence of a step in the log of ops/local-server.sh.
const SAID: &str = "[err] ";

async fn exchange(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    public: &str,
) -> Result<(), &'static str> {
    stream
        .write_all(format!("{public}\n").as_bytes())
        .await
        .map_err(|_| NO_ANSWER)?;
    stream.shutdown().await.map_err(|_| NO_ANSWER)?;
    let mut answer = String::new();
    stream
        .take(256)
        .read_to_string(&mut answer)
        .await
        .map_err(|_| NO_ANSWER)?;
    match answer.trim_end_matches('\n') {
        "accepted" | "done" => Ok(()),
        "refused busy" => Err(BUSY),
        "refused key" => Err("The service refused the agent key. Check which panel manages this server."),
        "refused setup" => Err("The service cannot start setup. Check the panel installation and try again."),
        "refused format" => Err(BAD_KEY),
        _ => Err(NO_ANSWER),
    }
}

fn canonical_key(line: &str) -> Option<String> {
    let mut key = ssh_key::PublicKey::from_openssh(line).ok()?;
    key.set_comment("");
    if key.algorithm() != ssh_key::Algorithm::Ed25519 {
        return None;
    }
    key.to_openssh().ok()
}

async fn read(path: &Path) -> Option<String> {
    const LIMIT: u64 = 16 * 1024;
    let file = tokio::fs::File::open(path).await.ok()?;
    let mut text = String::new();
    let size = file.take(LIMIT + 1).read_to_string(&mut text).await.ok()?;
    (size <= LIMIT as usize).then(|| text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_service_reads_one_line_and_eof_before_it_replies() {
        let pair = ssh_keys::generate(&format!("sokmo@{}", laravel::str::uuid())).unwrap();
        let public = ssh_keys::public_key(&pair.private_key).unwrap();
        assert_eq!(public, pair.public_key);
        for (reply, reason) in [
            ("accepted", None),
            ("done", None),
            ("refused busy", Some("Wait")),
            ("refused key", Some("key")),
            ("refused setup", Some("installation")),
            ("refused format", Some("Update")),
            ("", Some("answer")),
            ("unexpected", Some("answer")),
        ] {
            let (client, mut root) = tokio::io::duplex(512);
            let respond = async {
                let mut input = String::new();
                root.read_to_string(&mut input).await.unwrap();
                assert_eq!(input, format!("{public}\n"));
                root.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                root.shutdown().await.unwrap();
            };
            let (answer, ()) = tokio::time::timeout(Duration::from_secs(2), async {
                tokio::join!(exchange(client, &public), respond)
            })
            .await
            .unwrap();
            match reason {
                Some(reason) => assert!(answer.unwrap_err().contains(reason)),
                None => answer.unwrap(),
            }
        }
    }

    #[tokio::test]
    async fn only_a_finished_run_for_this_key_can_supply_ssh_details() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let local = LocalServer::in_directory(dir.path().to_owned());
        assert_eq!(local.follow("expected").await, Err(NO_ANSWER.into()));
        let host = ssh_keys::generate("").unwrap().public_key;
        let mut report = serde_json::json!({"version":1, "state":"done","boot_id":"now","web_server":"caddy",
            "memory_mib":1900,"key":"expected","port":2200,"host_key":host});
        let save = |report: &serde_json::Value| std::fs::write(&local.status, report.to_string()).unwrap();
        save(&report);
        assert!(local.follow("other").await.is_err());
        let found = local.follow("expected").await.unwrap();
        assert_eq!((found.address, found.port, found.host), (None, 2200, host));
        report["port"] = 0.into();
        save(&report);
        assert!(local.follow("expected").await.is_err());
        report["state"] = "failed".into();
        report["reason"] = "interrupted".into();
        save(&report);
        assert!(local.follow("expected").await.unwrap_err().contains("interrupted"));
        report["reason"] = "provision".into();
        save(&report);
        assert!(local.follow("expected").await.unwrap_err().contains("log"));
        let why = "This server needs sokmo-agent 0.23.0 or later. Try again later.";
        std::fs::write(&local.log, format!("Running 08-agent\n[err] {why}\n08-agent failed.\n")).unwrap();
        assert_eq!(local.follow("expected").await.unwrap_err(), why);
    }
}
