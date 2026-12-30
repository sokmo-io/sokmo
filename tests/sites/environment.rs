use crate::site_setup_job::{NEW_URL, live_with_remote_database, stdin};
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
use sokmo_engine::{
    ENV_NOT_REPLACED, ENV_UNCHANGED, FakeHealthChecker, FakeResponse, FakeRunner, RemoteCommand, Runner, RunnerError,
    RunningCommand,
};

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
async fn a_save_without_restart_waits_for_the_workers(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    let connections = remote.connections.clone();
    let runner = remote.install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    let mut restart = Box::pin(
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(json!({}))
            .into_future(),
    );
    let workers = async {
        pause.started.notified().await;
        pause.resume.notify_one();
        pause.started.notified().await;
    };
    tokio::select! {
        _ = &mut restart => panic!("the workers did not pause"),
        () = workers => {}
    }
    let job = save(&app, &owner, &site, false).await?;
    let mut saving = Box::pin(app.job(job).into_future());
    let connected = || connections.load(std::sync::atomic::Ordering::Relaxed);
    let before = connected();
    while connected() == before {
        tokio::select! {
            biased;
            _ = &mut saving => panic!("the save finished before the workers restarted"),
            () = tokio::task::yield_now() => {}
        }
    }
    pause.resume.notify_one();
    let (both, saved) = tokio::join!(restart, saving);
    both.assert_redirect();
    saved.assert_succeeded();
    assert_eq!(
        runner.keys(),
        ["site.restart", "site.restart", "site.app_key", "site.env"]
    );
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("saved"));
    Ok(())
}

async fn change_database(app: &Application, owner: &User, site: &Site) -> laravel::Result<PushEnvironment> {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(owner)
        .json(json!({"key": "DATABASE_URL", "value": NEW_URL}))
        .await
        .assert_redirect();
    support::environment_job(site).await
}

fn database_write_failures(fallback: &str) -> [(FakeResponse, &str); 4] {
    [
        (FakeResponse::exit(1), fallback),
        (
            FakeResponse::exit(1).stderr("No space left on device"),
            "The disk of the server is full. Free some space, then try again.",
        ),
        (
            FakeResponse::exit(1).stderr("Read-only file system"),
            "The file system of the server is read-only. Make it writable, then try again.",
        ),
        (
            FakeResponse::exit(5),
            "Another change of shared/.env is still going. Try again in a minute.",
        ),
    ]
}

async fn failed_database_write(
    app: &Application,
    address: &'static str,
    response: FakeResponse,
    expected: &str,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let channel = create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Email,
        name: "Alerts",
        target: "alerts@example.com",
        secrets: (ChannelSecrets::Email {
            address: "alerts@example.com".into()
        }),
        events: vec![EventType::EnvironmentFailed],
    })
    .await?;
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(app);
    runner.on(
        move |command| command.key == "site.env" && stdin(command).contains(address),
        response.stderr(format!("APP_KEY={}", support::SECRET)),
    );
    let job = change_database(app, &owner, &site).await?;
    Box::pin(app.job(job).into_future()).await.assert_succeeded();

    let error = Site::find_or_fail(site.id).await?.environment_error.unwrap();
    let diary = AuditLog::query()
        .filter(AuditLog::team_id.eq(team.id) & AuditLog::action.eq("env.update") & AuditLog::result.eq("failed"))
        .first_or_fail()
        .await?;
    let notice = Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .first_or_fail()
        .await?;
    support::assert_no_secrets(&json!([error, diary, notice.message]));
    assert_eq!(error, expected);
    assert_eq!(diary.meta.unwrap()["reason"], expected);
    assert_eq!(notice.message.text, expected);
    Ok(())
}

#[laravel::test]
async fn an_unchanged_database_url_says_why_the_write_failed(app: Application) -> laravel::Result<()> {
    let before = "Could not write shared/.env. The app was not restarted and runs as before.";
    for (response, reason) in database_write_failures("Check the disk and the file permissions, then retry.") {
        failed_database_write(
            &app,
            NEW_URL,
            response.stderr(ENV_UNCHANGED),
            &format!("{before} {reason}"),
        )
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn an_uncertain_database_url_write_says_what_the_app_may_have_read(app: Application) -> laravel::Result<()> {
    let unsure = "Sokmo could not confirm the write to shared/.env. The app may already have read the new settings.";
    for (response, reason) in database_write_failures("Retry the change of DATABASE_URL in a few minutes.") {
        failed_database_write(&app, NEW_URL, response, &format!("{unsure} {reason}")).await?;
    }
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_failed_database_url_restore_says_why_the_app_may_be_without_its_database(
    app: Application,
) -> laravel::Result<()> {
    let failed = "With the new DATABASE_URL, /up returned HTTP 500. Sokmo could not put the old DATABASE_URL back, \
                  so the app may be without its database.";
    let general = "Check the server and retry.";
    // These two say "the old one" of the file, which has the new address by now.
    let lost =
        [FakeResponse::exit(255), FakeResponse::exit(4).stderr(ENV_NOT_REPLACED)].map(|answer| (answer, general));
    for (response, reason) in database_write_failures(general).into_iter().chain(lost) {
        failed_database_write(&app, support::DATABASE_URL, response, &format!("{failed} {reason}")).await?;
    }
    Ok(())
}

async fn can_restart(site: &Site) -> laravel::Result<bool> {
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 4.minutes())?;
    if !turn.acquire().await? {
        return Ok(false);
    }
    turn.release().await?;
    Ok(true)
}

struct WriteError(FakeRunner, fn() -> RunnerError);

#[async_trait::async_trait]
impl Runner for WriteError {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        let answer = self.0.run(command).await?;
        if command.key == "site.env" {
            return Err((self.1)());
        }
        Ok(answer)
    }
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_failed_first_write_closes_the_switch_only_if_the_file_is_unchanged(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let lost: fn() -> RunnerError = || RunnerError::Lost;
    for (case, answer, open, restart) in [
        ("timeout", Ok(FakeResponse::exit(124)), true, false),
        ("connection lost", Ok(FakeResponse::exit(255)), true, false),
        ("runner lost", Err(lost), true, false),
        (
            "runner timeout",
            Err(|| RunnerError::Timeout(std::time::Duration::from_secs(60))),
            true,
            false,
        ),
        ("rename failed", Ok(FakeResponse::exit(1).stderr(NEW_URL)), true, true),
        (
            "unchanged",
            Ok(FakeResponse::exit(1).stderr(ENV_UNCHANGED)),
            false,
            true,
        ),
        (
            "incomplete",
            Ok(FakeResponse::exit(4).stderr(ENV_NOT_REPLACED)),
            false,
            true,
        ),
        ("never ran", Err(|| RunnerError::Refused(NEW_URL.into())), false, true),
    ] {
        let site = live_with_remote_database(&team).await?;
        let mut remote = support::FakeRemote::new();
        match answer {
            Ok(response) => {
                remote.runner.on_key("site.env", response);
            }
            Err(error) => remote.custom_runner = Some(std::sync::Arc::new(WriteError(remote.runner(), error))),
        }
        let runner = remote.install(&app);
        let job = change_database(&app, &owner, &site).await?;
        Box::pin(app.job(job).into_future()).await.assert_succeeded();
        assert_eq!(runner.keys(), ["site.app_key", "site.env"], "{case}");
        assert!(stdin(&runner.history()[1]).contains(NEW_URL));
        let failed = Site::find_or_fail(site.id).await?;
        assert_eq!(failed.database_switch_open, open, "{case}");
        assert!(failed.pending_database_url.is_some());
        assert_eq!(failed.database_server_id, site.database_server_id);
        assert_eq!(
            failed.environment_changes.iter().any(|key| key == "DATABASE_URL"),
            open,
            "{case}"
        );
        let reason = failed.environment_error.unwrap();
        assert!(!reason.contains(NEW_URL), "{case}");
        assert_eq!(can_restart(&site).await?, restart, "{case}");

        // The retry may go back only if the first write left the file alone.
        if !restart {
            app.travel(2.minutes());
        }
        let runner = support::FakeRemote::new()
            .with_health(FakeHealthChecker::always(500))
            .install(&app);
        app.post(format!("/sites/{}/environment/apply", site.public_id))
            .acting_as(&owner)
            .await
            .assert_redirect();
        Box::pin(app.job(support::environment_job(&site).await?).into_future())
            .await
            .assert_succeeded();
        assert!(runner.keys().iter().any(|key| key == "site.restart"), "{case}");
        let restored = runner
            .history()
            .iter()
            .any(|command| command.key == "site.env" && stdin(command).contains(support::DATABASE_URL));
        assert_eq!(restored, !open, "{case}");
        assert_eq!(Site::find_or_fail(site.id).await?.database_switch_open, open, "{case}");
    }
    Ok(())
}

#[laravel::test]
async fn a_lost_write_leaves_the_database_change_open_for_retry(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on(
        |command| command.key == "site.env" && stdin(command).contains(NEW_URL),
        FakeResponse::exit(255).stderr(NEW_URL),
    );
    let job = change_database(&app, &owner, &site).await?;
    Box::pin(app.job(job).into_future()).await.assert_succeeded();
    assert_eq!(runner.keys(), ["site.app_key", "site.env"]);
    assert!(stdin(&runner.history()[1]).contains(NEW_URL));
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.database_switch_open && failed.pending_database_url.is_some());
    assert_eq!(failed.database_server_id, site.database_server_id);
    assert!(failed.environment_changes.iter().any(|key| key == "DATABASE_URL"));
    let reason = failed.environment_error.unwrap();
    assert!(reason.contains("may already") && reason.contains("Retry") && !reason.contains(NEW_URL));
    assert!(!can_restart(&site).await?);

    app.travel(2.minutes());
    let runner = support::FakeRemote::new().install(&app);
    app.post(format!("/sites/{}/environment/apply", site.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    assert!(runner.keys().contains(&"database.revoke".to_owned()));
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.environment_error.is_none() && !saved.database_switch_open);
    assert!(saved.pending_database_url.is_none());
    assert!(saved.environment.as_deref().unwrap().contains(NEW_URL));
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn losing_the_write_on_the_way_back_keeps_the_turn_and_the_switch_open(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    runner.on(
        |command| command.key == "site.env" && stdin(command).contains(support::DATABASE_URL),
        FakeResponse::exit(255),
    );
    let job = change_database(&app, &owner, &site).await?;
    Box::pin(app.job(job).into_future()).await.assert_succeeded();
    assert_eq!(
        runner.keys(),
        [
            "site.app_key",
            "site.env",
            "site.restart",
            "site.app_key",
            "site.env",
            "site.status"
        ]
    );
    let failed = Site::find_or_fail(site.id).await?;
    assert!(failed.database_switch_open && failed.pending_database_url.is_some());
    assert_eq!(failed.environment_changes.0, ["DATABASE_URL"]);
    assert!(!can_restart(&site).await?);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn restoring_the_old_database_waits_for_a_new_turn(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = live_with_remote_database(&team).await?;
    let mut remote = support::FakeRemote::new().with_health(FakeHealthChecker::always(500));
    let pause = remote.pause("site.restart");
    let runner = remote.install(&app);
    let job = change_database(&app, &owner, &site).await?;
    let mut attempt = Box::pin(app.job(job).into_future());
    tokio::select! {
        _ = &mut attempt => panic!("the first restart did not pause"),
        () = pause.started.notified() => {}
    }
    app.travel(9.minutes());
    let other = laravel::cache::lock(&format!("site:restart:{}", site.id), 4.minutes())?;
    assert!(other.acquire().await?);
    pause.resume.notify_one();
    tokio::select! {
        biased;
        _ = &mut attempt => panic!("the job ended during another restart"),
        () = tokio::task::yield_now() => {}
    }
    assert_eq!(runner.keys(), ["site.app_key", "site.env", "site.restart"]);
    other.release().await?;
    tokio::select! {
        _ = &mut attempt => panic!("the restart with the old address did not pause"),
        () = pause.started.notified() => {}
    }
    assert!(!other.acquire().await?, "the second restart must hold the turn");
    assert!(stdin(&runner.history()[4]).contains(support::DATABASE_URL));
    pause.resume.notify_one();
    attempt.await.assert_succeeded();
    assert!(other.acquire().await?, "the new turn was not given back");
    assert!(!Site::find_or_fail(site.id).await?.database_switch_open);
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
    for (answer, told, can_start) in [
        (
            FakeResponse::exit(4).stderr(ENV_NOT_REPLACED),
            "The connection broke while saving. The old .env is still in place.",
            true,
        ),
        (
            FakeResponse::exit(255).stderr("client_loop: send disconnect: Broken pipe"),
            "The connection to the server broke while saving.",
            false,
        ),
        (FakeResponse::exit(124), "Could not write shared/.env.", false),
        (
            FakeResponse::exit(1).stderr(support::SECRET),
            "Could not write shared/.env.",
            true,
        ),
    ] {
        for restart in [false, true] {
            let runner = support::FakeRemote::new().install(&app);
            runner.on_key("site.env", answer.clone());
            let (owner, site) = live().await?;
            app.job(save(&app, &owner, &site, restart).await?)
                .await
                .assert_succeeded();
            let error = Site::find_or_fail(site.id).await?.environment_error.unwrap();
            assert!(error.starts_with(told), "{error}");
            assert_eq!(runner.keys(), ["site.app_key", "site.env"]);
            assert_eq!(can_restart(&site).await?, can_start, "{answer:?}, restart={restart}");
        }
    }
    Ok(())
}
