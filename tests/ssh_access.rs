mod support;

use app::models::{Server, Site, SiteSshKey, SshKey, TeamRole};
use app::services::ssh_keys;
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::FakeRunner;

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv dev@laptop";

/// A site in `team` whose server runs through the Sokmo agent.
async fn agent_site(team: &app::models::Team) -> laravel::Result<Site> {
    let site = Site::factory().recycle(team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = ssh_keys::generate("sokmo-agent@test")?;
    update!(server {
        ssh_user: "sokmo-agent",
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_private_key: &keys.private_key,
    })
    .await?;
    Ok(site)
}

fn sent_keys(runner: &FakeRunner) -> Vec<String> {
    let command = runner
        .history()
        .into_iter()
        .rev()
        .find(|command| command.key == "site.keys")
        .expect("a site.keys command");
    let body: serde_json::Value = serde_json::from_slice(&command.stdin.unwrap()).unwrap();
    body["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap().to_owned())
        .collect()
}

#[laravel::test]
async fn a_pasted_key_is_stored_as_one_line_with_its_fingerprint(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.post("/settings/ssh-keys")
        .acting_as(&user)
        .json(serde_json::json!({ "name": "MacBook", "public_key": format!("  {KEY}\n") }))
        .await
        .assert_redirect_to("/settings/ssh-keys");
    let key = SshKey::first_where(SshKey::user_id.eq(user.id)).await?.or_abort(404)?;
    assert_eq!(key.public_key, KEY);
    assert!(key.fingerprint.starts_with("SHA256:"));

    for bad in [format!("command=\"sh\" {KEY}"), "not a key".to_owned()] {
        app.post("/settings/ssh-keys")
            .acting_as(&user)
            .json(serde_json::json!({ "name": "Bad", "public_key": bad }))
            .await
            .assert_invalid(&["public_key"]);
    }
    // The same key twice is refused too.
    app.post("/settings/ssh-keys")
        .acting_as(&user)
        .json(serde_json::json!({ "name": "Again", "public_key": KEY }))
        .await
        .assert_invalid(&["public_key"]);

    Ok(())
}

#[laravel::test]
async fn granting_and_revoking_write_the_sites_keys_through_the_helper(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;

    app.post(format!("/sites/{}/ssh-keys", site.public_id))
        .acting_as(&owner)
        .json(serde_json::json!({ "ssh_key": key.public_id.to_string() }))
        .await
        .assert_redirect();
    assert!(
        SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.eq(key.id))
            .exists()
            .await?
    );
    let command = runner.history().into_iter().find(|c| c.key == "site.keys").unwrap();
    assert_eq!(
        command.script,
        format!("sudo -n /usr/sbin/sokmo-helper site keys {}", site.id)
    );
    assert_eq!(sent_keys(&runner), vec![KEY.to_owned()]);

    app.delete(format!("/sites/{}/ssh-keys/{}", site.public_id, key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(sent_keys(&runner), Vec::<String>::new());
    app.assert_database_has(
        "audit_logs",
        serde_json::json!({ "action": "ssh_access.revoke", "result": "succeeded" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn deleting_a_key_takes_it_off_every_site(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;
    laravel::model::create!(SiteSshKey {
        site_id: site.id,
        ssh_key_id: key.id,
        granted_by_id: Some(owner.id),
    })
    .await?;

    app.delete(format!("/settings/ssh-keys/{}", key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect_to("/settings/ssh-keys");
    assert!(SshKey::find(key.id).await?.is_none());
    assert_eq!(sent_keys(&runner), Vec::<String>::new());

    Ok(())
}

#[laravel::test]
async fn only_managers_grant_and_only_team_keys_or_agent_servers(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (deployer, team) = support::member(TeamRole::Deployer).await?;
    let site = agent_site(&team).await?;
    let mine = laravel::model::create!(SshKey {
        user_id: deployer.id,
        name: "Mine",
        public_key: KEY,
        fingerprint: "SHA256:mine",
    })
    .await?;
    app.post(format!("/sites/{}/ssh-keys", site.public_id))
        .acting_as(&deployer)
        .json(serde_json::json!({ "ssh_key": mine.public_id.to_string() }))
        .await
        .assert_forbidden();

    // An owner cannot grant a stranger's key.
    let (owner, owner_team) = support::owner().await?;
    let owners_site = agent_site(&owner_team).await?;
    app.post(format!("/sites/{}/ssh-keys", owners_site.public_id))
        .acting_as(&owner)
        .json(serde_json::json!({ "ssh_key": mine.public_id.to_string() }))
        .await
        .assert_invalid(&["ssh_key"]);

    // A server still on root cannot take developer keys.
    let root_site = Site::factory().recycle(&owner_team).create().await?;
    let own = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "Own",
        public_key: KEY,
        fingerprint: "SHA256:own",
    })
    .await?;
    app.post(format!("/sites/{}/ssh-keys", root_site.public_id))
        .acting_as(&owner)
        .json(serde_json::json!({ "ssh_key": own.public_id.to_string() }))
        .await
        .assert_invalid(&["ssh_key"]);
    assert!(
        !SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(root_site.id))
            .exists()
            .await?
    );
    assert!(runner.history().iter().all(|command| command.key != "site.keys"));

    Ok(())
}
