//! Running commands on a team's servers through the `sokmo-engine` crate.
//!
//! [`Remote`] is the seam: production binds [`SshRemote`], which uses the enrolled SSH identity over the system
//! `ssh` binary (the engine uses `runuser` or restricted sudo to run as each site), and tests
//! swap in a remote over the engine's `FakeRunner`.
//!
//! The server's private key is decrypted only for the length of a [`Connection`]: it is written to
//! a mode-600 temporary file that is deleted when the connection drops.
//!
//! Only the connect report or a fingerprint verified by the owner can establish a pin.
//! Every login uses strict checking against a private, per-server known_hosts file.
//!
//! On the panel's own machine, scans, commands and log streams use the saved SSH port on 127.0.0.1.
//! The same address names the pinned key in known_hosts. After a restore on a different machine,
//! SSH refuses its new host key before any command runs.

use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use laravel::container::singleton;
use sokmo_engine::{
    HealthChecker, HttpHealthChecker, Place, RemoteCommand, Runner, RunnerError, RunningCommand, ServerTarget,
    SshOptions, SshRunner, agent,
};
use tempfile::NamedTempFile;
use tokio::sync::OnceCell;

use crate::config::sokmo::Sokmo;
use crate::models::{Server, ServerStatus, Site};
use crate::services::health_report::SCRIPTS;
use crate::services::jobs::newer_note;
use crate::services::public_http::{Reach, gives_credentials, is_public_ip};
use crate::services::ssh_keys;

const POLL_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const NETWORK_CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// An open way to run commands on one server.
pub struct Connection {
    pub target: ServerTarget,
    pub runner: Arc<dyn Runner>,
    /// Shared with the [`Guard`] of the runner.
    agent_too_new: Arc<AtomicBool>,
    /// Holds the decrypted key file and the server's `known_hosts` file; dropping them deletes
    /// the files.
    _files: Arc<Vec<NamedTempFile>>,
}

/// Names the owner of one site in every command that knows the site only by its number.
struct Owned {
    runner: Arc<dyn Runner>,
    owner: String,
    /// Shared with the [`Guard`] below it, which then holds the command back.
    agent_too_new: Arc<AtomicBool>,
    /// Whether the agent can compare owners.
    compares: OnceCell<bool>,
}

impl Owned {
    async fn command(&self, command: &RemoteCommand) -> Result<RemoteCommand, RunnerError> {
        let owned = agent::owned(command.clone(), &self.owner).map_err(RunnerError::Invalid)?;
        let held_back = self.agent_too_new.load(Ordering::Relaxed);
        if owned.script == command.script || held_back || *self.compares.get_or_try_init(|| self.ask()).await? {
            return Ok(owned);
        }
        Ok(command.clone())
    }

    /// Only an agent that says it is older gets a command without the owner.
    async fn ask(&self) -> Result<bool, RunnerError> {
        let mut running = self.runner.run(&agent::version()).await?;
        let mut version = None;
        while let Some(line) = running.next_line().await {
            version = version.or_else(|| agent::parse_version(&line.text));
            if agent::parse_protocol(&line.text).is_some_and(|protocol| protocol > agent::PROTOCOL) {
                self.agent_too_new.store(true, Ordering::Relaxed);
            }
        }
        running.wait().await?;
        Ok(version.is_none_or(|version| version >= agent::OWNER_AGENT))
    }
}

#[async_trait]
impl Runner for Owned {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.runner.run(&self.command(command).await?).await
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.runner.follow(&self.command(command).await?).await
    }
}

impl Connection {
    pub fn agent(&self) -> bool {
        self.target.user == sokmo_engine::agent::USER
    }

    /// A connection over any runner, for fakes. Nothing is written to disk.
    pub fn new(target: ServerTarget, runner: Arc<dyn Runner>) -> Self {
        Self {
            target,
            runner,
            agent_too_new: Arc::default(),
            _files: Arc::default(),
        }
    }

    /// The same connection for work on one site: the agent changes nothing when the site's number belongs to
    /// another one. An older agent cannot compare them, but it did so at the end of the site's setup. `reported` is
    /// the version that the server just said. Without it, the server is asked before the first such command: what
    /// the panel saved can be older.
    pub fn of_site(&self, reported: Option<(u64, u64, u64)>, site: &Site) -> Self {
        let runner = if self.agent() {
            Arc::new(Owned {
                runner: Arc::clone(&self.runner),
                owner: site.public_id.to_string(),
                agent_too_new: Arc::clone(&self.agent_too_new),
                compares: OnceCell::new_with(reported.map(|version| version >= agent::OWNER_AGENT)),
            })
        } else {
            Arc::clone(&self.runner)
        };
        Self {
            target: self.target.clone(),
            runner,
            agent_too_new: Arc::clone(&self.agent_too_new),
            _files: Arc::clone(&self._files),
        }
    }

    /// What the version check just heard. It counts for the next command of this connection.
    pub fn agent_too_new(&self, yes: bool) {
        self.agent_too_new.store(yes, Ordering::Relaxed);
    }

    fn guarded(mut self, server: &Server) -> Self {
        self.agent_too_new(server.newer_agent().is_some());
        self.runner = Arc::new(Guard {
            runner: self.runner,
            agent_too_new: self.agent_too_new.clone(),
            server: server.name.clone(),
        });
        self
    }
}

/// Holds back every command for an agent that speaks a newer protocol than this panel. The version check goes on,
/// because only that ends it, and so do the health scripts, which ask nothing of the agent.
struct Guard {
    runner: Arc<dyn Runner>,
    agent_too_new: Arc<AtomicBool>,
    server: String,
}

impl Guard {
    fn check(&self, command: &RemoteCommand) -> Result<(), RunnerError> {
        let key = command.key.as_str();
        let harmless = key == sokmo_engine::agent::version().key || SCRIPTS.iter().any(|(script, ..)| *script == key);
        if harmless || !self.agent_too_new.load(Ordering::Relaxed) {
            return Ok(());
        }
        Err(RunnerError::Refused(newer_note(&self.server)))
    }
}

#[async_trait]
impl Runner for Guard {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.check(command)?;
        self.runner.run(command).await
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.check(command)?;
        self.runner.follow(command).await
    }
}

#[async_trait]
pub trait Remote: Send + Sync {
    /// Read an untrusted Ed25519 host key without logging in.
    async fn scan_host_key(&self, server: &Server) -> Option<String>;

    /// Opens a connection to the server with its selected key.
    async fn connect(&self, server: &Server) -> laravel::Result<Connection> {
        server.ensure_known()?;
        Ok(self.connect_with_timeout(server, None).await?.guarded(server))
    }

    /// SSH opens a new connection for every command. Apply the deadline to each handshake. Call [`Self::connect`] or
    /// [`Self::connect_for_poll`] instead: they also look at the protocol of the agent.
    async fn connect_with_timeout(&self, server: &Server, timeout: Option<Duration>) -> laravel::Result<Connection>;

    async fn connect_for_poll(&self, server: &Server) -> laravel::Result<Connection> {
        server.ensure_known()?;
        let connection = tokio::time::timeout(
            POLL_CONNECT_TIMEOUT,
            self.connect_with_timeout(server, Some(POLL_CONNECT_TIMEOUT)),
        )
        .await
        .map_err(|_| laravel::Error::msg("SSH connection timed out after 3 seconds"))??;
        Ok(connection.guarded(server))
    }

    /// Sends the `GET /up` health checks.
    fn health(&self) -> Arc<dyn HealthChecker>;

    fn polling_health(&self) -> Arc<dyn HealthChecker> {
        self.health()
    }

    /// How long a setup waits for a server that restarts.
    fn restart_wait(&self) -> sokmo_engine::RestartWait {
        sokmo_engine::RestartWait::default()
    }

    /// Whether the panel's own network works, so a cut line at the panel is not blamed on its servers.
    async fn panel_online(&self) -> bool;

    /// Whether a server's address answers from here, on the ports a site uses. `None` when the panel
    /// cannot tell, because its own network does not carry that kind of address.
    async fn answers_outside(&self, address: IpAddr) -> Option<bool>;

    /// Whether a machine answers from here on this port.
    async fn reaches(&self, address: SocketAddr) -> bool;
}

/// The production remote: the system `ssh` binary and HTTPS health checks.
pub struct SshRemote {
    program: PathBuf,
    health: Arc<dyn HealthChecker>,
    polling_health: Arc<dyn HealthChecker>,
}

impl SshRemote {
    /// A remote that runs `program` as `ssh`, such as a stub in tests.
    pub fn new(program: impl Into<PathBuf>, health: Arc<dyn HealthChecker>) -> Self {
        Self {
            program: program.into(),
            polling_health: health.clone(),
            health,
        }
    }
}

fn required_host_key(key: Option<&str>) -> laravel::Result<&str> {
    let Some(key) = key.filter(|key| !key.trim().is_empty()) else {
        return Err(laravel::Error::msg(
            "No SSH host key pinned. An owner must verify the fingerprint on the server page before Sokmo can connect.",
        ));
    };
    if key.contains(['\r', '\n']) {
        return Err(laravel::Error::msg(
            "Invalid SSH host key. Verify the server fingerprint again.",
        ));
    }
    Ok(key)
}

/// Said where an address is entered, and before the first connection.
pub const NOT_ITS_OWN: &str = "Enter the server’s own address. This one points back to the panel.";
pub const NO_PRIVATE: &str = "This panel only takes servers with a public address.";

/// Why the panel does not connect to a server at this address.
pub fn refused_address(address: IpAddr) -> Option<&'static str> {
    let reach = Reach::of_panel();
    if reach.allows(address) {
        None
    } else if (Reach { private: true, ..reach }).allows(address) {
        Some(NO_PRIVATE)
    } else {
        Some(NOT_ITS_OWN)
    }
}

/// A server that is set up keeps working at the address it has.
pub fn may_connect(server: &Server) -> Result<(), &'static str> {
    if laravel::config().section::<Sokmo>().demo {
        return Err("This server is an example, so there is nothing to connect to.");
    }
    if !server.known() {
        return Err(Server::UNKNOWN);
    }
    if server.known_status() == ServerStatus::Ready && !gives_credentials(server.ip_address) {
        return Ok(());
    }
    refused_address(server.ip_address).map_or(Ok(()), Err)
}

/// The `known_hosts` line for `key` on `target`: `host` on port 22, `[host]:port` on any other.
pub fn known_hosts_line(target: &ServerTarget, key: &str) -> String {
    if target.port == 22 {
        format!("{} {key}\n", target.host)
    } else {
        format!("[{}]:{} {key}\n", target.host, target.port)
    }
}

/// Select exactly the credential for the requested login, including during enrollment.
pub fn private_key(server: &Server) -> laravel::Result<&str> {
    let key = match server.ssh_user.as_str() {
        "root" => &server.ssh_private_key,
        sokmo_engine::agent::USER => &server.agent_private_key,
        _ => return Err(laravel::Error::msg("Unknown server SSH identity")),
    };
    let Some(private_key) = key else {
        if server.runs_panel {
            return Err(laravel::Error::msg(
                "The panel has lost its agent key. Restore a panel copy that contains the key.",
            ));
        }
        return Err(laravel::Error::msg(format!(
            "Sokmo has no SSH key for {}. Remove the server and add it again.",
            server.name
        )));
    };

    Ok(private_key)
}

#[async_trait]
impl Remote for SshRemote {
    async fn scan_host_key(&self, server: &Server) -> Option<String> {
        may_connect(server).ok()?;
        let mut scan = tokio::process::Command::new(self.program.with_file_name("ssh-keyscan"));
        scan.args([
            "-T",
            "5",
            "-t",
            "ed25519",
            "-p",
            &server.ssh_port.to_string(),
            &server.ssh_address().to_string(),
        ])
        .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(8), scan.output())
            .await
            .ok()?
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let key = std::str::from_utf8(&output.stdout)
            .ok()?
            .lines()
            .find_map(ssh_keys::known_host_key)?;
        let parsed = ssh_key::PublicKey::from_openssh(&key).ok()?;
        (parsed.algorithm() == ssh_key::Algorithm::Ed25519 && parsed.to_openssh().ok()? == key).then_some(key)
    }

    async fn connect_with_timeout(&self, server: &Server, timeout: Option<Duration>) -> laravel::Result<Connection> {
        may_connect(server).map_err(laravel::Error::msg)?;
        let host_key = required_host_key(server.host_key.as_deref())?;
        let private_key = private_key(server)?;
        let key = write_key_file(private_key)?;
        let target = ServerTarget {
            host: server.ssh_address().to_string(),
            port: u16::try_from(server.ssh_port).map_err(|_| laravel::Error::msg("The SSH port is not valid."))?,
            user: server.ssh_user.clone(),
            key_path: key.path().to_owned(),
            web_server: server.web_server.engine()?,
        };
        target.validate()?;

        let mut known_hosts = tempfile::Builder::new().prefix("sokmo-known-hosts-").tempfile()?;
        known_hosts.write_all(known_hosts_line(&target, host_key).as_bytes())?;
        known_hosts.flush()?;
        let mut options = SshOptions::new(known_hosts.path());
        options.program = self.program.clone();
        if let Some(timeout) = timeout {
            options.connect_timeout = timeout;
        }
        let runner = SshRunner::new(target.clone(), options)?;

        Ok(Connection {
            target,
            runner: Arc::new(runner),
            agent_too_new: Arc::default(),
            _files: Arc::new(vec![key, known_hosts]),
        })
    }

    fn health(&self) -> Arc<dyn HealthChecker> {
        Arc::clone(&self.health)
    }

    fn polling_health(&self) -> Arc<dyn HealthChecker> {
        Arc::clone(&self.polling_health)
    }

    async fn panel_online(&self) -> bool {
        any_answers(&laravel::config().section::<Sokmo>().network_check).await
    }

    async fn answers_outside(&self, address: IpAddr) -> Option<bool> {
        for port in [443, 80] {
            if reaches(SocketAddr::new(address, port)).await {
                return Some(true);
            }
        }
        // The same silence comes from a panel without IPv6, so something else has to answer over it.
        let config = laravel::config();
        family_works(&config.section::<Sokmo>().network_check, address.is_ipv6())
            .await
            .then_some(false)
    }

    async fn reaches(&self, address: SocketAddr) -> bool {
        reaches(address).await
    }
}

/// Whether any `host:port` in the list accepts a connection. An empty list turns the check off.
async fn any_answers(hosts: &str) -> bool {
    let hosts: Vec<&str> = hosts.split([',', ' ']).filter(|host| !host.is_empty()).collect();
    if hosts.is_empty() {
        return true;
    }
    for host in hosts {
        if let Ok(Ok(_)) = tokio::time::timeout(NETWORK_CHECK_TIMEOUT, tokio::net::TcpStream::connect(host)).await {
            return true;
        }
    }
    false
}

/// Whether a machine is there. One that refuses the port answers too: the web server opens its ports
/// with the first site, and a firewall in between stays silent.
async fn reaches(address: SocketAddr) -> bool {
    match tokio::time::timeout(NETWORK_CHECK_TIMEOUT, tokio::net::TcpStream::connect(address)).await {
        Ok(Ok(_)) => true,
        Ok(Err(error)) => error.kind() == std::io::ErrorKind::ConnectionRefused,
        Err(_) => false,
    }
}

/// Whether one of the `host:port` in the list answers over IPv6, or over IPv4.
async fn family_works(hosts: &str, v6: bool) -> bool {
    for host in hosts.split([',', ' ']).filter(|host| !host.is_empty()) {
        let Ok(Ok(found)) = tokio::time::timeout(NETWORK_CHECK_TIMEOUT, tokio::net::lookup_host(host)).await else {
            continue;
        };
        let Some(address) = found.into_iter().find(|address| address.is_ipv6() == v6) else {
            continue;
        };
        if reaches(address).await {
            return true;
        }
    }
    false
}

/// `tempfile` creates the file with mode 600 and a random name, and removes it on drop.
fn write_key_file(private_key: &str) -> laravel::Result<NamedTempFile> {
    let mut file = tempfile::Builder::new().prefix("sokmo-key-").tempfile()?;
    file.write_all(private_key.as_bytes())?;
    if !private_key.ends_with('\n') {
        file.write_all(b"\n")?;
    }
    file.flush()?;

    Ok(file)
}

#[singleton(as = dyn Remote)]
async fn ssh_remote() -> laravel::Result<SshRemote> {
    let timeout = Duration::from_secs(10);
    let reach = Reach::of_panel();
    let demo = laravel::config().section::<Sokmo>().demo;
    let rule = move |address: IpAddr| match !demo && reach.allows(address) {
        true if is_public_ip(address) => Place::Open,
        true => Place::Quiet,
        false => Place::Closed,
    };
    Ok(SshRemote {
        program: "ssh".into(),
        health: Arc::new(HttpHealthChecker::within(timeout, timeout, rule)?),
        polling_health: Arc::new(HttpHealthChecker::within(timeout, POLL_CONNECT_TIMEOUT, rule)?),
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn login_requires_one_pinned_host_key() {
        for missing in [None, Some(""), Some("  ")] {
            let error = required_host_key(missing).unwrap_err();
            assert!(error.to_string().contains("No SSH host key pinned"));
        }
        assert!(required_host_key(Some("ssh-ed25519 AAAA\n* ssh-ed25519 AAAA")).is_err());
        let key = ssh_keys::generate("console").unwrap().public_key;
        let target = ServerTarget {
            host: "2001:db8::1".into(),
            port: 2222,
            user: "root".into(),
            key_path: "/tmp/key".into(),
            web_server: Default::default(),
        };
        assert_eq!(
            known_hosts_line(&target, required_host_key(Some(&key)).unwrap()),
            format!("[2001:db8::1]:2222 {key}\n")
        );
    }

    #[tokio::test]
    async fn a_silent_address_counts_only_where_its_family_works() {
        let open = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open_at = open.local_addr().unwrap();
        let closed_at = {
            let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            closed.local_addr().unwrap()
        };
        assert!(reaches(open_at).await);
        // A web server without sites refuses, and that is an answer too.
        assert!(reaches(closed_at).await);
        assert!(family_works(&format!("nothing.invalid:443, {open_at}"), false).await);
        for (hosts, v6) in [(open_at.to_string(), true), (String::new(), false)] {
            assert!(!family_works(&hosts, v6).await, "{hosts}");
        }
    }

    #[tokio::test]
    async fn one_answering_host_means_the_panel_is_online() {
        let open = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open_at = open.local_addr().unwrap();
        // Bound but not listening: it refuses, and no other program can take the port.
        let closed = tokio::net::TcpSocket::new_v4().unwrap();
        closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let closed_at = closed.local_addr().unwrap();

        assert!(any_answers(&format!("{closed_at}, {open_at}")).await);
        assert!(!any_answers(&closed_at.to_string()).await);
        assert!(any_answers(" ").await);
    }

    #[test]
    fn the_key_file_is_private_and_removed_on_drop() {
        let file = write_key_file("-----BEGIN OPENSSH PRIVATE KEY-----\nx\n-----END OPENSSH PRIVATE KEY-----").unwrap();
        let path = file.path().to_owned();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(std::fs::read_to_string(&path).unwrap().ends_with("-----\n"));

        drop(file);
        assert!(!path.exists());
    }
}
