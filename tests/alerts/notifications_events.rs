//! Which events reach which channels: deploys, provisioning, site incidents and server alerts.

use crate::support;
use crate::support::SignsIn as _;

use std::sync::Arc;

use app::actions;
use app::actions::deployments::Actor;
use app::actions::health;
use app::actions::metric_alerts::observe;
use app::jobs::{FetchFavicon, ProvisionServer, RunDeployment};
use app::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, Release, Runtime, Server, Site, SiteStatus, Team, TeamRole,
    Trigger, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, DeliveryStatus, EventType, Severity};
use app::services::github::GitHub;
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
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
        Trigger::Manual | Trigger::Unknown => Actor::User(&user),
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
            .contains("Started by the AI client claude-code through MCP")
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
    assert_eq!(sent[0].message.severity, Severity::Danger);
    let text = &sent[0].message.text;
    let failed = "Rolled back, but the check of the restored release failed.";
    assert!(text.starts_with(failed) && text.contains("answered 500"), "{text}");
    assert!(sent[0].message.text.contains("Started by a push from GitHub"));

    Ok(())
}

#[laravel::test]
async fn a_rollback_hides_secrets_before_shortening_the_reason(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    support::seed_secrets(&mut site).await?;
    let mut deployment = support::deployed(&site, &releases[1], DeploymentStatus::RolledBack).await?;
    update!(deployment {
        finished_at: laravel::now(),
        restored_healthy: true
    })
    .await?;
    let channel = slack_channel(&team, "rollbacks", vec![EventType::DeployRolledBack]).await?;
    let _http = slack_fake();

    let stopped = actions::deploy_news::Stopped {
        step: Some("health_check".into()),
        reason: Some(format!(
            "Connection refused for {} {}",
            support::SECRET,
            "x".repeat(500)
        )),
    };
    actions::deploy_news::tell(deployment.id, Some(stopped)).await?;
    let sent = deliveries(&channel).await?;
    let text = &sent[0].message.text;
    assert!(text.contains("Connection refused for [redacted]"));
    assert!(!text.contains(support::SECRET));
    assert!(text.contains('…'));
    assert!(text.contains("The previous release is live again"));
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
    assert_eq!(sent[0].message.text, "You can add a site to it now.");
    assert_eq!(sent[1].title, format!("The setup of {} failed", broken.name));
    assert!(sent[1].message.text.starts_with("Step 5 ("), "{}", sent[1].message.text);
    assert!(sent[1].message.text.contains("PGDG key fingerprint"));

    Ok(())
}

#[laravel::test]
async fn a_site_incident_sends_one_alert_and_one_recovery(app: Application) -> laravel::Result<()> {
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
        FakeHealth::Status(200),
        FakeHealth::Status(200),
        FakeHealth::Status(503),
    ]);
    let checks = async |count: usize| {
        for _ in 0..count {
            health::check_all(&checker).await?;
            app.travel(1.minutes());
        }
        laravel::Result::<()>::Ok(())
    };

    // Two failures then a 200: not an incident yet.
    checks(3).await?;
    assert!(deliveries(&channel).await?.is_empty());

    // Three in a row: one alert, and a fourth failure doesn't repeat it.
    checks(3).await?;
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::SiteDown);
    assert_eq!(sent[0].title, format!("{} is down", site.name));
    assert_eq!(sent[0].message.facts[0].value, site.domain);
    assert!(
        sent[0]
            .message
            .text
            .contains("failed 3 times in a row. The last check got no answer.")
    );
    checks(1).await?;
    assert_eq!(deliveries(&channel).await?.len(), 1);

    // Back up for three checks: one recovery, and the next 200 and a single new failure stay quiet.
    checks(2).await?;
    assert_eq!(deliveries(&channel).await?.len(), 1);
    checks(3).await?;
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].event, EventType::SiteRecovered);
    assert_eq!(sent[1].title, format!("{} is back up", site.name));
    assert!(deliveries(&quiet).await?.is_empty());
    http.assert_sent_count(2);

    Ok(())
}

struct LeadsTo(std::net::IpAddr);

#[async_trait::async_trait]
impl app::services::dns::Resolver for LeadsTo {
    async fn addresses(&self, _: &str) -> laravel::Result<Vec<std::net::IpAddr>> {
        Ok(vec![self.0])
    }
}

/// Everything of the site is fine but one setting at Cloudflare. A change of the server is no reason then.
#[laravel::test]
async fn the_alert_names_the_setting_at_cloudflare(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.swap_as(Arc::new(LeadsTo("104.16.0.9".parse()?)) as Arc<dyn app::services::dns::Resolver>);
    let channel = slack_channel(&team, "pager", vec![EventType::SiteDown]).await?;
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::User,
        actor_name: "Jo",
        action: "site.database_password",
        target: site.domain.as_str(),
        result: "succeeded",
    })
    .await?;
    let own = format!("https://{}{}", site.domain, site.health_path);
    let to_itself = || client::response().status(301).header("location", own.as_str());
    let http = client::fake()
        .with("https://hooks.slack.com/services/T0/B0/*", "ok")
        .with(&format!("http://{}{}", site.domain, site.health_path), to_itself())
        .with(
            &own,
            client::sequence()
                .push(to_itself())
                .push(client::response().status(200)),
        )
        .prevent_stray_requests();
    let checker = FakeHealthChecker::always(301);
    for sent in [0, 0, 4, 4] {
        health::check_all(&checker).await?;
        // The three answers of the look, and the message. No check before or after it asks for more.
        http.assert_sent_count(sent);
        app.travel(1.minutes());
    }
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    let message = &sent[0].message;
    assert_eq!(message.title, format!("{} is down", site.name));
    assert_eq!(
        message.text,
        format!(
            "Visitors see \"too many redirects\". Your server and your app are fine. The likely cause is one setting at \
             Cloudflare. Set the encryption mode there to \"Full (strict)\". If it is set already, look for a redirect \
             rule there. The health check at {} failed 3 times in a row. Sokmo tells you when the site is back.",
            site.health_path
        )
    );
    let facts: Vec<_> = message
        .facts
        .iter()
        .map(|fact| (fact.label.as_str(), fact.value.as_str()))
        .collect();
    assert_eq!(
        facts,
        [
            ("Site", site.domain.as_str()),
            ("Check at Cloudflare", "Encryption mode: \"Full (strict)\""),
            ("Last answer", "301, a redirect"),
        ]
    );
    Ok(())
}

/// The check that opens the alert is one question, and the look at the way is another.
#[laravel::test]
async fn the_alert_gives_the_answer_of_its_own_check(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    app.swap_as(Arc::new(LeadsTo("104.16.0.9".parse()?)) as Arc<dyn app::services::dns::Resolver>);
    let channel = slack_channel(&team, "pager", vec![EventType::SiteDown]).await?;
    for (answer, said) in [
        (FakeHealth::Error("timed out".into()), "No answer"),
        (FakeHealth::Status(500), "500"),
    ] {
        let (site, _) = support::site_with_releases(&team, 1).await?;
        let own = format!("https://{}{}", site.domain, site.health_path);
        let to_itself = || client::response().status(301).header("location", own.as_str());
        let _http = client::fake()
            .with("https://hooks.slack.com/services/T0/B0/*", "ok")
            .with(&format!("http://{}{}", site.domain, site.health_path), to_itself())
            .with(
                &own,
                client::sequence()
                    .push(to_itself())
                    .push(client::response().status(200)),
            );
        for _ in 0..3 {
            health::check_all(&FakeHealthChecker::new([answer.clone()])).await?;
            app.travel(1.minutes());
        }
        let sent = deliveries(&channel).await?;
        let message = &sent.last().unwrap().message;
        assert!(message.text.contains("too many redirects"), "{}", message.text);
        assert_eq!(message.facts.last().unwrap().value, said);
        site.delete().await?;
    }
    Ok(())
}

/// A deploy whose end was told only after its cause was repaired.
#[laravel::test]
async fn a_late_message_about_visitors_speaks_in_the_past(_app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = slack_channel(&team, "failures", vec![EventType::DeployFailed]).await?;
    for (status, newer) in [
        (SiteStatus::Down, false),
        (SiteStatus::Up, false),
        (SiteStatus::Down, true),
    ] {
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        update!(site { status }).await?;
        let mut deployment = support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
        update!(deployment {
            cause: Some("domain"),
            findings: Some(laravel::db::Json(vec![sokmo_engine::Finding {
                message: "Visitors see \"too many redirects\"".into(),
                action: "Set the encryption mode there.".into(),
            }])),
            finished_at: laravel::now()
        })
        .await?;
        if newer {
            let mut after = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
            update!(after {
                started_at: laravel::now()
            })
            .await?;
        }
        actions::deploy_news::tell(deployment.id, None).await?;
        let sent = deliveries(&channel).await?;
        let message = &sent.last().unwrap().message;
        let now = status == SiteStatus::Down && !newer;
        let case = format!("{status:?} {newer}: {message:?}");
        assert_eq!(
            message.title,
            format!(
                "Visitors {} reach {}",
                if now { "cannot" } else { "could not" },
                site.name
            )
        );
        let works = if now { "works" } else { "worked" };
        assert!(
            message.text.contains(&format!("{works} on the server itself")),
            "{case}"
        );
        assert_eq!(message.text.contains("Set the encryption mode"), now, "{case}");
        assert_eq!(message.text.contains("A newer deploy has run since."), newer, "{case}");
        assert_eq!(message.severity == Severity::Danger, now, "{case}");
    }
    Ok(())
}

#[laravel::test]
async fn the_alert_names_a_change_of_the_last_half_hour(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let channel = slack_channel(&team, "pager", vec![EventType::SiteDown]).await?;
    let _http = slack_fake();
    for (action, minutes) in [("site.database_password", 2), ("site.setup", 31)] {
        let (site, _) = support::site_with_releases(&team, 1).await?;
        create!(AuditLog {
            team_id: team.id,
            actor_type: ActorType::User,
            actor_name: "Jo",
            action,
            target: site.domain,
            result: "succeeded",
            created_at: laravel::now().minus(minutes.minutes()).timestamp(),
        })
        .await?;
    }
    for _ in 0..3 {
        health::check_all(&FakeHealthChecker::always(500)).await?;
    }

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 2);
    let changes: Vec<&str> = sent
        .iter()
        .flat_map(|delivery| &delivery.message.facts)
        .filter(|fact| fact.label == "Recent change")
        .map(|fact| fact.value.as_str())
        .collect();
    assert_eq!(changes, ["The database got a new password (Jo, 2 minutes before)"]);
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
    assert!(sent[0].message.text.contains("failed. The last answer was 500."));
    app.assert_database_count("site_monitors", 1).await;

    Ok(())
}

/// A release that did not pass its trial was never live, so there was nothing to roll back.
#[laravel::test]
async fn a_failed_trial_is_told_without_a_word_about_a_rollback(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, team, mut site, releases, deployment) = queued_deploy(&app, Trigger::Push).await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.5",
        current_release: &releases[0],
        status: SiteStatus::Up,
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("agent@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: keys.private_key,
        agent_version: "0.16.0",
    })
    .await?;
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured"),
    );
    let broken = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":500,"passed":false}]}"#;
    runner.on_key("deploy.try_release", FakeResponse::ok().stdout(broken));
    runner.on_key("deploy.after_trial", FakeResponse::ok().stdout("sokmo:tried=other"));
    let report = include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json").replace("true", "false");
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(report));
    let channel = slack_channel(&team, "failures", vec![EventType::DeployFailed]).await?;
    let _http = slack_fake();

    app.job(RunDeployment { deployment }).await.assert_succeeded();

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    let text = &sent[0].message.text;
    assert!(
        text.starts_with("The step \"Try the new release\" failed: /up answered 500"),
        "{text}"
    );
    assert!(text.contains("Visitors did not see this"), "{text}");
    assert!(
        text.contains("The release that was live before is still live."),
        "{text}"
    );
    assert!(
        !text.contains("olled back") && text.contains("Start PostgreSQL"),
        "{text}"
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
    runner.on_key(
        "deploy.restart",
        FakeResponse::exit(1).stderr("the unit would not start"),
    );
    let report = include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json").replace("true", "false");
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(report));
    let channel = slack_channel(&team, "failures", vec![EventType::DeployFailed]).await?;
    let _http = slack_fake();

    app.job(RunDeployment { deployment }).await.assert_succeeded();

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].message.severity, Severity::Warning);
    let text = &sent[0].message.text;
    assert_eq!(text.matches("the unit would not start").count(), 1, "{text}");
    assert!(text.contains("Not rolled back: the server has a problem"));
    assert_eq!(text.matches("PostgreSQL is not running").count(), 1);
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
    app.travel((actions::recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(actions::recovery::recover_lost_runs().await?.deployments, 2);
    assert_eq!(actions::recovery::recover_lost_runs().await?.deployments, 0);
    let sent = deliveries(&failures).await?;
    assert_eq!(sent.len(), 2);
    // Neither has a step that failed, and the message does not make one up.
    assert!(sent.iter().any(|d| d.message.text.starts_with("The deploy stopped: ")));
    assert_ne!(sent[0].message.url, sent[1].message.url);
    assert_eq!(
        sent.iter()
            .filter(|d| d.message.text.contains("could not tell which release is live"))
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
    actions::sites::remove(&user, &site, &site.name, false, None, None, Default::default()).await?;
    let queued = Site::find_or_fail(site.id).await?;
    app.job(app::jobs::RemoveSite {
        site_id: site.id,
        removal_id: queued.removal_id.unwrap(),
        instead: None,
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
        .signed_in_as(&owner)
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

async fn reading(
    server: &Server,
    cpu: Option<i16>,
    memory: Option<i16>,
    disk: Option<i16>,
) -> laravel::Result<app::models::ServerMetric> {
    use app::models::ServerMetric;
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        cpus: Some(2),
        load_1m: cpu.map(|percent| f64::from(percent) / 50.0),
        mem_used_percent: memory,
        root_used_percent: disk,
        root_free_bytes: disk.map(|_| 4_000_000_000_i64),
        home_same_fs: Some(true),
    })
    .await
}

#[laravel::test]
async fn sustained_pressure_and_recovery_reach_only_subscribers(app: Application) -> laravel::Result<()> {
    use EventType::{CpuHigh, CpuRecovered, MemoryHigh, MemoryRecovered};
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let cpu = slack_channel(&team, "cpu", vec![CpuHigh, CpuRecovered]).await?;
    let memory = slack_channel(&team, "memory", vec![MemoryHigh]).await?;
    let back = slack_channel(&team, "back", vec![MemoryRecovered]).await?;
    let (_, other) = support::owner().await?;
    let elsewhere = slack_channel(&other, "other", vec![CpuHigh, MemoryHigh]).await?;

    app.freeze_second();
    for elapsed in [0, 5, 3] {
        app.travel(elapsed.minutes());
        observe(&reading(&server, Some(96), Some(90), None).await?, 85).await?;
        app.assert_database_count("notification_deliveries", 0).await;
    }
    app.travel(1.minute());
    observe(&reading(&server, Some(96), Some(91), None).await?, 85).await?;
    let raised = deliveries(&cpu).await?;
    assert_eq!(raised.len(), 1);
    assert_eq!(raised[0].event, CpuHigh);
    let text = &raised[0].message.text;
    assert!(raised[0].message.title.contains(&server.name));
    for part in ["CPU load", "96%", "90%", "Check"] {
        assert!(text.contains(part));
    }
    assert_eq!(deliveries(&memory).await?[0].event, MemoryHigh);

    for percent in [Some(95), Some(89), Some(91), None, Some(86)] {
        app.travel(5.minutes());
        observe(&reading(&server, percent, percent, None).await?, 85).await?;
    }
    app.assert_database_count("notification_deliveries", 2).await;
    for (url, key) in [
        (format!("/servers/{}", server.public_id), "server"),
        ("/".into(), "servers.0"),
    ] {
        app.get(url)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals(&format!("{key}.open_alerts"), json!(["CPU load", "Memory"]));
    }

    app.travel(5.minutes());
    observe(&reading(&server, Some(84), None, None).await?, 85).await?;
    assert!(deliveries(&back).await?.is_empty());
    for _ in 0..2 {
        app.travel(5.minutes());
        observe(&reading(&server, Some(70), Some(82), None).await?, 85).await?;
    }
    let sent = deliveries(&cpu).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].event, CpuRecovered);
    assert_eq!(sent[1].message.severity, Severity::Success);
    assert!(!sent[1].message.text.contains("Check"));
    assert_eq!(deliveries(&memory).await?.len(), 1);
    assert_eq!(deliveries(&back).await?[0].event, MemoryRecovered);
    assert!(deliveries(&elsewhere).await?.is_empty());
    app.assert_database_count("notification_deliveries", 4).await;
    Ok(())
}

#[laravel::test]
async fn concurrent_checks_open_and_close_one_disk_incident_even_after_hours(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let channel = slack_channel(&team, "disk", vec![EventType::DiskLow, EventType::DiskRecovered]).await?;
    app.freeze_second();
    let first = reading(&server, None, None, Some(93)).await?;
    observe(&first, 85).await?;
    app.travel(3.minutes());
    observe(&reading(&server, None, None, Some(95)).await?, 85).await?;
    assert!(deliveries(&channel).await?.is_empty());

    for (elapsed, value, expected) in [(1, 93, 1), (420, 99, 1), (5, 83, 1), (5, 78, 2)] {
        app.travel(elapsed.minutes());
        let sample = reading(&server, None, None, Some(value)).await?;
        let (a, b) = tokio::join!(observe(&sample, 85), observe(&sample, 85));
        a?;
        b?;
        assert_eq!(deliveries(&channel).await?.len(), expected);
    }
    observe(&first, 85).await?;
    let sent = deliveries(&channel).await?;
    assert_eq!(sent[0].event, EventType::DiskLow);
    assert_eq!(sent[1].event, EventType::DiskRecovered);
    assert!(Server::find_or_fail(server.id).await?.metric_alerts.open().is_empty());
    queue.assert_pushed_times::<app::notifications::DeliverNotification>(2);
    Ok(())
}

#[laravel::test]
async fn gaps_do_not_count_as_time_above_a_limit(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let channel = slack_channel(&team, "cpu", vec![EventType::CpuHigh]).await?;
    for value in [Some(99), None, Some(99), Some(99), Some(89), Some(99), Some(99)] {
        observe(&reading(&server, value, None, None).await?, 85).await?;
        assert!(deliveries(&channel).await?.is_empty());
        app.travel(5.minutes());
    }
    observe(&reading(&server, Some(99), None, None).await?, 85).await?;
    assert_eq!(deliveries(&channel).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn changing_or_disabling_one_limit_restarts_only_that_check_in_silence(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let url = format!("/servers/{}", server.public_id);
    let channel = slack_channel(&team, "ops", EventType::SUBSCRIBABLE.to_vec()).await?;
    for _ in 0..3 {
        observe(&reading(&server, Some(92), Some(96), Some(93)).await?, 85).await?;
        app.travel(5.minutes());
    }
    assert_eq!(deliveries(&channel).await?.len(), 3);
    app.put(format!("{url}/metric-limits"))
        .acting_as(&admin)
        .json(json!({"cpu": 95, "memory": 90, "disk": 0}))
        .await
        .assert_redirect_to(format!("{url}/settings"));
    app.get(&url)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("metric_limits", json!({"cpu":95, "memory":90, "disk":0}))
        .equals("server.open_alerts", json!(["Memory"]));
    for _ in 0..3 {
        app.travel(5.minutes());
        observe(&reading(&server, Some(92), Some(96), Some(99)).await?, 85).await?;
    }
    assert_eq!(deliveries(&channel).await?.len(), 3);
    app.travel(5.minutes());
    observe(&reading(&server, Some(50), Some(70), Some(30)).await?, 85).await?;
    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[3].event, EventType::MemoryRecovered);
    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn a_failed_push_retries_only_the_saved_delivery(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let channel = slack_channel(&team, "disk", vec![EventType::DiskLow]).await?;
    for _ in 0..2 {
        observe(&reading(&server, None, None, Some(95)).await?, 85).await?;
        app.travel(5.minutes());
    }
    let delivery = &deliveries(&channel).await?[0];
    assert_eq!(delivery.status, DeliveryStatus::Retrying);
    let queue = queue::fake();
    for _ in 0..2 {
        Box::pin(actions::recovery::recover_lost_runs()).await?;
    }
    queue.assert_pushed_times::<app::notifications::DeliverNotification>(1);
    queue.assert_pushed_where::<app::notifications::DeliverNotification>(|job| job.delivery.id == delivery.id);
    assert_eq!(deliveries(&channel).await?.len(), 1);
    Ok(())
}

async fn told(channel: &Channel) -> laravel::Result<Vec<String>> {
    let sent = deliveries(channel).await?;
    Ok(sent.into_iter().map(|sent| sent.message.0.text).collect())
}

/// A site that is checked, in a team that hears about it.
async fn watched_site() -> laravel::Result<Channel> {
    let (_, team) = support::owner().await?;
    let channel = slack_channel(&team, "pager", vec![EventType::SiteDown, EventType::SiteRecovered]).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site { health_path: "/health" }).await?;
    Ok(channel)
}

#[laravel::test]
async fn failures_before_a_time_without_checks_do_not_count(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    app.travel_to("2026-12-19T09:00:00Z".parse::<Timestamp>()?);
    let channel = watched_site().await?;
    let down = FakeHealthChecker::always(503);
    health::check_all(&down).await?;
    app.travel(1.minutes());
    health::check_all(&down).await?;

    app.travel(6.hours());
    health::check_all(&down).await?;
    assert_eq!(told(&channel).await?, [""; 0]);
    app.travel(1.minutes());
    health::check_all(&down).await?;
    assert_eq!(told(&channel).await?, [""; 0]);
    app.travel(1.minutes());
    health::check_all(&down).await?;
    assert_eq!(told(&channel).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn the_end_of_an_outage_says_only_what_was_seen(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (down, up) = (FakeHealthChecker::always(503), FakeHealthChecker::always(200));
    app.travel_to("2026-12-19T09:00:00Z".parse::<Timestamp>()?);
    let channel = watched_site().await?;
    let fail = async |times: usize| {
        for _ in 0..times {
            health::check_all(&down).await?;
            app.travel(1.minutes());
        }
        laravel::Result::<()>::Ok(())
    };
    let recover = async || {
        for _ in 0..3 {
            health::check_all(&up).await?;
            app.travel(1.minutes());
        }
        laravel::Result::<()>::Ok(())
    };

    fail(3).await?;
    recover().await?;
    assert_eq!(
        told(&channel).await?[1],
        "The health check at /health passes again after 3 minutes."
    );

    // From 09:06 to 09:08, and then no check until 15:09.
    fail(3).await?;
    app.travel(6.hours());
    recover().await?;
    assert_eq!(
        told(&channel).await?[3],
        "The health check at /health failed until 09:08 UTC and has passed since 15:09 UTC. Sokmo did not check all the time in between."
    );

    fail(3).await?;
    app.travel(6.hours());
    fail(2).await?;
    assert_eq!(told(&channel).await?.len(), 5, "the alert that was sent stays open");
    recover().await?;
    assert_eq!(
        told(&channel).await?[5],
        "The health check at /health passes again after 2 minutes. The site was also down earlier, before a period without checks."
    );
    Ok(())
}
