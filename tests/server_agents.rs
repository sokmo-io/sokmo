mod support;

use app::jobs::{SetUpSite, SwitchServerAgent};
use app::models::{Server, SetupStatus, Site, TeamRole};
use app::services::remote::Remote;
use app::services::ssh_keys;
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

#[laravel::test]
async fn only_managers_can_queue_the_switch(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let url = format!("/servers/{}/agent", server.public_id);
    app.post(url.clone()).await.assert_redirect();
    let (other, _) = support::owner().await?;
    app.post(url.clone()).acting_as(&other).await.assert_not_found();
    let (deployer, other_team) = support::member(TeamRole::Deployer).await?;
    let other_server = Server::factory().recycle(&other_team).create().await?;
    app.post(format!("/servers/{}/agent", other_server.public_id))
        .acting_as(&deployer)
        .await
        .assert_forbidden();
    app.post(url)
        .acting_as(&admin)
        .await
        .assert_redirect_to(format!("/servers/{}", server.public_id));
    queue.assert_pushed_where::<SwitchServerAgent>(|job| job.server.id == server.id);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.agent","result":"queued","target":server.name}),
    )
    .await;
    Ok(())
}

async fn existing() -> laravel::Result<(Server, Site)> {
    let mut site = Site::factory().create().await?;
    update!(site {
        port: 8101,
        setup_status: SetupStatus::Ok
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = ssh_keys::generate("old")?;
    update!(server {
        ssh_private_key: &keys.private_key,
        ssh_public_key: &keys.public_key,
        switching_agent: true
    })
    .await?;
    Ok((server, site))
}

#[laravel::test]
async fn switches_only_after_registering_existing_sites(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-helper 0.1.0 protocol 1"),
    );
    let (server, site) = existing().await?;
    app.job(SwitchServerAgent { server: server.clone() })
        .await
        .assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "sokmo-agent");
    assert!(saved.ssh_private_key.is_none());
    assert!(saved.agent_private_key.is_some() && saved.agent_private_key != server.ssh_private_key);
    assert_eq!(
        runner.keys(),
        ["provision.agent", "agent.version", "site.apply", "agent.retire_key"]
    );
    let history = runner.history();
    assert!(history[0].script.contains(&format!("{}:{}", site.id, site.public_id)));
    assert!(!history[0].script.contains(server.ssh_public_key.as_deref().unwrap()));
    assert_eq!(history[1].script, "sudo -n /usr/local/sbin/sokmo-helper version");
    let spec: sokmo_engine::agent::SiteSpec = serde_json::from_slice(history[2].stdin.as_ref().unwrap())?;
    assert_eq!(spec.owner, site.public_id.to_string());
    Ok(())
}

#[laravel::test]
async fn an_import_failure_keeps_root_and_reports_the_reason(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-helper 0.1.0 protocol 1"),
    );
    runner.on_key("site.apply", FakeResponse::exit(1).stderr("Unmanaged unit"));
    let (server, _) = existing().await?;
    app.job(SwitchServerAgent { server: server.clone() })
        .await
        .assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "root");
    assert_eq!(saved.ssh_private_key, server.ssh_private_key);
    assert!(!saved.switching_agent);
    assert!(saved.agent_error.unwrap().contains("Unmanaged unit"));
    assert!(!runner.keys().contains(&"agent.retire_key".into()));
    Ok(())
}

#[laravel::test]
async fn agent_setup_registers_before_creating_the_database(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (mut server, site) = existing().await?;
    update!(server {
        ssh_user: "sokmo-agent",
        switching_agent: false
    })
    .await?;
    app.job(SetUpSite { site: site.clone() }).await.assert_succeeded();
    assert_eq!(
        runner.keys(),
        [
            "site.apply",
            "site.database",
            "site.directories",
            "site.app_key",
            "site.env"
        ]
    );
    let history = runner.history();
    assert!(
        history[1]
            .script
            .ends_with(&format!("sokmo-helper db create {}", site.id))
    );
    for command in &history[2..] {
        assert!(
            command
                .script
                .contains(&format!("sudo -n -u site_{} /usr/bin/dash -c ", site.id))
        );
    }
    Ok(())
}

#[laravel::test]
async fn failed_key_read_stops_an_agent_environment_write(_app: Application) -> laravel::Result<()> {
    let fake = support::FakeRemote::new();
    let runner = fake.runner.clone();
    runner.on_key("site.app_key", FakeResponse::exit(2).stderr("unreadable"));
    let (mut server, mut site) = existing().await?;
    update!(server {
        ssh_user: "sokmo-agent",
        switching_agent: false
    })
    .await?;
    let connection = fake.connect(&server).await?;
    assert!(app::actions::environments::push(&connection, &mut site).await.is_err());
    assert_eq!(runner.keys(), ["site.app_key"]);
    Ok(())
}
