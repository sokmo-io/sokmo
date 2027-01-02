use crate::support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app::models::{AuditLog, Server, ServerStatus, TeamRole};
use app::services::remote::{Remote, SshRemote};
use app::services::{commands, ssh_keys};
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::runner::write_program;
use sokmo_engine::{FakeHealthChecker, RemoteCommand};

/// Stub key discovery and login separately so a scan cannot count as a login.
struct FakeSsh {
    dir: tempfile::TempDir,
}

impl FakeSsh {
    fn new(host_key: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"#!/bin/sh
dir=$(dirname "$0")
for arg in "$@"; do
  case "$arg" in
    ConnectTimeout=*) echo "${arg#ConnectTimeout=}" >> "$dir/timeouts" ;;
    UserKnownHostsFile=*) known=${arg#UserKnownHostsFile=} ;;
    StrictHostKeyChecking=*) mode=${arg#StrictHostKeyChecking=} ;;
  esac
done
echo "$mode" >> "$dir/modes"
key=$(cat "$dir/host_key")
if grep -qF "$key" "$known" 2>/dev/null; then exit 0; fi
echo '@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@' >&2
echo '@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @' >&2
echo 'Host key verification failed.' >&2
exit 255
"#;
        write_program(dir.path().join("ssh"), script).unwrap();
        write_program(
            dir.path().join("ssh-keyscan"),
            r#"#!/bin/sh
[ "$1 $2 $3 $4 $5" = "-T 5 -t ed25519 -p" ] || exit 1
echo "[$7]:$6 $(cat "$(dirname "$0")/host_key")"
"#,
        )
        .unwrap();
        let fake = Self { dir };
        fake.present(host_key);
        fake
    }

    fn present(&self, host_key: &str) {
        std::fs::write(self.dir.path().join("host_key"), host_key).unwrap();
    }

    fn program(&self) -> PathBuf {
        self.dir.path().join("ssh")
    }

    fn modes(&self) -> Vec<String> {
        read_lines(&self.dir.path().join("modes"))
    }

    fn remote(&self) -> SshRemote {
        SshRemote::new(self.program(), Arc::new(FakeHealthChecker::always(200)))
    }
}

/// The panel of a team that turned private servers off later.
fn without_private_servers() -> Application {
    app::testing::configure()
        .with_env("SOKMO_PRIVATE_SERVERS", "false")
        .create()
}

/// A server that is set up keeps its private address, so its new key can be verified too.
#[laravel::test(app = without_private_servers)]
async fn a_ready_server_with_a_private_address_gets_a_new_key(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let keys = ssh_keys::generate("sokmo@test")?;
    let key = keys.public_key.split(' ').take(2).collect::<Vec<_>>().join(" ");
    let ssh = FakeSsh::new(&key);
    app.swap_as(Arc::new(ssh.remote()) as Arc<dyn Remote>);
    for (status, address, verified) in [
        (ServerStatus::Waiting, "10.0.0.5", false),
        (ServerStatus::Ready, "169.254.169.254", false),
        (ServerStatus::Ready, "10.0.0.5", true),
    ] {
        let mut server = Server::factory().recycle(&team).create().await?;
        update!(server {
            status,
            ip_address: address.parse::<std::net::IpAddr>()?,
            host_key: None::<String>
        })
        .await?;
        let answer = app
            .post(format!("/servers/{}/host-key", server.public_id))
            .acting_as(&user)
            .json(json!({ "fingerprint": ssh_keys::fingerprint(&key) }))
            .await;
        if verified {
            answer.assert_redirect();
        } else {
            answer.assert_invalid(&["fingerprint"]);
        }
        assert_eq!(
            Server::find_or_fail(server.id).await?.host_key.is_some(),
            verified,
            "{status:?} {address}"
        );
    }
    Ok(())
}

fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A server host key, as `<type> <base64>`.
fn host_key() -> String {
    let pair = ssh_keys::generate("root@host").unwrap();
    pair.public_key.rsplit_once(' ').unwrap().0.to_owned()
}

fn uptime() -> RemoteCommand {
    RemoteCommand {
        key: "test.uptime".into(),
        script: "uptime".into(),
        display: "uptime".into(),
        stdin: None,
        timeout: std::time::Duration::from_secs(10),
    }
}

async fn server_with_key(team: &app::models::Team) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        ssh_private_key: "-----BEGIN OPENSSH PRIVATE KEY-----\nfake\n-----END OPENSSH PRIVATE KEY-----\n"
    })
    .await?;
    Ok(server)
}

async fn pinned(team: &app::models::Team, key: &str) -> laravel::Result<Server> {
    let mut server = server_with_key(team).await?;
    update!(server {
        host_key: Some(key),
        host_key_fingerprint: ssh_keys::fingerprint(key),
        host_key_trusted_at: Some(laravel::now().timestamp())
    })
    .await?;
    Ok(server)
}

#[laravel::test]
async fn no_pin_refuses_even_the_first_login(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = server_with_key(&team).await?;
    let ssh = FakeSsh::new(&host_key());
    let error = ssh.remote().connect(&server).await.err().or_abort(500)?;
    assert!(error.to_string().contains("No SSH host key pinned"), "{error}");
    assert!(ssh.modes().is_empty());
    assert!(Server::find_or_fail(server.id).await?.host_key.is_none());
    Ok(())
}

#[laravel::test]
async fn an_owner_verifies_the_console_fingerprint_before_the_first_login(app: Application) -> laravel::Result<()> {
    let key = host_key();
    let ssh = FakeSsh::new(&key);
    app.swap_as(Arc::new(ssh.remote()) as Arc<dyn Remote>);
    let (user, team) = support::owner().await?;
    let server = server_with_key(&team).await?;
    let path = format!("/servers/{}", server.public_id);
    let url = format!("{path}/host-key");
    app.post(&url)
        .acting_as(&user)
        .json(json!({"fingerprint":ssh_keys::fingerprint(&host_key())}))
        .await
        .assert_status(422)
        .assert_invalid_messages(&[("fingerprint", "does not match")]);
    assert!(Server::find_or_fail(server.id).await?.host_key.is_none());
    app.post(&url)
        .acting_as(&user)
        .form([("fingerprint", ssh_keys::fingerprint(&key).unwrap())])
        .await
        .assert_redirect_to(&path);
    assert!(ssh.modes().is_empty());
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.host_key.as_ref(), Some(&key));
    assert_eq!(saved.host_key_fingerprint, ssh_keys::fingerprint(&key));
    assert!(saved.host_key_trusted_at.is_some());
    let connection = ssh.remote().connect(&saved).await?;
    assert!(commands::capture(&*connection.runner, &uptime()).await?.succeeded);
    assert_eq!(ssh.modes(), ["yes"]);
    let other = host_key();
    ssh.present(&other);
    app.post(&url)
        .acting_as(&user)
        .json(json!({"fingerprint":ssh_keys::fingerprint(&other)}))
        .await
        .assert_status(422)
        .assert_invalid(&["fingerprint"]);
    assert_eq!(Server::find_or_fail(server.id).await?.host_key, Some(key));
    Ok(())
}

#[laravel::test]
async fn only_an_owner_of_this_team_can_pin_the_server(app: Application) -> laravel::Result<()> {
    let ssh = FakeSsh::new(&host_key());
    app.swap_as(Arc::new(ssh.remote()) as Arc<dyn Remote>);
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let (outsider, _) = support::owner().await?;
    let server = server_with_key(&team).await?;
    let url = format!("/servers/{}/host-key", server.public_id);
    app.post(&url).await.assert_redirect_to("/login");
    app.post(&url)
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.post(&url)
        .acting_as(&outsider)
        .json(json!({}))
        .await
        .assert_not_found();
    assert!(Server::find_or_fail(server.id).await?.host_key.is_none());
    Ok(())
}

#[laravel::test]
async fn a_changed_host_key_fails_with_a_security_error(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let pinned = pinned(&team, &host_key()).await?;
    let ssh = FakeSsh::new(&host_key());
    let connection = ssh.remote().connect(&pinned).await?;
    let error = commands::capture(&*connection.runner, &uptime())
        .await
        .err()
        .or_abort(500)?;
    assert!(error.to_string().contains("SECURITY: the SSH host key of"), "{error}");
    assert!(error.to_string().contains("re-trust its host key"), "{error}");

    // The pin stays as it was.
    let after = Server::find_or_fail(pinned.id).await?;
    assert_eq!(after.host_key, pinned.host_key);

    Ok(())
}

#[laravel::test]
async fn resetting_requires_verification_again(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = pinned(&team, &host_key()).await?;
    let old_fingerprint = server.host_key_fingerprint.clone().or_abort(500)?;

    let page = app.get(format!("/servers/{}", server.public_id)).acting_as(&user).await;
    let props = page.assert_ok().assert_inertia().page().props["server"].clone();
    assert_eq!(props["host_key_fingerprint"], json!(old_fingerprint));
    assert!(props.get("host_key").is_none());

    app.delete(format!("/servers/{}/host-key", server.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to(format!("/servers/{}", server.public_id));

    let reset = Server::find_or_fail(server.id).await?;
    assert!(reset.host_key.is_none() && reset.host_key_fingerprint.is_none());
    let audit = AuditLog::first_where(AuditLog::action.eq("server.host_key.reset"))
        .await?
        .or_abort(404)?;
    assert_eq!(audit.target, server.name);
    assert_eq!(
        audit.meta,
        Some(json!({ "server_id": server.id, "previous_fingerprint": old_fingerprint }))
    );

    let ssh = FakeSsh::new(&host_key());
    assert!(ssh.remote().connect(&reset).await.is_err());
    assert!(ssh.modes().is_empty());
    Ok(())
}

#[laravel::test]
async fn deployers_cannot_re_trust_a_server(app: Application) -> laravel::Result<()> {
    let (deployer, team) = support::member(TeamRole::Deployer).await?;
    let server = pinned(&team, &host_key()).await?;

    app.delete(format!("/servers/{}/host-key", server.public_id))
        .acting_as(&deployer)
        .await
        .assert_forbidden();
    assert!(Server::find_or_fail(server.id).await?.host_key.is_some());

    Ok(())
}

#[laravel::test]
async fn the_agent_uses_its_own_key_and_the_pinned_host(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let key = host_key();
    let mut server = pinned(&team, &key).await?;
    let ssh = FakeSsh::new(&key);
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "agent-key"
    })
    .await?;
    let connection = ssh.remote().connect(&server).await?;
    assert_eq!(connection.target.user, "sokmo");
    assert_eq!(std::fs::read_to_string(&connection.target.key_path)?, "agent-key\n");
    assert!(commands::capture(&*connection.runner, &uptime()).await?.succeeded);
    assert_eq!(ssh.modes(), ["yes"]);
    Ok(())
}

#[laravel::test]
async fn only_polling_shortens_the_ssh_handshake(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let key = host_key();
    let server = pinned(&team, &key).await?;
    let ssh = FakeSsh::new(&key);
    let remote = ssh.remote();
    let poll = remote.connect_for_poll(&server).await?;
    let deploy = remote.connect(&server).await?;
    for connection in [poll, deploy] {
        assert!(commands::capture(&*connection.runner, &uptime()).await?.succeeded);
    }
    assert_eq!(read_lines(&ssh.dir.path().join("timeouts")), ["3", "10"]);
    Ok(())
}

#[laravel::test]
async fn only_ssh_uses_loopback_on_the_panel_server(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let key = host_key();
    let ssh = FakeSsh::new(&key);
    let remote = ssh.remote();
    let mut server = pinned(&team, &key).await?;
    let address = "203.0.113.7".parse::<std::net::IpAddr>()?;
    let agent = ssh_keys::generate("sokmo@test")?;
    update!(server {
        ip_address: address,
        ssh_user: "sokmo",
        ssh_port: 2222,
        agent_private_key: &agent.private_key
    })
    .await?;
    assert_eq!(remote.connect(&server).await?.target.host, "203.0.113.7");
    update!(server { runs_panel: true }).await?;
    assert!(server.public_addresses().reached_by(&[address]));
    assert!(!server.public_addresses().reached_by(&["127.0.0.1".parse()?]));
    let connection = remote.connect(&server).await?;
    let target = &connection.target;
    assert_eq!(target.host, "127.0.0.1");
    assert_eq!(target.port, 2222);
    assert_eq!(target.user, "sokmo");
    assert!(std::fs::read_to_string(&target.key_path)?.trim() == agent.private_key.trim());
    assert_eq!(
        app::services::remote::known_hosts_line(target, &key),
        format!("[127.0.0.1]:2222 {key}\n")
    );
    assert!(commands::capture(&*connection.runner, &uptime()).await?.succeeded);
    assert_eq!(ssh.modes(), ["yes"]);
    Ok(())
}

#[laravel::test]
async fn the_panel_scans_its_own_ssh_port_on_loopback(_app: Application) -> laravel::Result<()> {
    let key = host_key();
    let ssh = FakeSsh::new(&key);
    write_program(
        ssh.dir.path().join("ssh-keyscan"),
        r#"#!/bin/sh
[ "$6 $7" = "2222 127.0.0.1" ] || exit 1
echo "[$7]:$6 $(cat "$(dirname "$0")/host_key")"
"#,
    )?;
    let server = Server::factory()
        .create()
        .ip_address("203.0.113.7".parse::<std::net::IpAddr>()?)
        .ssh_port(2222)
        .runs_panel(true)
        .await?;
    assert_eq!(ssh.remote().scan_host_key(&server).await, Some(key));
    assert!(ssh.modes().is_empty());
    Ok(())
}

#[laravel::test]
async fn after_a_restore_another_machine_on_loopback_gets_no_command(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let pin = host_key();
    let local = tempfile::tempdir_in(".")?;
    std::fs::write(local.path().join("host.pub"), &pin)?;
    app.swap(app::services::local_server::LocalServer::in_directory(
        local.path().to_owned(),
    ));
    let mut server = pinned(&team, &pin).await?;
    update!(server {
        runs_panel: true,
        ip_address: "203.0.113.7".parse::<std::net::IpAddr>()?
    })
    .await?;
    app::actions::after_restore::close_unfinished().await?;
    let restored = Server::find_or_fail(server.id).await?;
    let ssh = FakeSsh::new(&host_key());
    let connection = ssh.remote().connect_for_poll(&restored).await?;
    let error = commands::capture(&*connection.runner, &uptime())
        .await
        .err()
        .or_abort(500)?;
    assert!(commands::never_ran(&error));
    assert!(matches!(
        error.downcast_ref(),
        Some(sokmo_engine::RunnerError::HostKeyMismatch { host }) if host == "127.0.0.1"
    ));
    let stream = connection.runner.follow(&uptime()).await?;
    assert!(matches!(
        stream.wait().await,
        Err(sokmo_engine::RunnerError::HostKeyMismatch { host }) if host == "127.0.0.1"
    ));
    assert_eq!(ssh.modes(), ["yes", "yes"]);
    assert_eq!(Server::find_or_fail(server.id).await?.host_key, Some(pin));
    Ok(())
}

#[laravel::test]
async fn a_changed_key_on_loopback_is_attributed_to_the_database_server(_app: Application) -> laravel::Result<()> {
    use app::models::{ServerRole, Site};

    let (_, team) = support::owner().await?;
    let mut web = pinned(&team, &host_key()).await?;
    update!(web {
        ip_address: "203.0.113.6".parse::<std::net::IpAddr>()?
    })
    .await?;
    let mut database = pinned(&team, &host_key()).await?;
    update!(database {
        name: "data-1",
        role: ServerRole::Database,
        runs_panel: true,
        ip_address: "203.0.113.7".parse::<std::net::IpAddr>()?
    })
    .await?;
    let mut site = Site::factory().recycle(&team).recycle(&web).create().await?;
    let name = site.database_name();
    update!(site {
        database: "server",
        database_server_id: database.id,
        database_network: "public",
        environment: format!("DATABASE_URL=postgres://{name}:example@203.0.113.7:5432/{name}\n")
    })
    .await?;
    let ssh = FakeSsh::new(&host_key());
    let remote = ssh.remote();
    let connection = remote.connect(&web).await?;
    let error = app::actions::databases::refresh_public(&remote, &mut web, &connection, &mut site)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("Could not connect to data-1. SECURITY: the SSH host key of 127.0.0.1"),
        "{error}"
    );
    Ok(())
}

#[laravel::test]
async fn the_key_of_the_panel_machine_is_not_trusted_for_another_server(app: Application) -> laravel::Result<()> {
    let (_, owners) = support::owner().await?;
    let (stranger, team) = support::owner().await?;
    let key = host_key();
    let ssh = FakeSsh::new(&key);
    app.swap_as(Arc::new(ssh.remote()) as Arc<dyn Remote>);
    let mut panel = pinned(&owners, &key).await?;
    update!(panel {
        host_key_fingerprint: ssh_keys::fingerprint(&key)
    })
    .await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server {
        host_key: None::<String>
    })
    .await?;
    for (runs_panel, trusted) in [(true, false), (false, true)] {
        update!(panel { runs_panel }).await?;
        let answer = app
            .post(format!("/servers/{}/host-key", server.public_id))
            .acting_as(&stranger)
            .json(json!({ "fingerprint": ssh_keys::fingerprint(&key) }))
            .await;
        if !trusted {
            answer.assert_invalid_messages(&[(
                "fingerprint",
                "This machine runs the Sokmo panel. Enter the address of another server.",
            )]);
        }
        assert_eq!(Server::find_or_fail(server.id).await?.host_key.is_some(), trusted);
    }
    Ok(())
}

#[laravel::test]
async fn a_move_holds_both_servers_host_keys(app: Application) -> laravel::Result<()> {
    use app::models::{MoveState, Site, SiteMove};

    let (owner, team) = support::owner().await?;
    let key = host_key();
    let from = pinned(&team, &key).await?;
    let to = server_with_key(&team).await?;
    let site = Site::factory().recycle(&team).recycle(&from).create().await?;
    laravel::model::create!(SiteMove {
        team_id: team.id,
        site_id: site.id,
        from_server_id: from.id,
        to_server_id: to.id,
        user_id: owner.id,
        state: MoveState::Open,
        started_at: laravel::now(),
    })
    .await?;
    let other = host_key();
    let ssh = FakeSsh::new(&other);
    app.swap_as(Arc::new(ssh.remote()) as Arc<dyn Remote>);
    app.post(format!("/servers/{}/host-key", to.public_id))
        .acting_as(&owner)
        .json(json!({"fingerprint":ssh_keys::fingerprint(&other)}))
        .await
        .assert_invalid_messages(&[("fingerprint", "is moving to")]);
    app.delete(format!("/servers/{}/host-key", from.public_id))
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("server", "is moving to")]);
    assert!(Server::find_or_fail(to.id).await?.host_key.is_none());
    assert_eq!(Server::find_or_fail(from.id).await?.host_key, Some(key));
    Ok(())
}
