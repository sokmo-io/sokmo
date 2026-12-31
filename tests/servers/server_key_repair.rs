//! A server that no longer accepts Sokmo's key: who gets the command that puts it back, and when.

use crate::support;

use app::models::{Server, Team, TeamRole};
use app::services::ssh_keys;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const REFUSED: &str = "sokmo@203.0.113.10: Permission denied (publickey).";

/// A server that Sokmo cannot sign in to because of `error`, and the line of its key.
async fn silent(team: &Team, error: &str) -> laravel::Result<(Server, String)> {
    let mut server = Server::factory().recycle(team).create().await?;
    let keys = ssh_keys::generate("sokmo@web-1")?;
    update!(server {
        ssh_user: "sokmo",
        host_key: "ssh-ed25519 AAAAexample",
        ssh_public_key: None::<String>,
        ssh_private_key: None::<String>,
        agent_private_key: &keys.private_key,
        agent_version: "0.22.0",
        metrics_failures: 2,
        metrics_failed_at: Some(laravel::now().timestamp()),
        metrics_error: error,
    })
    .await?;
    Ok((server, keys.public_key))
}

#[laravel::test]
async fn only_managers_get_the_command_that_puts_the_key_back(app: Application) -> laravel::Result<()> {
    for role in [TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let (user, team) = support::member(role).await?;
        let (server, key) = silent(&team, REFUSED).await?;
        for tab in ["", "/access"] {
            let page = app
                .get(format!("/servers/{}{tab}", server.public_id))
                .acting_as(&user)
                .await;
            assert!(!page.text().contains("PRIVATE KEY"));
            let shown = role.can_manage() && tab == "/access";
            // The page writes "/" with a backslash before it.
            assert_eq!(page.text().contains(&key.replace('/', "\\/")), shown, "{role:?} {tab}");
            let props = page.assert_inertia();
            props.equals("server.key_refused", true);
            if shown {
                props.equals("server.key_repair", ssh_keys::repair_command(&key));
            } else {
                props.missing("server.key_repair");
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn another_failure_and_a_server_that_is_back_show_no_command(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut server, _) = silent(&team, REFUSED).await?;
    let path = format!("/servers/{}/access", server.public_id);
    for error in [
        "root@203.0.113.10: Permission denied (publickey).",
        "ssh: connect to host 203.0.113.10 port 22: Connection timed out",
        "ssh: connect to host 203.0.113.10 port 22: Connection refused",
        "SECURITY: the SSH host key of 203.0.113.10 is not the one that Sokmo trusts.",
    ] {
        update!(server { metrics_error: error }).await?;
        app.get(&path)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .missing("server.key_refused")
            .missing("server.key_repair");
    }
    update!(server {
        metrics_error: None::<String>,
        metrics_failures: 0,
        metrics_failed_at: None::<Timestamp>,
    })
    .await?;
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("server.key_refused")
        .missing("server.key_repair");
    Ok(())
}

/// The key that the setup used for root is another one, and its repair is not this command.
#[laravel::test]
async fn a_server_that_sokmo_uses_as_root_shows_no_command(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut server, _) = silent(&team, REFUSED).await?;
    update!(server { ssh_user: "root" }).await?;
    app.get(format!("/servers/{}/access", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .missing("server.key_refused")
        .missing("server.key_repair");
    Ok(())
}
