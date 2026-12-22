//! Which events reach which channels: deploys, provisioning, site incidents and low disk.

mod support;

use std::sync::Arc;

use app::actions;
use app::actions::deployments::Actor;
use app::actions::health;
use app::jobs::{FetchFavicon, ProvisionServer, RunDeployment};
use app::models::{Deployment, DeploymentStatus, Release, Server, Site, Team, TeamRole, Trigger, User};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, DeliveryStatus, EventType, Severity};
use app::services::github::GitHub;
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::{FakeHealth, FakeHealthChecker, FakeResponse};
use sokmo_github::FakeHttpClient;

fn hook_url(name: &str) -> String {
    format!("https://hooks.slack.com/services/T0/B0/{name}")
}

async fn slack_channel(team: &Team, name: &str, events: Vec<EventType>) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack { url: hook_url(name) };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name,
        target: "hooks.slack.com/…",
        secrets,
        events,
    })
    .await
}

/// Slack answers `ok` on every hook; anything else gets a recorded `500`.
fn slack_fake() -> HttpFake {
    client::fake()
        .with("https://hooks.slack.com/services/T0/B0/*", "ok")
        .with("*", 500)
}

async fn deliveries(channel: &Channel) -> laravel::Result<Vec<Delivery>> {
    Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .order_by(Delivery::id)
        .get()
        .await
}

/// A deploy of a new release, built by a GitHub run, waiting for its job.
async fn queued_deploy(
    app: &Application,
    trigger: Trigger,
) -> laravel::Result<(User, Team, Site, Vec<Release>, Deployment)> {
    let _queue = queue::fake();
    let (user, team) = support::member(TeamRole::Owner).await?;
    support::github_app(&team).await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        current_release: &releases[0]
    })
    .await?;
    support::built_by_run(&mut releases[1], 555).await?;

    let http = Arc::new(FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &releases[1].sha);
    app.swap(GitHub::fake(Arc::clone(&http)));

    let actor = match trigger {
        Trigger::Mcp => Actor::Agent("claude-code"),
        Trigger::Push => Actor::GitHub,
        Trigger::Manual => Actor::User(&user),
    };
    let deployment = actions::deployments::deploy(&site, &releases[1], trigger, actor).await?;

    Ok((user, team, site, releases, deployment))
}

fn switch_from(runner: &sokmo_engine::FakeRunner, previous: &str) {
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok()
            .stdout(format!("sokmo:previous={previous}"))
            .stdout("sokmo:switched"),
    );
}

#[laravel::test]
async fn a_passing_deploy_reaches_only_its_subscribers(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team, site, releases, deployment) = queued_deploy(&app, Trigger::Manual).await?;
    switch_from(&runner, &releases[0].sha);
    let wants_success = slack_channel(&team, "success", vec![EventType::DeploySucceeded]).await?;
    let wants_failure = slack_channel(&team, "failure", vec![EventType::DeployFailed]).await?;
    let (_, other_team) = support::owner().await?;
    let elsewhere = slack_channel(&other_team, "elsewhere", vec![EventType::DeploySucceeded]).await?;
    let http = slack_fake();

    let queue = queue::fake().only::<FetchFavicon>();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let sent = deliveries(&wants_success).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::DeploySucceeded);
    assert_eq!(sent[0].status, DeliveryStatus::Sent);
    assert_eq!(
        sent[0].title,
        format!("Deployed {} to {}", releases[1].short_sha(), site.name)
    );
    assert_eq!(sent[0].message.severity, Severity::Success);
    assert!(
        sent[0]
            .message
            .text
            .contains(&format!("Started by {} in the panel", user.name))
    );
    let panel = laravel::config().app.url.trim_end_matches('/').to_owned();
    assert_eq!(
        sent[0].message.url,
        Some(format!("{panel}/deployments/{}", deployment.public_id))
    );
    assert!(deliveries(&wants_failure).await?.is_empty());
    assert!(deliveries(&elsewhere).await?.is_empty());
    http.assert_sent_count(1);
    http.assert_sent(|request| request.url() == hook_url("success"));

    queue.assert_pushed_times::<FetchFavicon>(1);
    Ok(())
}

#[laravel::test]
async fn an_agent_deploy_reaches_agent_subscribers_once(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, team, _, releases, deployment) = queued_deploy(&app, Trigger::Mcp).await?;
    switch_from(&runner, &releases[0].sha);
    let agents_only = slack_channel(&team, "agents", vec![EventType::AgentDeploy]).await?;
    let both = slack_channel(&team, "both", vec![EventType::DeploySucceeded, EventType::AgentDeploy]).await?;
    let http = slack_fake();

    let queue = queue::fake().only::<FetchFavicon>();
    app.job(RunDeployment { deployment }).await.assert_succeeded();

    let to_agents = deliveries(&agents_only).await?;
    assert_eq!(to_agents.len(), 1);
    assert_eq!(to_agents[0].event, EventType::DeploySucceeded);
    assert!(
        to_agents[0]
            .message
            .text
            .contains("Started by the agent claude-code through MCP")
    );
    assert_eq!(deliveries(&both).await?.len(), 1);
    http.assert_sent_count(2);

    queue.assert_pushed_times::<FetchFavicon>(1);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_rolled_back_deploy_says_so(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let (_, team, site, releases, deployment) = queued_deploy(&app, Trigger::Push).await?;
    switch_from(&runner, &releases[0].sha);
    let channel = slack_channel(&team, "rollbacks", vec![EventType::DeployRolledBack]).await?;
    let _http = slack_fake();

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::RolledBack
    );
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::DeployRolledBack);
    assert_eq!(sent[0].title, format!("Rolled back {}", site.name));
    // The previous release answers 500 too, so the site is down: the message says so.
    assert_eq!(sent[0].message.severity, Severity::Danger);
    assert!(
        sent[0]
            .message
            .text
            .contains("Rolled back, but the previous release is failing too: the server may be the problem"),
        "{}",
        sent[0].message.text
    );
    assert!(sent[0].message.text.contains("Started by a push from GitHub"));

    Ok(())
}

#[laravel::test]
async fn a_failed_deploy_never_quotes_the_sites_secrets(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new()
        .refusing(&format!(
            "ssh: could not connect with {} DATABASE_URL={}",
            support::SECRET,
            support::DATABASE_URL
        ))
        .install(&app);
    let (_, team, mut site, _, deployment) = queued_deploy(&app, Trigger::Manual).await?;
    support::seed_secrets(&mut site).await?;
    let channel = slack_channel(&team, "failures", vec![EventType::DeployFailed]).await?;
    let http = slack_fake();

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::Failed
    );
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::DeployFailed);
    assert!(sent[0].message.text.contains("[redacted]"), "{}", sent[0].message.text);
    support::assert_no_secrets(&json!(sent[0].message));
    let steps = deployment.steps().get().await?;
    assert!(steps.iter().any(|step| step.output.contains("[redacted]")));
    support::assert_no_secrets(&json!(steps));
    let logs = app::models::AuditLog::query().get().await?;
    let failure = logs
        .iter()
        .find(|entry| entry.action == "deploy" && entry.result == "failed")
        .unwrap();
    assert!(
        failure.meta.as_ref().unwrap()["reason"]
            .as_str()
            .unwrap()
            .contains("[redacted]")
    );
    support::assert_no_secrets(&json!(logs));
    for request in http.sent() {
        support::assert_no_secrets(&serde_json::from_slice(request.body())?);
    }
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn a_broken_channel_never_holds_up_a_deploy(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, team, site, releases, deployment) = queued_deploy(&app, Trigger::Manual).await?;
    switch_from(&runner, &releases[0].sha);
    let channel = slack_channel(&team, "broken", vec![EventType::DeploySucceeded]).await?;
    let _http = client::fake()
        .with(hook_url("broken").as_str(), client::failed_connection())
        .with("*", 500);

    let queue = queue::fake().only::<FetchFavicon>();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::Succeeded
    );
    assert_eq!(
        Site::find_or_fail(site.id).await?.current_release_id,
        Some(releases[1].id)
    );
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].status, DeliveryStatus::Retrying);

    queue.assert_pushed_times::<FetchFavicon>(1);
    Ok(())
}

async fn new_server(team: &Team) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).provisioning(0).create().await?;
    update!(server {
        console_access: true,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;

    Ok(server)
}

#[laravel::test]
async fn provisioning_reports_ready_and_failed_servers(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, team) = support::owner().await?;
    let channel = slack_channel(
        &team,
        "servers",
        vec![EventType::ProvisionSucceeded, EventType::ProvisionFailed],
    )
    .await?;
    let _http = slack_fake();

    // Provisioning ends by switching to the agent, which checks the helper's protocol.
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    let ready = new_server(&team).await?;
    app.job(ProvisionServer::new(ready.clone())).await.assert_succeeded();

    runner.on_key(
        "provision.postgresql",
        FakeResponse::exit(3).stderr("[err] the PGDG key fingerprint did not match"),
    );
    let broken = new_server(&team).await?;
    app.job(ProvisionServer::new(broken.clone())).await.assert_succeeded();

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].event, EventType::ProvisionSucceeded);
    assert_eq!(sent[0].title, format!("{} is ready", ready.name));
    assert_eq!(sent[1].event, EventType::ProvisionFailed);
    assert_eq!(sent[1].title, format!("Provisioning {} failed", broken.name));
    assert!(sent[1].message.text.starts_with("Step 5 ("), "{}", sent[1].message.text);
    assert!(sent[1].message.text.contains("PGDG key fingerprint"));

    Ok(())
}

#[laravel::test]
async fn a_site_incident_sends_one_alert_and_one_recovery(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let channel = slack_channel(&team, "pager", vec![EventType::SiteDown, EventType::SiteRecovered]).await?;
    let quiet = slack_channel(&team, "deploys", vec![EventType::DeployFailed]).await?;
    let http = slack_fake();
    let checker = FakeHealthChecker::new([
        FakeHealth::Status(503),
        FakeHealth::Error("connection refused".into()),
        FakeHealth::Status(200),
        FakeHealth::Status(503),
        FakeHealth::Status(503),
        FakeHealth::Error("connection refused".into()),
        FakeHealth::Status(502),
        FakeHealth::Status(200),
        FakeHealth::Status(200),
        FakeHealth::Status(503),
    ]);

    // Two failures then a 200: not an incident yet.
    for _ in 0..3 {
        health::check_all(&checker).await?;
    }
    assert!(deliveries(&channel).await?.is_empty());

    // Three in a row: one alert, and a fourth failure doesn't repeat it.
    for _ in 0..3 {
        health::check_all(&checker).await?;
    }
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::SiteDown);
    assert_eq!(sent[0].title, format!("{} is down", site.name));
    assert_eq!(sent[0].message.facts[0].value, site.domain);
    assert!(
        sent[0]
            .message
            .text
            .contains("failed 3 checks in a row; the last one got no answer at all")
    );
    health::check_all(&checker).await?;
    assert_eq!(deliveries(&channel).await?.len(), 1);

    // Back up: one recovery, and the next 200 and a single new failure stay quiet.
    for _ in 0..3 {
        health::check_all(&checker).await?;
    }
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].event, EventType::SiteRecovered);
    assert_eq!(sent[1].title, format!("{} is back up", site.name));
    assert!(deliveries(&quiet).await?.is_empty());
    http.assert_sent_count(2);

    Ok(())
}

fn alert_on_first_failure() -> Application {
    app::testing::configure()
        .with_env("SOKMO_DOWN_AFTER_CHECKS", "1")
        .create()
}

#[laravel::test(app = alert_on_first_failure)]
async fn the_threshold_comes_from_config(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::site_with_releases(&team, 1).await?;
    let channel = slack_channel(&team, "pager", vec![EventType::SiteDown]).await?;
    let _http = slack_fake();

    health::check_all(&FakeHealthChecker::always(500)).await?;

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0]
            .message
            .text
            .contains("failed 1 checks in a row; the last one got answered 500")
    );
    app.assert_database_count("site_monitors", 1).await;

    Ok(())
}

#[laravel::test]
async fn disk_low_alerts_once_every_six_hours(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let channel = slack_channel(&team, "disk", vec![EventType::DiskLow]).await?;
    let _http = slack_fake();

    assert_eq!(
        app::notifications::server_disk_low(&server, 93, 2_500_000_000).await?,
        1
    );
    assert_eq!(
        app::notifications::server_disk_low(&server, 95, 1_000_000_000).await?,
        0
    );

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, format!("{} is running out of disk", server.name));
    assert!(sent[0].message.text.contains("93% full, with 2.5 GB left"));

    app.travel(7.hours());
    assert_eq!(
        app::notifications::server_disk_low(&server, 95, 1_000_000_000).await?,
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_server_problem_notification_includes_findings_and_next_steps(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, team, site, releases, deployment) = queued_deploy(&app, Trigger::Push).await?;
    switch_from(&runner, &releases[0].sha);
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("agent@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: keys.private_key
    })
    .await?;
    runner.on_key("deploy.restart", FakeResponse::exit(1));
    let report = include_str!("../crates/sokmo-engine/src/diagnosis/healthy.json").replace("true", "false");
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(report));
    let channel = slack_channel(&team, "failures", vec![EventType::DeployFailed]).await?;
    let _http = slack_fake();

    app.job(RunDeployment { deployment }).await.assert_succeeded();

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message.severity, Severity::Warning);
    let text = &sent[0].message.text;
    assert!(text.contains("Not rolled back: the server has a problem"));
    assert!(text.contains("PostgreSQL is not running"));
    assert!(text.contains("Start PostgreSQL"));
    Ok(())
}

#[laravel::test]
async fn recovery_notifies_once_for_each_lost_queued_or_running_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let failures = slack_channel(&team, "failures", vec![EventType::DeployFailed]).await?;
    for running in [false, true] {
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let mut deployment = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
        if running {
            update!(deployment {
                status: DeploymentStatus::Running,
                started_at: laravel::now()
            })
            .await?;
        }
    }
    app.travel(46.minutes());
    assert_eq!(actions::recovery::recover_lost_runs().await?.deployments, 2);
    assert_eq!(actions::recovery::recover_lost_runs().await?.deployments, 0);
    let sent = deliveries(&failures).await?;
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0].message.url, sent[1].message.url);
    assert_eq!(
        sent.iter()
            .filter(|d| d.message.text.contains("live release is unknown"))
            .count(),
        1
    );
    assert!(sent.iter().all(|delivery| delivery.event == EventType::DeployFailed));
    Ok(())
}

#[laravel::test]
async fn a_failed_deploy_and_failed_restore_send_one_failure(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, team, site, releases, deployment) = queued_deploy(&app, Trigger::Manual).await?;
    switch_from(&runner, &releases[0].sha);
    runner.on_key("deploy.restart", FakeResponse::exit(1));
    runner.on_key(
        "deploy.rollback",
        FakeResponse::exit(1).stdout("sokmo:switched").stderr("restart failed"),
    );
    let channel = slack_channel(
        &team,
        "failures",
        vec![
            EventType::DeployFailed,
            EventType::DeployRolledBack,
            EventType::DeploySucceeded,
        ],
    )
    .await?;
    let http = slack_fake();

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.status, app::models::SiteStatus::Down);
    assert!(saved.release_unknown());
    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::Failed
    );
    app.assert_database_has(
        "deployment_steps",
        json!({"deployment_id":deployment.id,"key":"rollback","status":"failed"}),
    )
    .await;
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::DeployFailed);
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn removal_failure_notifies_subscribed_channels_without_ssh_details(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::FakeRemote::new().refusing("private SSH detail").install(&app);
    let (user, team) = support::owner().await?;
    let channel = slack_channel(&team, "ops", vec![EventType::SiteRemovalFailed]).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server { ssh_user: "sokmo" }).await?;
    actions::sites::remove(&user, &site, &site.name, false).await?;
    let queued = Site::find_or_fail(site.id).await?;
    app.job(app::jobs::RemoveSite {
        site_id: site.id,
        removal_id: queued.removal_id.unwrap(),
    })
    .await
    .assert_succeeded();
    queue.assert_pushed_times::<app::notifications::DeliverNotification>(1);
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::SiteRemovalFailed);
    assert!(sent[0].message.text.contains("Could not connect"));
    assert!(!sent[0].message.text.contains("private SSH detail"));
    Ok(())
}

#[laravel::test]
async fn environment_failure_notifies_subscribers_without_ssh_output(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::FakeRemote::new().refusing(support::SECRET).install(&app);
    let (owner, team) = support::owner().await?;
    let channel = slack_channel(&team, "ops", vec![EventType::EnvironmentFailed]).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: app::models::SetupStatus::Ok
    })
    .await?;
    app.post(format!("/sites/{}/environment", site.public_id))
        .acting_as(&owner)
        .json(json!({"key":"API_TOKEN","value":support::SECRET,"restart":true}))
        .await
        .assert_redirect();
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    queue.assert_pushed_times::<app::notifications::DeliverNotification>(1);
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::EnvironmentFailed);
    assert!(sent[0].message.text.contains("Could not connect"));
    support::assert_no_secrets(&json!(sent[0].message));
    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn a_disk_alert_can_be_retried_as_soon_as_the_queue_recovers(_app: Application) -> laravel::Result<()> {
    use app::notifications::{DeliverNotification, server_disk_low};

    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    slack_channel(&team, "disk", vec![EventType::DiskLow]).await?;
    assert!(server_disk_low(&server, 93, 1_000_000_000).await.is_err());

    let queue = queue::fake();
    let (first, second) = tokio::join!(
        server_disk_low(&server, 94, 1_000_000_000),
        server_disk_low(&server, 95, 1_000_000_000),
    );
    assert_eq!(first? + second?, 1);
    assert_eq!(server_disk_low(&server, 96, 1_000_000_000).await?, 0);
    queue.assert_pushed_times::<DeliverNotification>(1);
    Ok(())
}
