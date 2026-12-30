use crate::support;
use app::jobs::RunDeployment;
use app::models::{Deployment, DeploymentStatus, Site, SiteStatus, StepStatus};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

fn long_checks() -> laravel::Application {
    app::testing::configure()
        .with_env("SOKMO_HEALTH_TIMEOUT", "9000")
        .create()
}

#[laravel::test(app = long_checks)]
async fn a_refused_switch_finishes_the_deploy_and_keeps_the_live_release(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = support::queued_deploy(&app).await?;
    let _queue = queue::fake();
    runner.on_key("deploy.migrate", FakeResponse::ok().stdout("Running migrations."));
    let id = deployment.id;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let run = Deployment::find_or_fail(id).await?;
    assert_eq!(run.status, DeploymentStatus::Failed);
    let steps = run
        .steps()
        .order_by(app::models::DeploymentStep::position)
        .get()
        .await?;
    let switch = steps.iter().find(|step| step.key == "switch").unwrap();
    assert_eq!(switch.status, StepStatus::Failed);
    assert!(
        switch.output.contains("migrations have already run") && switch.output.contains("to 900 seconds or less"),
        "{}",
        switch.output
    );
    assert!(
        !runner
            .keys()
            .iter()
            .any(|key| key == "deploy.switch" || key == "deploy.rollback")
    );
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[0].id));
    assert_eq!(after.status, SiteStatus::Up);
    Ok(())
}

#[laravel::test]
async fn waiting_in_the_queue_does_not_spend_the_deploy_time(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, releases, deployment, _) = support::queued_deploy(&app).await?;
    support::switch_from(&runner, &releases[0].sha);
    let _queue = queue::fake();
    app.travel((RunDeployment::TIMEOUT_MINUTES + 1).minutes());
    let id = deployment.id;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Succeeded);
    Ok(())
}

#[test]
fn the_job_keeps_the_previous_time_for_preparation_even_with_a_full_php_plan() {
    use sokmo_engine::{
        DeployOptions, DeployPlan, Release, Runtime, ServerTarget, SiteTarget, WebServer, php::PhpVersion,
    };
    use std::time::Duration;
    let server = ServerTarget {
        host: "203.0.113.10".into(),
        port: 22,
        user: "sokmo".into(),
        key_path: "/tmp/key".into(),
        web_server: WebServer::Caddy,
    };
    let site = SiteTarget {
        id: 1,
        database: "site_1".into(),
        domain: "example.com".into(),
        runtime: Runtime::Php,
        php: Some(PhpVersion::V8_5),
        php_settings: Default::default(),
        php_extensions: Default::default(),
        binary_name: "example-app".into(),
        user: "site_1".into(),
        base_dir: "/home/site_1/example-com".into(),
        port: 8001,
        health_path: "/up".into(),
        aliases: vec![],
        www_redirect: false,
        redirects: vec![],
        arrival: Default::default(),
        protection: Default::default(),
        workers: Default::default(),
    };
    let release = Release {
        sha: "abcdef123".into(),
        build_id: None,
        artifact_url: None,
        artifact_sha256: None,
    };
    let options = DeployOptions {
        ask_app: true,
        try_release: true,
        before_live: Some("true".into()),
        after_live: Some("true".into()),
        ..Default::default()
    };
    let rules = sokmo_engine::protection::apply(site.id, &site.protection).unwrap();
    let plan = DeployPlan::new(&server, site, release, options).unwrap();
    let previous = Duration::from_secs(95 * 60);
    let minutes = RunDeployment::TIMEOUT_MINUTES - RunDeployment::REPORT_MINUTES;
    let job = Duration::from_secs(minutes.cast_unsigned() * 60);
    let needed = previous
        + Duration::from_secs(app::actions::site_protection::TURN_MINUTES.cast_unsigned() * 60)
        + rules.ssh_time()
        + plan.switch_reserve();
    assert!(job >= needed, "the job allows {job:?} but the plan needs {needed:?}");
}

#[laravel::test(app = long_checks)]
async fn a_refused_manual_rollback_does_not_mark_the_live_release_unknown(app: Application) -> laravel::Result<()> {
    use app::actions::deployments::{self, Actor};
    let runner = support::FakeRemote::new().install(&app);
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    let deployment = deployments::rollback(&site, &releases[0], Actor::User(&user)).await?;
    let id = deployment.id;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let run = Deployment::find_or_fail(id).await?;
    assert_eq!(run.status, DeploymentStatus::Failed);
    assert_eq!(run.restored_healthy, None);
    assert!(!runner.keys().iter().any(|key| key == "deploy.switch"));
    assert_eq!(
        Site::find_or_fail(site.id).await?.current_release_id,
        Some(releases[1].id)
    );
    Ok(())
}

#[test]
fn a_setup_waits_longer_than_a_lost_deploy_holds_the_site() {
    use app::{actions::recovery::DEPLOY_LOST_AFTER_MINUTES, jobs::SetUpSite};
    use laravel::queue::Job;
    let tries = SetUpSite::options().tries.unwrap();
    let waits = i64::from(tries - 1) * SetUpSite::AGAIN_SECONDS;
    // The recovery looks every minute.
    assert!(waits >= (DEPLOY_LOST_AFTER_MINUTES + 2) * 60, "{waits} seconds");
}
