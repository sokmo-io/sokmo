//! Which addresses a server can have, and that the panel connects to no others.

use std::net::IpAddr;
use std::sync::Arc;

use crate::support;

use app::models::{Server, ServerStatus};
use app::services::remote::{Remote, SshRemote};
use app::services::ssh_keys;
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::FakeHealthChecker;

fn without_private_servers() -> Application {
    app::testing::configure()
        .with_env("SOKMO_PRIVATE_SERVERS", "false")
        .create()
}

async fn added(app: &Application, user: &app::models::User, address: &str) -> laravel::testing::TestResponse {
    app.post("/servers")
        .acting_as(user)
        .json(json!({"name": "sg-1", "ip_address": address, "provider": "digitalocean"}))
        .await
}

#[laravel::test]
async fn a_server_has_an_address_of_its_own(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    for address in [
        "0.0.0.0",
        "169.254.169.254",
        "fe80::1",
        "fd00:ec2::254",
        "224.0.0.1",
        "::ffff:169.254.0.9",
    ] {
        added(&app, &user, address).await.assert_invalid(&["ip_address"]);
    }
    for address in ["10.0.0.5", "192.168.1.9", "fd12:3456::1", "203.0.113.7", "2001:db8::7"] {
        added(&app, &user, address).await.assert_redirect();
    }
    assert_eq!(Server::query().count().await?, 5);
    Ok(())
}

#[laravel::test(app = without_private_servers)]
async fn a_panel_can_refuse_private_networks(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    for address in ["10.0.0.5", "100.64.0.8", "fd12:3456::1"] {
        added(&app, &user, address).await.assert_invalid(&["ip_address"]);
    }
    added(&app, &user, "203.0.113.7").await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn another_address_is_another_machine_with_another_key(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut server = Server::factory()
        .recycle(&team)
        .create()
        .status(ServerStatus::Waiting)
        .await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example",
        host_key_trusted_at: laravel::now().timestamp(),
    })
    .await?;
    let saved = async |name: &str, address: &str, port: i32| {
        app.put(format!("/servers/{}", server.public_id))
            .acting_as(&user)
            .json(json!({"name": name, "ip_address": address, "ssh_port": port}))
            .await
    };
    let own = server.ip_address.to_string();
    saved("sg-2", &own, server.ssh_port).await.assert_redirect();
    assert!(Server::find_or_fail(server.id).await?.host_key.is_some());

    saved("sg-2", "169.254.169.254", 22)
        .await
        .assert_invalid(&["ip_address"]);
    saved("sg-2", &own, 2200).await.assert_redirect();
    let now = Server::find_or_fail(server.id).await?;
    assert_eq!(
        (now.host_key, now.host_key_fingerprint, now.host_key_trusted_at),
        (None, None, None)
    );

    // One from before this rule can still get another name.
    update!(Server::query().filter(Server::id.eq(server.id)) { ip_address: "169.254.7.7".parse::<IpAddr>()? }).await?;
    saved("sg-3", "169.254.7.7", 2200).await.assert_redirect();
    app.post(format!("/servers/{}/host-key", server.public_id))
        .acting_as(&user)
        .json(json!({"fingerprint": format!("SHA256:{}", "a".repeat(43))}))
        .await
        .assert_invalid(&["fingerprint"]);
    Ok(())
}

#[laravel::test(app = without_private_servers)]
async fn a_server_that_is_set_up_keeps_its_address(_app: Application) -> laravel::Result<()> {
    let mut server = Server::factory().create().await?;
    let keys = ssh_keys::generate("sokmo@test")?;
    update!(server {
        host_key: keys.public_key.as_str(),
        ssh_user: "root",
        ssh_private_key: keys.private_key.as_str(),
    })
    .await?;
    let remote = SshRemote::new("ssh", Arc::new(FakeHealthChecker::always(200)));
    for (address, status, connects) in [
        ("10.0.0.5", ServerStatus::Ready, true),
        ("169.254.7.7", ServerStatus::Ready, true),
        ("169.254.169.254", ServerStatus::Ready, false),
        ("fd00:ec2::254", ServerStatus::Ready, false),
        ("10.0.0.5", ServerStatus::Waiting, false),
        ("169.254.7.7", ServerStatus::Failed, false),
        ("203.0.113.7", ServerStatus::Waiting, true),
    ] {
        update!(server {
            ip_address: address.parse::<IpAddr>()?,
            status
        })
        .await?;
        // This only prepares the connection. Nothing is sent.
        let connection = remote.connect(&server).await;
        assert_eq!(
            connection.is_ok(),
            connects,
            "{address} {status:?} {:?}",
            connection.err()
        );
    }
    Ok(())
}
