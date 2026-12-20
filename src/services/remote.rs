//! Running commands on a team's servers through the `sokmo-engine` crate.
//!
//! [`Remote`] is the seam: production binds [`SshRemote`], which uses the enrolled SSH identity over the system
//! `ssh` binary (the engine uses `runuser` or restricted sudo to run as each site), and tests
//! swap in a remote over the engine's `FakeRunner`.
//!
//! The server's private key is decrypted only for the length of a [`Connection`]: it is written to
//! a mode-600 temporary file that is deleted when the connection drops.
//!
//! Each server's SSH host key is pinned (trust on first use): the first connection logs in with
//! `StrictHostKeyChecking=accept-new` and an empty `known_hosts` file of its own, and the key `ssh`
//! wrote there is stored in `servers.host_key`. Every connection after that writes that key alone
//! into a per-server `known_hosts` file and connects with `StrictHostKeyChecking=yes`, so a server
//! that answers with another key fails with a security error until someone re-trusts it
//! (`DELETE /servers/{server}/host-key`).

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use laravel::container::singleton;
use laravel::db;
use laravel::model::update;
use sokmo_engine::{HealthChecker, HttpHealthChecker, RemoteCommand, Runner, ServerTarget, SshOptions, SshRunner};
use tempfile::NamedTempFile;

use crate::models::Server;
use crate::services::{commands, ssh_keys};

/// An open way to run commands on one server.
pub struct Connection {
    pub target: ServerTarget,
    pub runner: Arc<dyn Runner>,
    /// Holds the decrypted key file and the server's `known_hosts` file; dropping them deletes
    /// the files.
    _files: Vec<NamedTempFile>,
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
            _files: Vec::new(),
        }
    }
}

#[async_trait]
pub trait Remote: Send + Sync {
    /// Opens a connection to the server with its selected key.
    async fn connect(&self, server: &Server) -> laravel::Result<Connection>;

    /// The release ships a Linux helper beside the provisioning scripts.
    async fn helper_binary(&self) -> laravel::Result<Vec<u8>> {
        let path = laravel::config().app.base_path.join("ops/sokmo-helper");
        tokio::fs::read(&path)
            .await
            .map_err(|e| laravel::Error::msg(format!("Cannot read {} ({e})", path.display())))
    }

    /// Sends the `GET /up` health checks.
    fn health(&self) -> Arc<dyn HealthChecker>;
}

/// The production remote: the system `ssh` binary and HTTPS health checks.
pub struct SshRemote {
    program: PathBuf,
    health: Arc<dyn HealthChecker>,
}

impl SshRemote {
    /// A remote that runs `program` as `ssh`, such as a stub in tests.
    pub fn new(program: impl Into<PathBuf>, health: Arc<dyn HealthChecker>) -> Self {
        Self {
            program: program.into(),
            health,
        }
    }

    fn options(&self, options: SshOptions) -> SshOptions {
        SshOptions {
            program: self.program.clone(),
            ..options
        }
    }

    /// Logs in once with an empty `known_hosts` file that `ssh` may add the server's key to, then
    /// pins that key. Returns the key now pinned, which is another one when a connection that
    /// started at the same time pinned first.
    async fn learn_host_key(&self, server: &Server, target: &ServerTarget) -> laravel::Result<String> {
        let known_hosts = tempfile::Builder::new().prefix("sokmo-known-hosts-").tempfile()?;
        let runner = SshRunner::new(target.clone(), self.options(SshOptions::new(known_hosts.path())))?;
        let probe = RemoteCommand {
            key: "ssh.probe".to_owned(),
            script: "true".to_owned(),
            display: "ssh (learn the server's host key)".to_owned(),
            stdin: None,
            timeout: Duration::from_secs(30),
        };
        let probed = commands::capture(&runner, &probe).await?;
        if !probed.succeeded {
            return Err(laravel::Error::msg(format!(
                "Sokmo could not log in to {} ({}): {}",
                server.name,
                probed.exit,
                probed.last_line()
            )));
        }

        let written = std::fs::read_to_string(known_hosts.path())?;
        let key = written
            .lines()
            .find_map(ssh_keys::known_host_key)
            .ok_or_else(|| laravel::Error::msg(format!("ssh did not record the host key of {}.", server.name)))?;

        pin_host_key(server.id, &key).await
    }
}

/// Stores `key` as the server's host key unless one is pinned already, and returns the pinned key.
pub async fn pin_host_key(server_id: u64, key: &str) -> laravel::Result<String> {
    let fingerprint =
        ssh_keys::fingerprint(key).ok_or_else(|| laravel::Error::msg("The server's host key could not be read."))?;

    db::transaction(async |_| {
        let mut server = Server::query()
            .filter(Server::id.eq(server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if let Some(pinned) = &server.host_key {
            return Ok(pinned.clone());
        }

        update!(server {
            host_key: Some(key),
            host_key_fingerprint: Some(fingerprint.as_str()),
            host_key_trusted_at: Some(laravel::now().timestamp()),
        })
        .await?;

        Ok(key.to_owned())
    })
    .await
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
        return Err(laravel::Error::msg(format!(
            "Sokmo has no SSH key for {}. Remove the server and add it again.",
            server.name
        )));
    };

    Ok(private_key)
}

#[async_trait]
impl Remote for SshRemote {
    async fn connect(&self, server: &Server) -> laravel::Result<Connection> {
        let private_key = private_key(server)?;
        let key = write_key_file(private_key)?;
        let target = ServerTarget {
            host: server.ip_address.to_string(),
            port: u16::try_from(server.ssh_port).map_err(|_| laravel::Error::msg("The SSH port is not valid."))?,
            user: server.ssh_user.clone(),
            key_path: key.path().to_owned(),
        };
        target.validate()?;

        let host_key = match &server.host_key {
            Some(pinned) => pinned.clone(),
            None => self.learn_host_key(server, &target).await?,
        };
        let mut known_hosts = tempfile::Builder::new().prefix("sokmo-known-hosts-").tempfile()?;
        known_hosts.write_all(known_hosts_line(&target, &host_key).as_bytes())?;
        known_hosts.flush()?;
        let runner = SshRunner::new(target.clone(), self.options(SshOptions::pinned(known_hosts.path())))?;

        Ok(Connection {
            target,
            runner: Arc::new(runner),
            _files: vec![key, known_hosts],
        })
    }

    fn health(&self) -> Arc<dyn HealthChecker> {
        Arc::clone(&self.health)
    }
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
    let health = HttpHealthChecker::new(Duration::from_secs(10))?;

    Ok(SshRemote::new("ssh", Arc::new(health)))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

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
