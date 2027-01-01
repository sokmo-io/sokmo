use crate::support::{FakeRemote, SignsIn as _, owner};
use app::actions::backup_coverage::OldServer;
use app::actions::deployments::{Actor, SiteBusy, deploy};
use app::actions::{after_restore, metrics, recovery};
use app::jobs::{CollectServerMetrics, ProvisionServer, SetUpSite, SwitchServerAgent};
use app::models::{AgentPhase, Server, SetupStatus, Site, Trigger};
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::{db, queue};
use sokmo_engine::FakeResponse;

#[test]
fn newer_name_for_an_agent_phase() {
    let phase: AgentPhase = serde_json::from_value(json!("checking")).unwrap();
    assert_eq!(json!(phase), "unknown");
}

#[test]
fn only_an_unknown_phase_is_sent_to_the_page() {
    let mut server = OldServer {
        id: laravel::str::uuid7(),
        name: "web".into(),
        switching: true,
        agent_phase: None,
    };
    for phase in [
        None,
        Some(AgentPhase::KeyStored),
        Some(AgentPhase::Bootstrapped),
        Some(AgentPhase::Verified),
    ] {
        server.agent_phase = phase;
        assert!(json!(server).get("agent_phase").is_none());
    }
    server.agent_phase = Some(AgentPhase::Unknown);
    assert_eq!(json!(server)["agent_phase"], "unknown");
}

async fn unknown_phase(id: i64) -> laravel::Result<()> {
    // A newer migration allows the new phase.
    db::query!("ALTER TABLE servers DROP CONSTRAINT servers_agent_phase_check")
        .statement()
        .await?;
    db::query!("UPDATE servers SET host_key = 'pinned', agent_phase = 'checking' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn an_expired_first_setup_can_be_removed_but_not_retried(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = owner().await?;
    let mut server = Server::factory().provisioning(1).recycle(&team).create().await?;
    update!(server {
        provision_started_at: laravel::now(),
        maintenance_claimed: true,
        agent_private_key: app::services::ssh_keys::generate("agent")?.private_key,
    })
    .await?;
    unknown_phase(server.id.cast_signed()).await?;
    app.travel((recovery::PROVISION_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.provisions, 1);
    app.assert_database_has(
        "servers",
        json!({"id":server.id,"status":"failed","agent_phase":"checking","maintenance_claimed":false}),
    )
    .await;
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_private_key, server.ssh_private_key);
    assert_eq!(saved.agent_private_key, server.agent_private_key);
    let url = format!("/servers/{}", server.public_id);
    app.post(format!("{url}/provision"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[(
            "server",
            "The agent switch is at an unknown step. Update Sokmo to continue.",
        )]);
    queue.assert_not_pushed::<ProvisionServer>();
    app.delete(url)
        .signed_in_as(&user)
        .json(json!({"confirmation": server.name}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&server).await;
    Ok(())
}

#[laravel::test]
async fn maintenance_and_database_starts_wait_only_until_an_unknown_switch_expires(
    app: Application,
) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        agent_version: "0.15.0",
        switching_agent: true,
        agent_switch_started_at: laravel::now(),
    })
    .await?;
    unknown_phase(server.id.cast_signed()).await?;
    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "database.start",
        FakeResponse::ok().stdout(r#"{"answers":true,"starting":false,"log":[]}"#),
    );
    let url = format!("/servers/{}", server.public_id);
    let start = || {
        app.post(format!("{url}/databases/postgresql/start"))
            .acting_as(&user)
            .json(json!({}))
    };
    let enable = || {
        app.post(format!("{url}/maintenance"))
            .acting_as(&user)
            .json(json!({"operation":"enable_reboots"}))
    };
    start().await.assert_invalid(&["program"]);
    enable().await.assert_invalid(&["operation"]);
    assert!(runner.keys().is_empty());
    app.travel((recovery::PROVISION_LOST_AFTER_MINUTES + 1).minutes());
    start().await.assert_redirect();
    enable().await.assert_redirect_to(format!("{url}/updates"));
    assert_eq!(runner.keys(), ["database.start", "agent.reboot_window"]);

    update!(server {
        switching_agent: false,
        agent_phase: Some(AgentPhase::Verified),
    })
    .await?;
    start().await.assert_invalid(&["program"]);
    enable().await.assert_invalid(&["operation"]);
    Ok(())
}

#[laravel::test]
async fn the_switch_stays_as_it_was_and_checks_go_on(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let (site, releases) = crate::support::site_with_releases(&team, 2).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let other = Server::factory().recycle(&team).create().await?;
    let id = server.id.cast_signed();
    unknown_phase(id).await?;
    let queue = queue::fake();
    let url = format!("/servers/{}", server.public_id);
    app.get("/servers").acting_as(&user).await.assert_ok();
    app.get(format!("{url}/access"))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.agent_phase", "unknown");
    app.post(format!("{url}/agent"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["server"]);
    queue.assert_not_pushed::<SwitchServerAgent>();
    metrics::collect_all().await?;
    for host in [&server, &other] {
        queue.assert_pushed_where::<CollectServerMetrics>(|job| job.server.id == host.id);
    }
    let runner = FakeRemote::new().install(&app);
    db::query!("UPDATE servers SET switching_agent = true, agent_switch_started_at = updated_at WHERE id = {id}")
        .update()
        .await?;
    app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
    let start = deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await;
    assert!(start.is_err_and(|error| error.is::<SiteBusy>()));
    app.travel((recovery::PROVISION_LOST_AFTER_MINUTES + 1).minutes());
    recovery::recover_lost_runs().await?;
    app.assert_database_has(
        "servers",
        json!({"id":id,"agent_phase":"checking","switching_agent":true}),
    )
    .await;
    deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    after_restore::close_unfinished().await?;
    app.assert_database_has(
        "servers",
        json!({"id":id,"agent_phase":"checking","switching_agent":false}),
    )
    .await;
    db::query!("UPDATE servers SET status = 'provisioning' WHERE id = {id}")
        .update()
        .await?;
    app.job(ProvisionServer::new(server)).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    app.assert_database_has(
        "servers",
        json!({"id":id,"agent_phase":"checking","maintenance_claimed":false}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn an_expired_unknown_switch_allows_setup_and_removal_even_with_a_claim(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = owner().await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .setup_status(SetupStatus::Pending)
        .await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let id = server.id.cast_signed();
    unknown_phase(id).await?;
    let started = laravel::now().timestamp();
    db::query!("UPDATE servers SET switching_agent = true, agent_switch_started_at = {started}, maintenance_claimed = true WHERE id = {id}")
        .update()
        .await?;
    let runner = FakeRemote::new().install(&app);
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty());

    app.travel((recovery::PROVISION_LOST_AFTER_MINUTES + 1).minutes());
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Ok);
    app.assert_database_has(
        "servers",
        json!({"id":id,"agent_phase":"checking","switching_agent":true,"maintenance_claimed":true}),
    )
    .await;

    db::query!("UPDATE servers SET metrics_failures = 3, metrics_failed_at = {started} WHERE id = {id}")
        .update()
        .await?;
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation": site.name, "forget": true}))
        .await
        .assert_redirect_to("/sites");
    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation": server.name}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&server).await;
    Ok(())
}
