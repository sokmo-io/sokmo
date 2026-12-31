//! A PHP release answers beside the live one before visitors get it.

use app::actions::deployments::{self, Actor};
use app::jobs::RunDeployment;
use app::models::{
    AuditLog, Deployment, DeploymentStatus, DeploymentStep, Release, Runtime, Server, Site, SiteStatus, StepStatus,
    Trigger, User,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::{FakeResponse, FakeRunner};

use crate::support::{self, switch_from};

const PASSED: &str = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}"#;
const BROKEN: &str = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":500,"passed":false}]}"#;
const HEALTHY: &str = include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json");

const DEPLOY: [&str; 9] = [
    "download",
    "link_shared",
    "migrate",
    "try_release",
    "switch",
    "restart",
    "schedule_interrupt",
    "health_check",
    "rollback",
];

async fn on_agent(site: &Site, version: &str) -> laravel::Result<()> {
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: version,
    })
    .await?;
    Ok(())
}

/// A site that serves its first release, and a second one that is on the server too.
async fn shop(runtime: Runtime, agent: &str) -> laravel::Result<(User, Site, Vec<Release>)> {
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        runtime,
        php_version: (runtime == Runtime::Php).then(|| "8.5".to_owned()),
        current_release: &releases[0],
    })
    .await?;
    on_agent(&site, agent).await?;
    // It was live once, so somebody can go back to it.
    create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &releases[1],
        actor: "Test",
        trigger: Trigger::Manual,
        status: DeploymentStatus::Succeeded
    })
    .await?;
    Ok((user, site, releases))
}

fn answers(runner: &FakeRunner, agent: &str, live: &str, trial: &str) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
    );
    runner.on_key("deploy.cached", FakeResponse::ok().stdout("cached"));
    runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    runner.on_key("deploy.try_release", FakeResponse::ok().stdout(trial));
    runner.on_key("deploy.after_trial", FakeResponse::ok().stdout("sokmo:tried=other"));
    switch_from(runner, live);
}

async fn rows(deployment: &Deployment) -> laravel::Result<Vec<DeploymentStep>> {
    deployment.steps().order_by(DeploymentStep::position).get().await
}

fn keys(steps: &[DeploymentStep]) -> Vec<&str> {
    steps.iter().map(|step| step.key.as_str()).collect()
}

async fn run(app: &Application, deployment: &Deployment) -> laravel::Result<(Deployment, Vec<DeploymentStep>)> {
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    let steps = rows(&deployment).await?;
    let positions: Vec<i16> = steps.iter().map(|step| step.position).collect();
    assert_eq!(positions, (1..=steps.len() as i16).collect::<Vec<_>>());
    Ok((deployment, steps))
}

#[laravel::test]
async fn only_a_php_site_with_an_agent_that_can_gets_the_step(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (runtime, agent, tried) in [
        (Runtime::Php, "0.16.0", true),
        (Runtime::Php, "0.15.0", false),
        (Runtime::Rust, "0.16.0", false),
        (Runtime::Go, "0.16.0", false),
    ] {
        let (user, site, releases) = shop(runtime, agent).await?;
        let plan = app
            .get(format!(
                "/sites/{}/deploy?release_id={}",
                site.public_id, releases[1].id
            ))
            .acting_as(&user)
            .await
            .json();
        assert_eq!(plan["tries_first"], tried, "{runtime:?} {agent}: {plan}");
        let deploy = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
        let expected: Vec<_> = DEPLOY
            .into_iter()
            .filter(|key| tried || *key != "try_release")
            .collect();
        assert_eq!(keys(&rows(&deploy).await?), expected, "{runtime:?} {agent}");

        let (user, site, releases) = shop(runtime, agent).await?;
        let back = deployments::rollback(&site, &releases[1], Actor::User(&user)).await?;
        let back = rows(&back).await?;
        assert_eq!(back.len(), if tried { 5 } else { 4 });
        assert_eq!(back[0].label == "Try the chosen release", tried);
    }
    Ok(())
}

#[laravel::test]
async fn the_page_message_diary_and_step_log_agree_when_optimization_fails(app: Application) -> laravel::Result<()> {
    use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};

    let _queue = queue::fake();
    let (user, site, releases) = shop(Runtime::Php, "0.16.0").await?;
    create!(Channel {
        team_id: site.team_id,
        kind: ChannelKind::Email,
        name: "Deploys",
        target: "alerts@example.com",
        secrets: (ChannelSecrets::Email {
            address: "alerts@example.com".into()
        }),
        events: vec![EventType::DeployFailed],
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    answers(&runner, "0.16.0", &releases[0].sha, PASSED);
    runner.on_key("deploy.migrate", FakeResponse::exit(82).stderr("Bad route"));
    let deploy = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
    let (deploy, steps) = run(&app, &deploy).await?;
    let sentence = "php artisan optimize failed. php artisan migrate ended well before it.";
    let step = steps.iter().find(|step| step.key == "migrate").unwrap();
    assert_eq!(step.command, "php artisan optimize");
    assert!(step.output.contains(sentence));
    let sent = Delivery::query().first_or_fail().await?;
    assert!(sent.message.text.contains(sentence));
    let entry = AuditLog::query()
        .filter(AuditLog::action.eq("deploy") & AuditLog::result.eq("failed"))
        .first_or_fail()
        .await?;
    assert!(entry.meta.unwrap()["reason"].as_str().unwrap().starts_with(sentence));
    app.get(format!("/deployments/{}", deploy.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("cause.migration_failure", sentence)
        .equals("cause.detail", "Bad route");

    // A full disk is said beside it, once, and the migrations stay in every place.
    let full = "The disk of the server is full. Free some space, then deploy again.";
    let mut look: serde_json::Value =
        serde_json::from_str(include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json"))?;
    look["disks"][0]["available_bytes"] = 0.into();
    runner.forget_answers();
    answers(&runner, "0.16.0", &releases[0].sha, PASSED);
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(look.to_string()));
    let no_space = "file_put_contents(): Write of 9 bytes failed with errno=28 No space left on device";
    runner.on_key(
        "deploy.migrate",
        FakeResponse::exit(82)
            .stdout(sokmo_engine::step::NEXT_COMMAND)
            .stderr(no_space),
    );
    let again = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
    let (again, steps) = run(&app, &again).await?;
    assert_eq!(again.cause.as_deref(), Some("server"));
    let failed = steps.iter().find(|step| step.key == "migrate").unwrap();
    assert_eq!(failed.command, "php artisan optimize");
    assert!(
        failed.output.ends_with(&format!("{sentence} {full}\n")),
        "{}",
        failed.output
    );
    let sent = Delivery::query().order_by(Delivery::id.desc()).first_or_fail().await?;
    let text = &sent.message.text;
    assert!(text.contains(sentence) && text.ends_with(full), "{text}");
    assert_eq!(text.matches("The disk").count(), 1, "{text}");
    let entry = AuditLog::query()
        .filter(AuditLog::action.eq("deploy") & AuditLog::result.eq("failed"))
        .order_by(AuditLog::id.desc())
        .first_or_fail()
        .await?;
    assert_eq!(entry.meta.unwrap()["reason"], format!("{sentence} {full}"));
    app.get(format!("/deployments/{}", again.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("cause.migration_failure", sentence)
        .equals("cause.detail", no_space)
        .equals("deployment.findings.0.message", "The disk of the server is full");

    // An own command is hidden wherever it stands, also in the sentence. The reason stays.
    let mut step = step.clone();
    let output = step.output.replace("php artisan optimize", "[redacted]");
    assert_ne!(output, step.output);
    update!(step { output }).await?;
    app.get(format!("/deployments/{}", deploy.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("cause.migration_failure", sentence)
        .equals("cause.detail", "Bad route");
    Ok(())
}

#[laravel::test]
async fn a_release_that_fails_its_trial_never_replaces_the_live_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // The second time the server is the reason, and the deploy does not talk about a rollback either.
    for (report, cause) in [
        (HEALTHY.to_owned(), "app"),
        (HEALTHY.replace("true", "false"), "server"),
    ] {
        let (user, site, releases) = shop(Runtime::Php, "0.16.0").await?;
        let runner = support::FakeRemote::new().install(&app);
        answers(&runner, "0.16.0", &releases[0].sha, BROKEN);
        runner.on_key("site.diagnose", FakeResponse::ok().stdout(report));
        runner.on_key(
            "deploy.migrate",
            FakeResponse::ok().stdout("   INFO  Running migrations.  "),
        );
        let deployment = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
        let (deployment, steps) = run(&app, &deployment).await?;

        assert_eq!(deployment.status, DeploymentStatus::Failed);
        assert_eq!(deployment.cause.as_deref(), Some(cause));
        assert_eq!(steps[3].status, StepStatus::Failed);
        assert!(steps[4..].iter().all(|step| step.status == StepStatus::Skipped));
        let said = steps[3].output.trim().lines().last().unwrap_or_default();
        assert!(said.starts_with("[Sokmo] /up answered 500"), "{said}");
        assert!(
            said.contains("Visitors did not see this. Its migrations have already run and were not reversed"),
            "{said}"
        );
        for key in ["deploy.switch", "deploy.restart", "deploy.rollback"] {
            assert!(!runner.keys().contains(&key.to_owned()), "{key}");
        }
        let after = Site::find_or_fail(site.id).await?;
        assert_eq!(after.current_release_id, Some(releases[0].id));
        assert_eq!(after.status, SiteStatus::Up);

        let page = app
            .get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&user)
            .await;
        let page = page.assert_ok().assert_inertia().page().props.clone();
        assert!(!format!("{page:?}").contains("Not rolled back"), "{page:?}");
        assert!(page["log"].to_string().contains("/up answered 500"));
    }
    Ok(())
}

#[laravel::test]
async fn a_server_without_room_for_a_trial_deploys_and_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site, releases) = shop(Runtime::Php, "0.16.0").await?;
    let runner = support::FakeRemote::new().install(&app);
    answers(
        &runner,
        "0.16.0",
        &releases[0].sha,
        r#"{"trial":"no_memory","free":60,"needed":90}"#,
    );
    let deployment = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
    let (deployment, steps) = run(&app, &deployment).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert_eq!(steps[3].status, StepStatus::Skipped);
    let page = app
        .get(format!("/deployments/{}", deployment.public_id))
        .acting_as(&user)
        .await;
    let log = page.assert_ok().assert_inertia().page().props["log"].to_string();
    assert!(
        log.contains("Not tried first: the server has 60 MB of free memory, and a trial needs 90 MB."),
        "{log}"
    );
    Ok(())
}

/// The agent can be updated while a deploy waits in the queue.
#[laravel::test]
async fn the_steps_follow_the_agent_that_is_there_when_the_deploy_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (queued, runs) in [("0.15.0", "0.16.0"), ("0.16.0", "0.15.0")] {
        for back in [false, true] {
            let (user, site, releases) = shop(Runtime::Php, queued).await?;
            let runner = support::FakeRemote::new().install(&app);
            answers(&runner, runs, &releases[0].sha, PASSED);
            let deployment = if back {
                deployments::rollback(&site, &releases[1], Actor::User(&user)).await?
            } else {
                deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?
            };
            on_agent(&site, runs).await?;
            let (deployment, steps) = run(&app, &deployment).await?;
            assert_eq!(deployment.status, DeploymentStatus::Succeeded, "{queued} {back}");
            let tried = runs == "0.16.0";
            assert_eq!(steps.len(), if back { 4 } else { 8 } + usize::from(tried));
            let ran = |step: &&DeploymentStep| step.key == "try_release" && step.status == StepStatus::Ok;
            assert_eq!(steps.iter().filter(ran).count(), usize::from(tried));
            assert_eq!(runner.keys().contains(&"deploy.try_release".to_owned()), tried);
            assert!(steps.iter().all(|step| step.status != StepStatus::Pending));
        }
    }
    Ok(())
}

/// An older one does not know `refresh`, and then the end of every deploy would be a warning.
#[laravel::test]
async fn only_an_agent_that_can_decides_whether_php_reloads(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (agent, asks) in [("0.18.0", "reload web"), ("0.19.0", "refresh web")] {
        let (user, site, releases) = shop(Runtime::Php, agent).await?;
        let runner = support::FakeRemote::new().install(&app);
        answers(&runner, agent, &releases[0].sha, PASSED);
        let deployment = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
        let (deployment, _) = run(&app, &deployment).await?;
        assert_eq!(deployment.status, DeploymentStatus::Succeeded, "{agent}");
        let ran = runner.history();
        let reloads: Vec<_> = ran.iter().filter(|command| command.key == "deploy.reload").collect();
        assert_eq!(reloads.len(), 1, "{agent}");
        assert!(reloads[0].script.contains(asks), "{agent}: {}", reloads[0].script);
    }
    Ok(())
}

/// The kept release is checked before its trial, and the page offers to add what it lacks.
#[laravel::test]
async fn going_back_still_names_the_extensions_that_the_release_lacks(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site, releases) = shop(Runtime::Php, "0.16.0").await?;
    let runner = support::FakeRemote::new().install(&app);
    let lacks = "This release needs PHP extensions that PHP 8.5 on this server does not have: gmp, imagick.";
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured"),
    );
    runner.on_key("deploy.try_release", FakeResponse::exit(1).stderr(lacks));
    runner.on_key("deploy.after_trial", FakeResponse::ok().stdout("sokmo:tried=other"));
    let deployment = deployments::rollback(&site, &releases[1], Actor::User(&user)).await?;
    let (deployment, steps) = run(&app, &deployment).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert!(steps[0].output.contains("Visitors did not see this"));
    let page = app
        .get(format!("/deployments/{}", deployment.public_id))
        .acting_as(&user)
        .await;
    let cause = page.assert_ok().assert_inertia().page().props["cause"].clone();
    let names: Vec<_> = cause["extensions"]
        .as_array()
        .or_abort(500)?
        .iter()
        .map(|one| &one["name"])
        .collect();
    assert_eq!(names, ["gmp", "imagick"], "{cause}");
    Ok(())
}

/// Otherwise the engine would report its steps to rows that say something else.
#[laravel::test]
async fn a_deploy_whose_steps_cannot_be_saved_does_not_begin(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for back in [false, true] {
        let (user, site, releases) = shop(Runtime::Php, "0.15.0").await?;
        let runner = support::FakeRemote::new().install(&app);
        answers(&runner, "0.16.0", &releases[0].sha, PASSED);
        let deployment = if back {
            deployments::rollback(&site, &releases[1], Actor::User(&user)).await?
        } else {
            deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?
        };
        let queued: Vec<_> = rows(&deployment).await?.into_iter().map(|step| step.key).collect();
        on_agent(&site, "0.16.0").await?;
        let refuse = "ALTER TABLE deployment_steps ADD CONSTRAINT refused CHECK (key <> 'schedule_interrupt' OR status <> 'pending' OR command = '') NOT VALID";
        statement(refuse).await?;
        let (deployment, steps) = run(&app, &deployment).await?;
        statement("ALTER TABLE deployment_steps DROP CONSTRAINT refused").await?;
        assert_eq!(deployment.status, DeploymentStatus::Failed);
        assert!(steps[0].output.contains("did not begin"), "{}", steps[0].output);
        assert_eq!(keys(&steps), queued, "all or nothing");
        assert!(
            !runner
                .keys()
                .iter()
                .any(|key| key.starts_with("deploy.") && key != "deploy.cached"),
            "{:?}",
            runner.keys()
        );
        let after = Site::find_or_fail(site.id).await?;
        assert_eq!(
            (after.current_release_id, after.status),
            (Some(releases[0].id), SiteStatus::Up)
        );
    }
    Ok(())
}

async fn statement(sql: &'static str) -> laravel::Result<()> {
    laravel::db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

#[laravel::test]
async fn going_back_to_a_release_that_does_not_answer_changes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site, releases) = shop(Runtime::Php, "0.16.0").await?;
    let runner = support::FakeRemote::new().install(&app);
    answers(&runner, "0.16.0", &releases[0].sha, BROKEN);
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let deployment = deployments::rollback(&site, &releases[1], Actor::User(&user)).await?;
    let (deployment, steps) = run(&app, &deployment).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_eq!(deployment.restored_healthy, None);
    assert_eq!(keys(&steps)[0], "try_release");
    assert_eq!(steps[0].status, StepStatus::Failed);
    assert!(!runner.keys().contains(&"deploy.switch".to_owned()));
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(
        (after.current_release_id, after.status),
        (Some(releases[0].id), SiteStatus::Up)
    );
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("rollback") & AuditLog::result.eq("failed"))
            .exists()
            .await?
    );
    Ok(())
}

#[laravel::test]
async fn the_page_points_to_the_missing_key_before_the_trace(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site, releases) = shop(Runtime::Php, "0.16.0").await?;
    let runner = support::FakeRemote::new().install(&app);
    answers(&runner, "0.16.0", &releases[0].sha, PASSED);
    let output = include_str!("../fixtures/step-errors/php.txt");
    let mut failed = FakeResponse::exit(81).stdout("Checking MAIL_HOST");
    for line in output.lines() {
        failed = failed.stderr(line);
    }
    runner.on_key("deploy.migrate", failed);
    let deploy = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;
    let (deploy, _) = run(&app, &deploy).await?;
    let page = app
        .get(format!("/deployments/{}", deploy.public_id))
        .acting_as(&user)
        .await;
    let props = page.assert_ok().assert_inertia().page().props.clone();
    let errors: Vec<_> = props["log"]
        .as_array()
        .or_abort(500)?
        .iter()
        .filter(|line| line["kind"] == "err")
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["msg"], output.lines().next().unwrap());
    assert_eq!(props["cause"]["detail"], errors[0]["msg"]);
    assert_eq!(props["cause"]["error_line"], errors[0]["n"]);
    Ok(())
}
