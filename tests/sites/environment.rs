use crate::support;
use crate::support::SignsIn as _;

use app::actions::{
    deployments::{self, Actor},
    recovery,
};
use app::jobs::PushEnvironment;
use app::models::{AuditLog, DeploymentStatus, Server, SetupStatus, Site, SiteStatus, Trigger, User};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use sokmo_engine::{FakeHealthChecker, FakeResponse};

async fn live() -> laravel::Result<(User, Site)> {
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: "APP_KEY=kept\n",
        workers: 2,
    })
    .await?;
    Ok((owner, site))
}

async fn save(app: &Application, owner: &User, site: &Site, restart: bool) -> laravel::Result<PushEnvironment> {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(owner)
        .json(json!({"key":"API_TOKEN","value":support::SECRET,"restart":restart}))
        .await
        .assert_redirect();
    support::environment_job(site).await
}

#[laravel::test]
async fn save_and_restart_runs_once_off_request_and_checks_health(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    let health = remote.health.clone();
    let runner = remote.install(&app);
    let (owner, site) = live().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.10.0 protocol 1 configured"),
    );
    runner.on_key(
        "site.status",
        FakeResponse::ok().stdout("active\nactive\nactive\nactive"),
    );
    let job = save(&app, &owner, &site, true).await?;
    queue.assert_pushed_times::<PushEnvironment>(1);
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    let path = format!("/sites/{}/environment", site.public_id);
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.environment_status", "pending");
    app.job(job).await.assert_succeeded();
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    assert_eq!(
        runner.keys(),
        [
            "agent.version",
            "site.app_key",
            "site.env",
            "site.restart",
            "site.status"
        ]
    );
    let commands = runner.history();
    assert_eq!(
        commands[2].stdin.as_deref(),
        Some(format!("APP_KEY=kept\nAPI_TOKEN={}\n", support::SECRET).as_bytes())
    );
    assert!(
        commands[3]
            .script
            .ends_with(&format!("unit {} restart environment", site.id))
    );
    assert_eq!(health.requests(), [site.target()?.health_url()]);
    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.environment_status", "applied");
    let logs = AuditLog::query()
        .filter(AuditLog::action.eq("env.update"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[1].result, "succeeded");
    let meta = logs[1].meta.as_ref().unwrap();
    assert_eq!(meta["keys"], json!(["API_TOKEN"]));
    assert_eq!(meta["restarted"], true);
    assert_eq!(meta["health"], 200);
    support::assert_no_secrets(&json!(logs));
    Ok(())
}

#[laravel::test]
async fn plain_save_supersedes_a_queued_restart_and_can_be_applied_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let remote = support::FakeRemote::new();
    let health = remote.health.clone();
    let runner = remote.install(&app);
    let (owner, site) = live().await?;
    let old = save(&app, &owner, &site, true).await?;
    let path = format!("/sites/{}/environment", site.public_id);
    app.post(&path)
        .signed_in_as(&owner)
        .form([("key", "REGION"), ("value", "west")])
        .await
        .assert_redirect();
    app.job(old).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    assert_eq!(runner.keys(), ["site.app_key", "site.env"]);
    assert!(health.requests().is_empty());
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("saved"));
    app.post(format!("{path}/apply"))
        .acting_as(&owner)
        .await
        .assert_redirect();
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    assert_eq!(
        runner.keys(),
        [
            "site.app_key",
            "site.env",
            "site.app_key",
            "site.env",
            "site.restart",
            "site.status"
        ]
    );
    let restart = &runner.history()[4].script;
    for unit in ["web.service", "worker@1.service", "worker@2.service", "scheduler.timer"] {
        assert!(restart.contains(unit));
    }
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("applied"));
    Ok(())
}

#[laravel::test]
async fn failed_health_keeps_the_file_and_release_and_retry_checks_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let health = FakeHealthChecker::new([
        sokmo_engine::FakeHealth::Status(503),
        sokmo_engine::FakeHealth::Status(200),
    ]);
    let runner = support::FakeRemote::new().with_health(health.clone()).install(&app);
    let (owner, site) = live().await?;
    app.job(save(&app, &owner, &site, true).await?).await.assert_succeeded();
    let failed = Site::find_or_fail(site.id).await?;
    assert_eq!(failed.environment_status(), Some("failed"));
    assert!(failed.environment_error.unwrap().contains("/up returned HTTP 503"));
    assert_eq!(failed.status, SiteStatus::Down);
    assert_eq!(failed.current_release_id, site.current_release_id);
    assert!(failed.environment.as_deref().unwrap().contains(support::SECRET));
    assert_eq!(health.requests().len(), 1);
    assert_eq!(
        runner.keys(),
        ["site.app_key", "site.env", "site.restart", "site.status"]
    );
    app.post(format!("/sites/{}/environment/apply", site.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    assert_eq!(health.requests().len(), 2);
    let applied = Site::find_or_fail(site.id).await?;
    assert_eq!(applied.environment_status(), Some("applied"));
    assert_eq!(applied.status, SiteStatus::Up);
    Ok(())
}

/// The site says once that it is down. A check after a restart can be the one that says it.
#[laravel::test]
async fn a_restart_that_opens_the_alert_looks_at_the_way_too(app: Application) -> laravel::Result<()> {
    struct Cloudflare;
    #[async_trait::async_trait]
    impl app::services::dns::Resolver for Cloudflare {
        async fn addresses(&self, _: &str) -> laravel::Result<Vec<std::net::IpAddr>> {
            Ok(vec!["104.16.0.9".parse()?])
        }
    }
    let _queue = queue::fake();
    support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(301))
        .install(&app);
    app.swap_as(std::sync::Arc::new(Cloudflare) as std::sync::Arc<dyn app::services::dns::Resolver>);
    let (owner, site) = live().await?;
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T0/B0/pager".into(),
    };
    let channel = create!(Channel {
        team_id: site.team_id,
        kind: ChannelKind::Slack,
        name: "pager",
        target: "hooks.slack.com/…",
        secrets,
        events: vec![EventType::SiteDown],
    })
    .await?;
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
    for _ in 0..2 {
        app::actions::health::check_all(&FakeHealthChecker::always(301)).await?;
    }
    app.job(save(&app, &owner, &site, true).await?).await.assert_succeeded();
    let sent = Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .get()
        .await?;
    assert_eq!(sent.len(), 1);
    let text = &sent[0].message.text;
    assert!(
        text.contains("The likely cause is one setting at Cloudflare."),
        "{text}"
    );
    Ok(())
}

#[laravel::test]
async fn a_long_line_of_the_app_is_no_lost_connection(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let remote = support::FakeRemote::new();
    let health = remote.health.clone();
    let runner = remote.install(&app);
    let (owner, site) = live().await?;
    let mut talks = FakeResponse::ok().stdout("a package lists everything it cached");
    talks.output[0].cut = true;
    runner.on_key("site.restart", talks);
    let job = save(&app, &owner, &site, true).await?;
    app.job(job).await.assert_succeeded();
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    assert_eq!(health.requests(), [site.target()?.health_url()]);
    app.get(format!("/sites/{}/environment", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("site.environment_status", "applied");
    Ok(())
}

#[laravel::test]
async fn restart_failure_never_exposes_output_and_blocks_competing_writes(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    let runner = remote.install(&app);
    runner.on_key("site.restart", FakeResponse::exit(1).stderr(support::SECRET));
    let (owner, site) = live().await?;
    let job = save(&app, &owner, &site, true).await?;
    let attempt = async { app.job(job).await };
    tokio::pin!(attempt);
    tokio::select! {
        _ = &mut attempt => panic!("restart did not pause"),
        () = pause.started.notified() => {}
    }
    app.job(support::environment_job(&site).await?).await.assert_succeeded();
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"key":"COLOR","value":"blue"}))
        .await
        .assert_status(422)
        .assert_invalid(&["key"]);
    pause.resume.notify_one();
    attempt.await.assert_succeeded();
    assert_eq!(
        runner.keys(),
        ["site.app_key", "site.env", "site.restart", "site.status"]
    );
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.environment.as_deref().unwrap().contains(support::SECRET));
    assert_eq!(failed.environment_status(), Some("failed"));
    let logs = AuditLog::query()
        .filter(AuditLog::action.eq("env.update"))
        .get()
        .await?;
    support::assert_no_secrets(&json!([failed.environment_error, json!(logs)]));
    Ok(())
}

#[laravel::test]
async fn queued_and_running_deployments_prevent_environment_saves(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    let release = app::models::Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let mut deploy = deployments::deploy(&site, &release, Trigger::Push, Actor::GitHub).await?;
    for status in [DeploymentStatus::Queued, DeploymentStatus::Running] {
        update!(deploy { status }).await?;
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key":"COLOR","value":"blue","restart":true}))
            .await
            .assert_status(422)
            .assert_invalid(&["key"]);
    }
    queue.assert_not_pushed::<PushEnvironment>();
    assert_eq!(Site::find_or_fail(site.id).await?.environment_keys(), ["APP_KEY"]);
    Ok(())
}

#[laravel::test]
async fn lost_updates_fail_once_and_late_delivery_cannot_claim_a_retry(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, mut site) = live().await?;
    let old = save(&app, &owner, &site, true).await?;
    update!(site {
        environment_claimed: true
    })
    .await?;
    app.travel((recovery::ENVIRONMENT_LOST_AFTER_MINUTES - 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.environments, 0);
    app.travel(2.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.environments, 1);
    assert_eq!(recovery::recover_lost_runs().await?.environments, 0);
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("failed"));
    app.post(format!("/sites/{}/environment/apply", site.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    app.job(old).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("pending"));
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn an_update_restarts_the_app_after_the_restart_that_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, site) = live().await?;
    let job = save(&app, &owner, &site, true).await?;
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 4.minutes())?;
    assert!(turn.acquire().await?);
    let other = async {
        // Long enough to meet the other restart.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(runner.keys().is_empty(), "what restarts now must not read the new file");
        turn.release().await.unwrap();
    };
    let (done, ()) = tokio::join!(app.job(job), other);
    done.assert_succeeded();
    assert_eq!(
        runner.keys(),
        ["site.app_key", "site.env", "site.restart", "site.status"]
    );
    Ok(())
}

#[laravel::test]
async fn an_update_says_when_nobody_knows_whether_the_app_restarted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::exit(255));
    let (owner, site) = live().await?;
    app.job(save(&app, &owner, &site, true).await?).await.assert_succeeded();
    let saved = Site::find_or_fail(site.id).await?;
    let error = saved.environment_error.unwrap();
    assert!(error.contains("did not answer while the app restarted"), "{error}");
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 4.minutes())?;
    assert!(!turn.acquire().await?, "that restart may still run");
    Ok(())
}

#[laravel::test]
async fn restarts_of_both_tabs_count_together(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    let (owner, site) = live().await?;
    let post = async |part: &str| {
        app.post(format!("/sites/{}/{part}", site.public_id))
            .acting_as(&owner)
            .json(json!({ "daemon": "web" }))
            .await
    };
    for _ in 0..20 {
        post("restart").await.assert_redirect();
    }
    post("environment/apply").await.assert_invalid(&["key"]);
    let save = async |restart: bool| {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({ "key": "TOKEN", "value": support::SECRET, "restart": restart }))
            .await
    };
    save(true).await.assert_invalid(&["key"]);
    queue.assert_not_pushed::<PushEnvironment>();
    save(false).await.assert_redirect();
    let mut saved = Site::find_or_fail(site.id).await?;
    update!(saved {
        environment_pending_at: None::<laravel::time::Timestamp>
    })
    .await?;
    app.travel(2.minutes());
    post("environment/apply").await.assert_redirect();
    queue.assert_pushed::<PushEnvironment>();
    Ok(())
}

#[laravel::test]
async fn setup_and_removal_refuse_saves_and_retries(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, mut site) = live().await?;
    let path = format!("/sites/{}/environment", site.public_id);
    for setup in [true, false] {
        update!(site {
            setup_status: if setup { SetupStatus::Running } else { SetupStatus::Ok },
            removing_at: (!setup).then(laravel::now),
        })
        .await?;
        for url in [path.clone(), format!("{path}/apply")] {
            app.post(url)
                .signed_in_as(&owner)
                .json(json!({"key":"TOKEN","value":support::SECRET,"restart":true}))
                .await
                .assert_status(422)
                .assert_invalid(&["key"]);
        }
    }
    queue.assert_not_pushed::<PushEnvironment>();
    assert_eq!(Site::find_or_fail(site.id).await?.environment_keys(), ["APP_KEY"]);
    Ok(())
}

#[laravel::test]
async fn retry_requires_permission_to_manage_the_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::member(app::models::TeamRole::Deployer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment_id: laravel::str::uuid(),
        environment_error: "Could not write shared/.env."
    })
    .await?;
    let url = format!("/sites/{}/environment/apply", site.public_id);
    app.post(&url).acting_as(&owner).await.assert_forbidden();
    let (other, _) = support::owner().await?;
    app.post(&url).acting_as(&other).await.assert_not_found();
    queue.assert_not_pushed::<PushEnvironment>();
    Ok(())
}

#[laravel::test]
async fn an_old_agent_must_upgrade_before_the_restart_group_can_run(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, site) = live().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.9.0 protocol 1 configured"),
    );
    app.job(save(&app, &owner, &site, true).await?).await.assert_succeeded();
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.environment_status(), Some("failed"));
    assert!(saved.environment_error.unwrap().contains("0.10.0"));
    assert_eq!(runner.keys(), ["agent.version", "agent.update", "agent.version"]);
    Ok(())
}

#[laravel::test]
async fn save_and_restart_can_finish_while_the_polling_worker_is_stuck(app: Application) -> laravel::Result<()> {
    use app::jobs::{CheckSites, CollectServerMetrics};
    use std::time::Duration;

    let queue = queue::fake();
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause("health.disk");
    let runner = remote.install(&app);
    runner.on_key("health.disk", FakeResponse::exit(255).stderr("Connection timed out"));
    let servers = Server::factory().count(3).create().await?;
    app::console::collect_server_metrics().await?;
    app::console::check_sites().await?;
    queue.assert_pushed_times::<CollectServerMetrics>(3);
    queue.assert_not_pushed_where::<CollectServerMetrics>(|job| job.queue() != "background");
    queue.assert_pushed_where::<CheckSites>(|job| job.queue() == "background");

    let (owner, site) = live().await?;
    let mut poll = Box::pin(
        app.job(CollectServerMetrics {
            server: servers[0].clone(),
        })
        .into_future(),
    );
    tokio::select! {
        _ = &mut poll => panic!("metrics did not pause"),
        () = paused.started.notified() => {}
    }
    tokio::time::timeout(
        Duration::from_secs(2),
        Box::pin(async {
            let job = Box::pin(save(&app, &owner, &site, true)).await?;
            queue.assert_pushed_where::<PushEnvironment>(|job| job.queue() == "high" && job.site_id == site.id);
            Box::pin(app.job(job).into_future()).await.assert_succeeded();
            assert!(runner.keys().iter().any(|key| key == "site.restart"));
            Ok::<_, laravel::Error>(())
        }),
    )
    .await??;
    paused.resume.notify_one();
    poll.await.assert_succeeded();
    Ok(())
}

#[laravel::test]
async fn a_connection_that_breaks_while_saving_says_what_happened_to_the_file(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (answer, told) in [
        (
            FakeResponse::exit(4).stderr(sokmo_engine::ENV_NOT_REPLACED),
            "The connection broke while saving. The old .env is still in place.",
        ),
        (
            FakeResponse::exit(255).stderr("client_loop: send disconnect: Broken pipe"),
            "The connection to the server broke while saving.",
        ),
        (
            FakeResponse::exit(1).stderr(support::SECRET),
            "Could not write shared/.env.",
        ),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("site.env", answer);
        let (owner, site) = live().await?;
        app.job(save(&app, &owner, &site, false).await?)
            .await
            .assert_succeeded();
        let error = Site::find_or_fail(site.id).await?.environment_error.unwrap();
        assert!(error.starts_with(told), "{error}");
    }
    Ok(())
}
