use crate::support;

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use app::actions;
use app::actions::deployments::Actor;
use app::jobs::{FetchFavicon, NoteDeployChanges, ReadLiveCode, ReadRelease, RunDeployment};
use app::models::{
    AuditLog, Backup, BackupKind, BackupRestore, BackupStatus, BackupTrigger, DaemonKind, DaemonStatus, Deployment,
    DeploymentStatus, DeploymentStep, ProtectionMode, Release, RestoreStatus, Server, ServerRole, Site, SiteStatus,
    StepStatus, Trigger, User,
};
use app::services::dns::Resolver;
use app::services::github::GitHub;
use app::services::remote::Remote;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::{Arrival, FakeHealth, FakeHealthChecker, FakeResponse, Network};
use sokmo_github::FakeHttpClient;

use crate::support::{queued_deploy, switch_from};

async fn steps(deployment: &Deployment) -> laravel::Result<Vec<DeploymentStep>> {
    deployment.steps().order_by(DeploymentStep::position).get().await
}

#[laravel::test]
async fn a_passing_deploy_switches_the_site_to_the_release(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (mut site, releases, deployment, http) = queued_deploy(&app).await?;
    support::seed_secrets(&mut site).await?;
    laravel::model::update!(site {
        environment_id: laravel::str::uuid()
    })
    .await?;
    switch_from(&runner, &releases[0].sha);
    runner.on_key(
        "deploy.migrate",
        FakeResponse::ok()
            .stdout(format!("Connecting with {} {}", support::SECRET, support::DATABASE_URL))
            .stdout("Migrated 2 migrations"),
    );

    let queue = queue::fake()
        .only::<FetchFavicon>()
        .only::<NoteDeployChanges>()
        .only::<ReadRelease>();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    let steps = steps(&deployment).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("applied"));

    let statuses: Vec<StepStatus> = steps.iter().map(|step| step.status).collect();
    let mut expected = vec![StepStatus::Ok; 7];
    expected.push(StepStatus::Skipped);
    assert_eq!(statuses, expected);
    assert!(steps[2].output.contains("Migrated 2 migrations"));
    assert!(steps[2].output.contains("Connecting with [redacted] [redacted]"));
    support::assert_no_secrets(&json!(steps));
    assert!(steps[6].output.contains("answered 200"));
    assert!(steps.iter().all(|step| step.duration_ms.is_some()));
    // Steps that ran keep when they started and ended; the skipped one has neither.
    assert!(
        steps[..7]
            .iter()
            .all(|step| step.started_at.is_some() && step.finished_at.is_some())
    );
    assert!(steps[7].started_at.is_none() && steps[7].finished_at.is_none());

    // The signed URL reaches the server's script, but never the stored command.
    assert!(steps[0].command.contains("?…"), "{}", steps[0].command);
    assert!(
        steps
            .iter()
            .all(|step| !step.command.contains("very-secret") && !step.output.contains("very-secret"))
    );
    let history = runner.history();
    let download_input = String::from_utf8(history[1].stdin.clone().unwrap_or_default()).unwrap_or_default();
    assert!(download_input.contains("very-secret"));
    assert!(!history[1].script.contains("very-secret"));
    assert_eq!(
        runner.keys(),
        [
            "deploy.cached",
            "deploy.download",
            "deploy.link_shared",
            "deploy.migrate",
            "deploy.switch",
            "deploy.restart",
            "deploy.schedule_interrupt",
            "deploy.prune",
            "site.status",
            "site.releases",
            "site.app_key",
        ]
    );
    assert!(
        history[1]
            .script
            .contains(&format!("/home/site_{}/{}", site.id, site.slug))
    );

    // The installation token was scoped to the site's repository and reading artifacts.
    let requests = http.requests();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].url.ends_with("/app/installations/77/access_tokens"));
    assert!(requests[1].url.contains("/actions/runs/555/artifacts"));

    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(deployment.release_id));
    assert_eq!(after.status, SiteStatus::Up);
    let release = Release::find_or_fail(deployment.release_id).await?;
    assert_eq!(release.github_artifact_id, Some(9001));
    app.assert_database_has(
        "audit_logs",
        json!({ "actor_type": "sokmo", "actor_name": "Sokmo", "action": "deploy", "result": "succeeded" }),
    )
    .await;

    queue.assert_pushed_times::<FetchFavicon>(1);
    queue.assert_pushed_times::<ReadRelease>(1);
    queue.assert_pushed_where::<NoteDeployChanges>(|job| job.deployment_id == deployment.id);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_failed_health_check_rolls_the_site_back(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    switch_from(&runner, &releases[0].sha);

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::RolledBack);

    let steps = steps(&deployment).await?;
    let statuses: Vec<StepStatus> = steps.iter().map(|step| step.status).collect();
    let mut expected = vec![StepStatus::Ok; 6];
    assert_eq!(deployment.restored_healthy, Some(false));
    expected.extend([StepStatus::Failed, StepStatus::Failed]);
    assert_eq!(statuses, expected);
    assert!(steps[6].output.contains("answered 500"));
    // The restored release answers 500 too, so the site is down, and the log says so.
    assert!(
        steps[7].output.contains("the check of the restored release failed"),
        "{}",
        steps[7].output
    );
    assert!(
        runner
            .history()
            .iter()
            .rev()
            .find(|command| command.key == "deploy.rollback")
            .is_some_and(|command| command.script.contains(&releases[0].sha))
    );

    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[0].id));
    assert_eq!(after.status, SiteStatus::Down);
    assert!(
        AuditLog::query()
            .filter(AuditLog::actor_name.eq("Sokmo") & AuditLog::result.eq("rolled_back"))
            .exists()
            .await?
    );

    Ok(())
}

/// The deploy starts the app with the `.env` that a save brought to the server. One that never came there is
/// not in use after a deploy either.
/// The regular check asks for the releases of a site once an hour.
#[laravel::test]
async fn a_deploy_without_its_own_list_of_releases_does_not_wait_for_the_hour(app: Application) -> laravel::Result<()> {
    for (whole, waits) in [(true, true), (false, false)] {
        let runner = support::FakeRemote::new().install(&app);
        let (site, _, deployment, _) = queued_deploy(&app).await?;
        if whole {
            runner.on_key("site.releases", FakeResponse::ok().stdout("end"));
        } else {
            runner.on_key("site.releases", FakeResponse::exit(255));
        }
        let hour = format!("site:{}:releases-read", site.id);
        laravel::cache::put(&hour, true, 55.minutes()).await?;
        let _queue = queue::fake()
            .only::<FetchFavicon>()
            .only::<NoteDeployChanges>()
            .only::<ReadRelease>();
        app.job(RunDeployment { deployment }).await.assert_succeeded();
        assert_eq!(laravel::cache::has(&hour).await?, waits);
    }
    Ok(())
}

#[laravel::test]
async fn a_deploy_puts_a_saved_environment_in_use(app: Application) -> laravel::Result<()> {
    for (error, before) in [(None, None), (Some("Could not connect."), Some("OLD_KEY=old\n"))] {
        let runner = support::FakeRemote::new().install(&app);
        let (mut site, releases, deployment, _) = queued_deploy(&app).await?;
        update!(site {
            environment: "APP_KEY=kept\n",
            environment_id: laravel::str::uuid(),
            environment_changes: vec!["OLD_KEY".to_owned()],
            environment_before: Some("OLD_KEY=old\n"),
            environment_error: error,
        })
        .await?;
        switch_from(&runner, &releases[0].sha);
        let _queue = queue::fake();
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();
        let deployment = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(deployment.status, DeploymentStatus::Succeeded);
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(site.environment_before.as_deref().map(String::as_str), before);
    }
    Ok(())
}

#[laravel::test]
async fn a_failed_migration_leaves_the_live_release_alone(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    runner.on_key(
        "deploy.migrate",
        FakeResponse::exit(1).stderr("SQLSTATE[42P01]: relation \"users\" does not exist"),
    );

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let steps = steps(&deployment).await?;
    assert_eq!(steps[2].status, StepStatus::Failed);
    assert!(steps[2].output.contains("SQLSTATE[42P01]"));
    assert!(steps[3..].iter().all(|step| step.status == StepStatus::Skipped));
    assert!(!runner.keys().contains(&"deploy.switch".to_owned()));

    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[0].id));
    assert_eq!(after.status, SiteStatus::Up);

    Ok(())
}

#[laravel::test]
async fn a_release_without_a_build_or_local_copy_fails_before_switching(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, r#"{"total_count":0,"artifacts":[]}"#);
    app.swap(GitHub::fake(http));
    let deployment = actions::deployments::deploy(&site, &releases[0], Trigger::Manual, Actor::User(&user)).await?;

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let steps = steps(&deployment).await?;
    assert_eq!(steps[0].status, StepStatus::Failed);
    assert!(
        steps[0].output.contains("Sokmo has no build for"),
        "{}",
        steps[0].output
    );
    assert!(steps[1..].iter().all(|step| step.status == StepStatus::Skipped));
    assert_eq!(runner.keys(), ["deploy.cached"]);

    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[1].id));
    assert_eq!(after.status, SiteStatus::Up);

    // The download never ran a command, so the log starts with its error, not an empty `$ ` line.
    let page = app
        .get(format!("/deployments/{}", deployment.public_id))
        .acting_as(&user)
        .await;
    let log = page.assert_ok().assert_inertia().page().props["log"].clone();
    let messages: Vec<&str> = log
        .as_array()
        .or_abort(500)?
        .iter()
        .filter_map(|line| line["msg"].as_str())
        .collect();
    assert!(messages.iter().all(|msg| msg.trim() != "$"), "{messages:?}");
    assert!(messages[0].contains("Sokmo has no build for"), "{messages:?}");

    Ok(())
}

#[laravel::test]
async fn an_unreachable_server_fails_the_deploy_with_the_reason(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new()
        .refusing("ssh: connect to host 203.0.113.10 port 22: Connection refused")
        .install(&app);
    let (_, _, deployment, _) = queued_deploy(&app).await?;

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let first = steps(&deployment).await?.remove(0);
    assert!(first.output.contains("Connection refused"));

    Ok(())
}

#[laravel::test]
async fn a_deploy_never_migrates_while_the_databases_change_places(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, _, deployment, _) = queued_deploy(&app).await?;
    databases_change_places(&site).await?;

    run_for_minutes(&app, &deployment).await;

    assert!(runner.keys().is_empty(), "{:?}", runner.keys());
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let first = steps(&deployment).await?.remove(0);
    assert!(
        first.output.contains("is being switched. Try again"),
        "{}",
        first.output
    );
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);
    Ok(())
}

#[laravel::test]
async fn a_deploy_does_not_wait_for_a_switch_that_takes_too_long(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, _, deployment, _) = queued_deploy(&app).await?;
    let mut restore = databases_change_places(&site).await?;
    let sent_at = laravel::now().minus(2.hours());
    update!(restore { sent_at }).await?;

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    assert!(runner.keys().is_empty(), "{:?}", runner.keys());
    let first = steps(&deployment).await?.remove(0);
    assert!(first.output.contains("Check PostgreSQL"), "{}", first.output);
    Ok(())
}

#[laravel::test]
async fn a_rollback_goes_on_while_the_databases_change_places(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    switch_from(&runner, &releases[1].sha);
    laravel::model::create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &releases[0],
        actor: "Test",
        trigger: Trigger::Manual,
        status: DeploymentStatus::Succeeded
    })
    .await?;
    databases_change_places(&site).await?;
    let deployment = actions::deployments::rollback(&site, &releases[0], Actor::User(&user)).await?;

    run_for_minutes(&app, &deployment).await;

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert!(
        runner.keys().contains(&"deploy.switch".to_owned()),
        "{:?}",
        runner.keys()
    );
    assert!(!runner.keys().contains(&"deploy.migrate".to_owned()));
    Ok(())
}

async fn databases_change_places(site: &Site) -> laravel::Result<BackupRestore> {
    laravel::model::create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored_20261223_040506",
        actor: "Test",
        status: RestoreStatus::Switching,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 4096,
    })
    .await
}

/// Runs it to its end. The minutes that it waits for a switch pass here at once.
async fn run_for_minutes(app: &Application, deployment: &Deployment) {
    let run = app.job(RunDeployment {
        deployment: deployment.clone(),
    });
    let clock = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        app.travel(3.minutes());
    };
    let (ran, ()) = tokio::join!(run.into_future(), clock);
    ran.assert_succeeded();
}

/// The site keeps its database on `db-1`, where a backup of it runs.
async fn backed_up_elsewhere(site: &mut Site) -> laravel::Result<(Server, Backup)> {
    let mut host = Server::factory()
        .create()
        .team_id(site.team_id)
        .role(ServerRole::Database)
        .name("db-1")
        .await?;
    laravel::model::update!(host {
        ssh_user: "sokmo",
        agent_private_key: "the fake never reads it",
    })
    .await?;
    laravel::model::update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
    })
    .await?;
    let backup = laravel::model::create!(Backup {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(host.id),
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        actor: "The schedule",
        status: BackupStatus::Running,
        public_key: "age1example",
        trigger: BackupTrigger::Schedule,
        job_id: Some(laravel::str::uuid7()),
        started_at: Some(laravel::now().timestamp()),
    })
    .await?;
    Ok((host, backup))
}

#[laravel::test]
async fn a_deploy_ends_when_it_cannot_stop_the_backup(app: Application) -> laravel::Result<()> {
    let (mut site, releases, deployment, _) = queued_deploy(&app).await?;
    let (host, backup) = backed_up_elsewhere(&mut site).await?;
    let mut remote = support::FakeRemote::new();
    remote.away = Some(host.id);
    let runner = remote.install(&app);
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let ran: Vec<_> = runner
        .keys()
        .into_iter()
        .filter(|key| key.starts_with("deploy."))
        .collect();
    assert!(ran.is_empty(), "{ran:?}");
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let first = steps(&deployment).await?.remove(0);
    assert!(
        first.output.contains("could not stop the backup on db-1"),
        "{}",
        first.output
    );
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Running);

    // A rollback runs no migrations, so nothing holds it up.
    let _queue = queue::fake();
    switch_from(&runner, &releases[0].sha);
    let back = laravel::model::create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &releases[1],
        actor: "Test",
        trigger: Trigger::Manual,
        status: DeploymentStatus::Queued,
    })
    .await?;
    laravel::model::create!(back.steps() {
        position: 1i16,
        key: "switch",
        label: "Switch to the chosen release",
        command: "",
    })
    .await?;
    app.job(RunDeployment {
        deployment: back.clone(),
    })
    .await
    .assert_succeeded();
    assert_eq!(
        Deployment::find_or_fail(back.id).await?.status,
        DeploymentStatus::Succeeded
    );
    Ok(())
}

#[laravel::test]
async fn a_backup_that_only_waits_for_storage_ends_no_deploy(app: Application) -> laravel::Result<()> {
    let (mut site, releases, deployment, _) = queued_deploy(&app).await?;
    let (host, mut backup) = backed_up_elsewhere(&mut site).await?;
    laravel::model::update!(backup {
        job_ended_at: Some(laravel::now().timestamp())
    })
    .await?;
    let mut remote = support::FakeRemote::new();
    remote.away = Some(host.id);
    let runner = remote.install(&app);
    switch_from(&runner, &releases[0].sha);
    let _queue = queue::fake();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::Succeeded
    );
    Ok(())
}

#[laravel::test]
async fn a_deploy_goes_on_once_the_backup_is_stopped(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (mut site, releases, deployment, _) = queued_deploy(&app).await?;
    let (_, backup) = backed_up_elsewhere(&mut site).await?;
    runner.on_key("job.stop", support::backups::job(&backup, "stopped", 5, "null"));
    switch_from(&runner, &releases[0].sha);
    let _queue = queue::fake();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Stopped);
    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::Succeeded
    );
    assert!(runner.keys().contains(&"deploy.migrate".to_owned()));
    Ok(())
}

#[laravel::test]
async fn rolling_back_runs_the_engines_rollback_plan(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok()
            .stdout(format!("sokmo:previous={}", releases[1].sha))
            .stdout("sokmo:switched"),
    );
    laravel::model::create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &releases[0],
        actor: "Test",
        trigger: Trigger::Manual,
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let deployment = actions::deployments::rollback(&site, &releases[0], Actor::User(&user)).await?;

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert_eq!(deployment.restored_healthy, Some(true));
    assert_eq!(
        runner.keys(),
        [
            "deploy.cached",
            "deploy.switch",
            "deploy.restart",
            "deploy.schedule_interrupt",
            "deploy.prune",
            "site.status",
            "site.releases",
            "site.app_key"
        ]
    );
    assert!(
        steps(&deployment)
            .await?
            .iter()
            .all(|step| step.status == StepStatus::Ok)
    );
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[0].id));

    queue.assert_pushed_where::<FetchFavicon>(|job| job.site_id == site.id);
    Ok(())
}

#[laravel::test]
async fn only_a_run_that_fetches_no_release_is_a_rollback(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let mut deploy = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    assert!(!actions::deployments::is_rollback(&steps(&deploy).await?));

    update!(deploy {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let rollback = actions::deployments::rollback(&site, &releases[0], Actor::GitHub).await?;
    assert!(actions::deployments::is_rollback(&steps(&rollback).await?));

    assert!(
        !actions::deployments::is_rollback(&[]),
        "no steps say nothing about a rollback"
    );
    Ok(())
}

#[laravel::test]
async fn a_rollback_that_never_began_can_be_tried_again(app: Application) -> laravel::Result<()> {
    // SSH says only with the first command that the server is not there.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "deploy.cached",
        FakeResponse::exit(255).stderr("ssh: connect to host 203.0.113.10 port 22: Connection timed out"),
    );
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    laravel::model::create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &releases[0],
        actor: "Test",
        trigger: Trigger::Manual,
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let first = actions::deployments::rollback(&site, &releases[0], Actor::User(&user)).await?;
    app.job(RunDeployment {
        deployment: first.clone(),
    })
    .await
    .assert_succeeded();
    let first = Deployment::find_or_fail(first.id).await?;
    assert_eq!(first.status, DeploymentStatus::Failed);
    assert_eq!(runner.keys(), ["deploy.cached"]);
    let left = steps(&first).await?;
    assert!(left.iter().all(|step| step.started_at.is_none()));
    assert_eq!(
        left[0].output,
        "[Sokmo] The server did not answer, so nothing was changed. \
         ssh: connect to host 203.0.113.10 port 22: Connection timed out\n"
    );

    let choices = actions::deployments::rollback_choices(&site).await?;
    assert_eq!(choices.iter().map(|r| r.id).collect::<Vec<_>>(), [releases[0].id]);
    let again = actions::deployments::rollback(&site, &releases[0], Actor::User(&user)).await?;

    // Once a command of it ran, its end counts.
    for mut step in steps(&again).await? {
        let first = step.position == 1;
        update!(step {
            status: if first { StepStatus::Failed } else { StepStatus::Skipped },
            started_at: first.then(laravel::now),
            duration_ms: 0
        })
        .await?;
    }
    assert!(actions::deployments::rollback_choices(&site).await?.is_empty());

    // An old row of a worker that was lost has neither a start nor a duration.
    let mut lost = steps(&again).await?.remove(0);
    update!(lost {
        started_at: None::<laravel::time::Timestamp>,
        duration_ms: None::<i32>
    })
    .await?;
    let mut again = again;
    update!(again {
        status: DeploymentStatus::Failed,
        started_at: laravel::now()
    })
    .await?;
    assert!(actions::deployments::rollback_choices(&site).await?.is_empty());
    Ok(())
}

/// Another code is live then, and nobody knows yet which pages it has itself.
#[laravel::test]
async fn a_rollback_has_the_code_of_a_protected_site_read(app: Application) -> laravel::Result<()> {
    for mode in [ProtectionMode::Off, ProtectionMode::On] {
        let runner = support::FakeRemote::new().install(&app);
        let queue = queue::fake();
        let (user, team) = support::owner().await?;
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        update!(site { protection_mode: mode }).await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            ssh_user: "sokmo",
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: "0.16.0",
        })
        .await?;
        let version = FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured");
        runner.on_key("agent.version", version);
        runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
        switch_from(&runner, &releases[1].sha);
        let deployment = actions::deployments::rollback(&site, &releases[0], Actor::User(&user)).await?;
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();
        let deployment = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(deployment.status, DeploymentStatus::Succeeded);
        let times = usize::from(mode == ProtectionMode::On);
        queue.assert_pushed_times::<ReadLiveCode>(times);
        queue.assert_not_pushed::<ReadRelease>();
    }
    Ok(())
}

#[laravel::test]
async fn a_deployment_runs_only_once(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (_, releases, deployment, _) = queued_deploy(&app).await?;
    switch_from(&runner, &releases[0].sha);

    let queue = queue::fake().only::<FetchFavicon>();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    assert_eq!(runner.keys().len(), 11);

    queue.assert_pushed_times::<FetchFavicon>(1);
    Ok(())
}

#[laravel::test]
async fn a_deploy_records_what_the_units_are_running_afterwards(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    switch_from(&runner, &releases[0].sha);
    for kind in DaemonKind::ALL {
        laravel::model::create!(site.daemons() { kind, unit_name: kind.unit_name(&site.slug) }).await?;
    }
    let workers = usize::try_from(site.workers).unwrap_or(0);
    let mut states = vec!["active"; 1 + workers];
    if let Some(last) = states.last_mut().filter(|_| workers > 0) {
        *last = "failed";
    }
    states.push("active");
    let answer = states
        .iter()
        .fold(FakeResponse::ok(), |answer, state| answer.stdout(*state));
    runner.on_key("site.status", answer.stderr("host name warning"));

    let queue = queue::fake().only::<FetchFavicon>();
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let daemons = site.daemons().get().await?;
    let status = |kind| {
        daemons
            .iter()
            .find(|daemon| daemon.kind == kind)
            .map(|daemon| daemon.status)
    };
    assert_eq!(status(DaemonKind::Web), Some(DaemonStatus::Active));
    assert_eq!(
        status(DaemonKind::Worker),
        Some(if workers > 0 {
            DaemonStatus::Failed
        } else {
            DaemonStatus::Inactive
        })
    );
    assert_eq!(status(DaemonKind::Scheduler), Some(DaemonStatus::Active));

    queue.assert_pushed_times::<FetchFavicon>(1);
    Ok(())
}

#[laravel::test]
async fn a_server_problem_keeps_the_new_release_and_stores_only_findings(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    switch_from(&runner, &releases[0].sha);
    let mut server = app::models::Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("agent@test")?;
    laravel::model::update!(server {
        ssh_user: "sokmo",
        agent_private_key: keys.private_key
    })
    .await?;
    runner.on_key("deploy.restart", FakeResponse::exit(1));
    let report = include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json")
        .replace("[]", r#"["private-data: No space left on device"]"#);
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(report));
    // The app did not restart, so the panel asks the server what is live.
    runner.on_key(
        "site.current",
        FakeResponse::ok().stdout(format!("releases/{}", releases[1].folder())),
    );

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_eq!(deployment.cause.as_deref(), Some("server"));
    assert_eq!(deployment.restored_healthy, None);
    assert_eq!(
        deployment.findings.as_ref().or_abort(500)?[0].message,
        "The disk is full"
    );
    let steps = steps(&deployment).await?;
    assert_eq!(steps[7].status, StepStatus::Skipped);
    assert!(steps[7].output.contains("The server has a problem"));
    assert!(steps.iter().all(|step| !step.output.contains("private-data")));
    assert!(!runner.keys().contains(&"deploy.rollback".to_owned()));
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[1].id));
    assert_eq!(after.status, SiteStatus::Down);
    Ok(())
}

/// Nothing was switched, so the site goes on as before, and the page and the alert name the disk once.
#[laravel::test]
async fn a_full_disk_during_the_download_is_named_and_the_site_stays_up(app: Application) -> laravel::Result<()> {
    use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};

    const FULL: &str = "The disk of the server is full. Free some space, then deploy again.";
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    let _queue = queue::fake();
    let user = User::query().first_or_fail().await?;
    create!(Channel {
        team_id: site.team_id,
        kind: ChannelKind::Slack,
        name: "deploys",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack {
            url: "https://hooks.slack.com/services/T0/B0/deploys".into(),
        }),
        events: vec![EventType::DeployFailed],
    })
    .await?;
    runner.on_key(
        "deploy.download",
        FakeResponse::exit(1)
            .stderr("head: error writing 'standard output': No space left on device")
            .stderr("A part of the artifact download failed. Try the deploy again."),
    );
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_eq!(deployment.cause.as_deref(), Some("server"));
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[0].id));
    assert_eq!(after.status, SiteStatus::Up);
    let first = steps(&deployment).await?.remove(0);
    assert!(first.output.ends_with(&format!("[Sokmo] {FULL}\n")), "{}", first.output);

    let page = app
        .get(format!("/deployments/{}", deployment.public_id))
        .acting_as(&user)
        .await;
    let props = page.assert_ok().assert_inertia().page().props.clone();
    let marked: Vec<_> = props["log"]
        .as_array()
        .or_abort(500)?
        .iter()
        .filter(|line| line["kind"] == "err")
        .filter_map(|line| line["msg"].as_str())
        .collect();
    assert_eq!(
        marked,
        ["head: error writing 'standard output': No space left on device"]
    );

    let sent = Delivery::query().get().await?;
    let message = &sent.first().or_abort(500)?.message;
    assert_eq!(
        message.text.matches("The disk of the server is full").count(),
        1,
        "{}",
        message.text
    );
    assert!(
        message
            .text
            .starts_with("The step \"Download the release\" failed. The release that was live before is still live."),
        "{}",
        message.text
    );
    assert!(message.text.ends_with(FULL), "{}", message.text);
    assert!(!message.text.contains("rolled back") && !message.text.contains("Try the deploy again"));
    Ok(())
}

/// PostgreSQL on this server matters only to a site that has its data there.
#[laravel::test(app = support::single_health_attempt)]
async fn a_postgresql_that_the_site_does_not_use_keeps_no_broken_release(app: Application) -> laravel::Result<()> {
    let stopped = include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json")
        .replace(r#""postgres": {"active":true"#, r#""postgres": {"active":false"#);
    assert!(stopped.contains(r#""active":false"#));
    for (database, goes_back) in [("server", true), ("file", true), ("none", true), ("local", false)] {
        let runner = support::FakeRemote::new()
            .with_health(FakeHealthChecker::new([
                FakeHealth::Status(500),
                FakeHealth::Status(200),
            ]))
            .install(&app);
        let (mut site, releases, deployment, _) = queued_deploy(&app).await?;
        switch_from(&runner, &releases[0].sha);
        let database_kind = if database == "file" { "sqlite" } else { "postgresql" };
        laravel::model::update!(site {
            database,
            database_kind
        })
        .await?;
        let mut server = app::models::Server::find_or_fail(site.server_id).await?;
        let keys = app::services::ssh_keys::generate("agent@test")?;
        laravel::model::update!(server {
            ssh_user: "sokmo",
            agent_private_key: keys.private_key,
            agent_version: "0.12.0",
        })
        .await?;
        runner.on_key("site.diagnose", FakeResponse::ok().stdout(stopped.as_str()));
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();

        let deployment = Deployment::find_or_fail(deployment.id).await?;
        let (status, cause) = if goes_back {
            (DeploymentStatus::RolledBack, None)
        } else {
            (DeploymentStatus::Failed, Some("server"))
        };
        assert_eq!(deployment.status, status, "{database}");
        assert_eq!(deployment.cause.as_deref(), cause, "{database}");
        if goes_back {
            assert_eq!(
                deployment.findings.as_ref().or_abort(500)?[0].message,
                "The public address answered 500"
            );
            assert!(!deployment.has_worked());
        }
        let said = json!(deployment.findings).to_string();
        assert_eq!(
            said.contains("PostgreSQL is not running"),
            !goes_back,
            "{database} {said}"
        );
        assert_eq!(runner.keys().contains(&"deploy.rollback".to_owned()), goes_back);
    }
    Ok(())
}

#[laravel::test]
async fn a_healthy_restore_marks_the_previous_release_up(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    switch_from(&runner, &releases[0].sha);
    runner.on_key("deploy.restart", FakeResponse::exit(1));
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.cause.as_deref(), Some("app"));
    assert_eq!(deployment.restored_healthy, Some(true));
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, Some(releases[0].id));
    assert_eq!(after.status, SiteStatus::Up);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_manual_rollback_that_switches_but_fails_health_keeps_the_target_down(
    app: Application,
) -> laravel::Result<()> {
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    switch_from(&runner, &releases[1].sha);
    laravel::model::create!(Deployment {
        team_id: team.id,
        site: &site,
        release: &releases[0],
        actor: "Test",
        trigger: Trigger::Manual,
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let deployment = actions::deployments::rollback(&site, &releases[0], Actor::User(&owner)).await?;
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();

    let run = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(run.status, DeploymentStatus::Failed);
    assert_eq!(run.restored_healthy, Some(false));
    let steps = steps(&run).await?;
    assert_eq!(steps[0].status, StepStatus::Ok);
    assert_eq!(steps[3].status, StepStatus::Failed);
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.status, SiteStatus::Down);
    assert_eq!(saved.current_release_id, Some(releases[0].id));
    Ok(())
}

#[laravel::test]
async fn a_running_deploy_blocks_its_site_and_agent_switch_but_not_another_site(
    app: Application,
) -> laravel::Result<()> {
    use app::actions::deployments::SiteBusy;
    use app::jobs::SwitchServerAgent;
    use app::models::{Server, Team};
    use laravel::model::update;

    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("deploy.migrate");
    let runner = remote.install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    let _queue = queue::fake();
    let mut server = Server::find_or_fail(site.server_id).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let other = Site::factory()
        .recycle(&team)
        .recycle(&server)
        .create()
        .port(site.port + 1)
        .await?;
    assert_eq!(other.server_id, site.server_id);
    let target = Release::factory()
        .for_(Release::site, &other)
        .create()
        .kept_position(1i32)
        .await?;
    support::deployed(&other, &target, DeploymentStatus::Succeeded).await?;
    let first = app
        .job(RunDeployment {
            deployment: deployment.clone(),
        })
        .into_future();
    // Both keep running: a deploy that is not polled can hold the test's only connection.
    let meanwhile = Box::pin(async {
        pause.started.notified().await;
        let duplicate = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await;
        assert!(duplicate.is_err_and(|error| error.is::<SiteBusy>()));
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();
        update!(server {
            switching_agent: true,
            ssh_public_key: Some("ssh-ed25519 example")
        })
        .await?;
        app.job(SwitchServerAgent::new(server.clone())).await.assert_succeeded();
        let saved = Server::find_or_fail(server.id).await?;
        assert!(saved.agent_error.unwrap().contains("deployments"));
        assert!(!runner.keys().contains(&"provision.agent".to_owned()));

        switch_from(&runner, &releases[0].sha);
        let second = actions::deployments::rollback(&other, &target, Actor::Agent("example")).await?;
        app.job(RunDeployment {
            deployment: second.clone(),
        })
        .await
        .assert_succeeded();
        assert_eq!(
            Deployment::find_or_fail(second.id).await?.status,
            DeploymentStatus::Succeeded
        );
        assert_eq!(
            Deployment::find_or_fail(deployment.id).await?.status,
            DeploymentStatus::Running
        );
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(())
    });
    let (first, meanwhile) = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        tokio::join!(first, meanwhile)
    })
    .await?;
    meanwhile?;
    first.assert_succeeded();
    assert_eq!(
        Deployment::find_or_fail(deployment.id).await?.status,
        DeploymentStatus::Succeeded
    );
    Ok(())
}

#[laravel::test]
async fn a_deploy_and_rollback_record_the_servers_exact_folders_in_marker_order(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 7).await?;
    let legacy = &releases[0];
    let mut first = support::rebuild(&site, legacy, 41).await?;
    laravel::model::update!(first { kept_position: 2i32 }).await?;
    for release in [legacy, &first, &releases[5]] {
        laravel::model::create!(Deployment {
            team_id: team.id,
            site: &site,
            release,
            trigger: Trigger::Manual,
            actor: "Test",
            status: DeploymentStatus::Succeeded
        })
        .await?;
    }

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("deploy.cached", FakeResponse::ok().stdout("cached"));
    runner.on_key(
        "site.releases",
        FakeResponse::ok()
            .stdout(legacy.folder())
            .stdout(first.folder())
            .stdout(releases[6].folder())
            .stdout("end"),
    );
    let deployment = actions::deployments::deploy(&site, legacy, Trigger::Manual, Actor::User(&owner)).await?;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.current_release_id, Some(legacy.id));
    assert!(
        runner
            .history()
            .iter()
            .any(|cmd| cmd.key == "deploy.download" && cmd.stdin.is_none())
    );
    assert_eq!(Release::find_or_fail(legacy.id).await?.github_artifact_id, None);
    assert_eq!(Release::find_or_fail(releases[5].id).await?.kept_position, None);
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("releases_kept", 3)
        .equals("rollback_target.release_id", first.id);

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "site.releases",
        FakeResponse::ok()
            .stdout(first.folder())
            .stdout(legacy.folder())
            .stdout("end"),
    );
    let deployment = actions::deployments::rollback(&site, &first, Actor::User(&owner)).await?;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.current_release_id, Some(first.id));
    let history = runner.history();
    let switch = history.iter().find(|command| command.key == "deploy.switch").unwrap();
    assert!(switch.script.contains(&first.folder()));
    assert_eq!(actions::releases::kept(&site).await?.len(), 2);
    // A second rollback must not return to the release the first one left.
    assert!(actions::deployments::rollback_target(&site).await?.is_none());

    let deployment = actions::deployments::deploy(&site, legacy, Trigger::Manual, Actor::User(&owner)).await?;
    runner.on_key("deploy.cached", FakeResponse::ok().stdout("cached"));
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    let deployment = actions::deployments::deploy(&site, &first, Trigger::Manual, Actor::User(&owner)).await?;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(
        actions::deployments::rollback_target(&site).await?.map(|r| r.id),
        Some(legacy.id)
    );
    Ok(())
}

#[laravel::test]
async fn an_automatic_restore_uses_the_exact_folder_reported_by_the_server(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    let restored = support::rebuild(&site, &releases[0], 42).await?;
    switch_from(&runner, &restored.folder());
    runner.on_key("deploy.restart", FakeResponse::exit(1));
    runner.on_key(
        "site.releases",
        FakeResponse::ok()
            .stdout(restored.folder())
            .stdout(releases[1].folder())
            .stdout("end"),
    );
    let id = deployment.id;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.current_release_id, Some(restored.id));
    assert_eq!(
        Deployment::find_or_fail(id).await?.previous_release_id,
        Some(restored.id)
    );
    assert_eq!(Release::find_or_fail(releases[0].id).await?.kept_position, None);
    Ok(())
}

#[laravel::test]
async fn a_deploy_shows_what_built_its_release_also_after_a_rollback(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let _queue = queue::fake();
    let (site, releases, deployment, _) = queued_deploy(&app).await?;
    let user = User::query().first_or_fail().await?;
    switch_from(&runner, &releases[0].sha);
    runner.on_key(
        "deploy.download",
        FakeResponse::ok().stdout("sokmo:built_with=Go 1.27.1"),
    );
    let page = async |path: String| app.get(&path).acting_as(&user).await;

    // Before the build is read, and for builds that do not say, nothing is shown.
    page(format!("/deployments/{}", deployment.public_id))
        .await
        .assert_inertia()
        .missing("deployment.built_with");

    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    page(format!("/deployments/{}", deployment.public_id))
        .await
        .assert_inertia()
        .equals("deployment.built_with", "Go 1.27.1")
        .equals("site.built_with", "Go 1.27.1");
    let steps = steps(&deployment).await?;
    assert!(!steps[0].output.contains("built_with"), "{}", steps[0].output);

    // The rollback names the version of the release it goes back to.
    let mut older = Release::find_or_fail(releases[0].id).await?;
    laravel::model::update!(older {
        built_with: "Go 1.26.9"
    })
    .await?;
    let site = Site::find_or_fail(site.id).await?;
    support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
    let back = actions::deployments::rollback(&site, &older, Actor::Agent("Test")).await?;
    page(format!("/deployments/{}", back.public_id))
        .await
        .assert_inertia()
        .equals("deployment.built_with", "Go 1.26.9")
        .equals("site.built_with", "Go 1.27.1");

    Ok(())
}

#[laravel::test]
async fn a_failed_deploy_still_shows_its_version_but_not_text_that_is_no_version(
    app: Application,
) -> laravel::Result<()> {
    for (said, stored) in [
        ("Rust 1.100.1", Some("Rust 1.100.1")),
        ("<img src=x onerror=alert(1)>", None),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        let (_, _, deployment, _) = queued_deploy(&app).await?;
        runner.on_key(
            "deploy.download",
            FakeResponse::ok().stdout(format!("sokmo:built_with={said}")),
        );
        runner.on_key("deploy.migrate", FakeResponse::exit(1));
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();

        let deployment = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(deployment.status, DeploymentStatus::Failed);
        let release = Release::find_or_fail(deployment.release_id).await?;
        assert_eq!(release.built_with.as_deref(), stored);
    }
    Ok(())
}

/// Setting up a server, or an update from its own terminal, does not tell the panel which agent it has now.
#[laravel::test]
async fn a_new_agent_is_used_also_when_the_panel_did_not_know_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for known in [None, Some("0.12.0")] {
        let runner = support::FakeRemote::new().install(&app);
        let (site, releases, deployment, _http) = queued_deploy(&app).await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            ssh_user: "sokmo",
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: known.map(str::to_owned),
        })
        .await?;
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout("500"));
        switch_from(&runner, &releases[0].sha);
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();
        let ended = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(ended.status, DeploymentStatus::RolledBack, "{known:?}");
        let server = Server::find_or_fail(server.id).await?;
        assert_eq!(server.agent_version.as_deref(), Some("0.15.0"));
    }
    Ok(())
}

/// Also when the panel knows it already: the version check is what ends it.
#[laravel::test]
async fn a_deploy_only_asks_an_agent_with_a_newer_protocol_for_its_version(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for known in [false, true] {
        let remote = support::FakeRemote::new();
        support::speaks(&remote.runner, 2);
        let (site, _, deployment, _http) = queued_deploy(&app).await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            ssh_user: "sokmo",
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
        })
        .await?;
        if known {
            let connection = remote.connect(&server).await?;
            actions::agent_updates::keep_current(&connection, &mut server).await?;
        }
        let runner = remote.install(&app);
        let before = runner.keys().len();
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();
        assert_eq!(runner.keys()[before..], ["agent.version"], "{known}");
        let ended = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(ended.status, DeploymentStatus::Failed);
        let said = &steps(&ended).await?[0].output;
        assert!(said.contains("is newer than this Sokmo. Update Sokmo"), "{said}");
    }
    Ok(())
}

#[laravel::test]
async fn the_server_hears_which_releases_never_worked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (site, releases, deployment, _http) = queued_deploy(&app).await?;
    let team = site.team().first_or_fail().await?;
    let (_, others) = support::site_with_releases(&team, 4).await?;
    for (release, status) in others.iter().zip([
        DeploymentStatus::Failed,
        DeploymentStatus::RolledBack,
        DeploymentStatus::Failed,
        DeploymentStatus::Failed,
    ]) {
        update!(Release::query().filter(Release::id.eq(release.id)) { site_id: site.id }).await?;
        support::deployed(&site, release, status).await?;
    }
    // It worked, and only its visitors did not come through.
    update!(Deployment::query().filter(Deployment::release_id.eq(others[3].id)) { cause: Some("domain") }).await?;
    // This one worked before.
    support::deployed(&site, &others[2], DeploymentStatus::Succeeded).await?;
    switch_from(&runner, &releases[0].sha);
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    let history = runner.history();
    let prune = history.iter().find(|command| command.key == "deploy.prune").unwrap();
    let named: Vec<bool> = others
        .iter()
        .map(|release| prune.script.contains(&release.sha))
        .collect();
    assert_eq!(named, [true, true, false, false]);
    Ok(())
}

struct LeadsTo(Vec<IpAddr>);

/// The DNS while somebody works on it: one answer after the other, and the last one stays. `None` is no answer.
struct Changes(Mutex<Vec<Option<Vec<IpAddr>>>>);

#[async_trait::async_trait]
impl Resolver for Changes {
    async fn addresses(&self, _: &str) -> laravel::Result<Vec<IpAddr>> {
        let mut answers = self.0.lock().unwrap();
        let answer = if answers.len() > 1 {
            answers.remove(0)
        } else {
            answers[0].clone()
        };
        answer.ok_or_else(|| laravel::Error::msg("the DNS server failed"))
    }
}

#[async_trait::async_trait]
impl Resolver for LeadsTo {
    async fn addresses(&self, _: &str) -> laravel::Result<Vec<IpAddr>> {
        Ok(self.0.clone())
    }
}

#[laravel::test]
async fn the_app_has_to_answer_on_its_own_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let old_server = IpAddr::from([198, 51, 100, 7]);
    for (agent, answer, asked, ends) in [
        ("0.12.0", "500", false, DeploymentStatus::Succeeded),
        ("0.15.0", "500", true, DeploymentStatus::RolledBack),
        ("0.15.0", "200", true, DeploymentStatus::Succeeded),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        app.swap_as(Arc::new(LeadsTo(vec![old_server])) as Arc<dyn Resolver>);
        let (site, releases, deployment, _http) = queued_deploy(&app).await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            ssh_user: "sokmo",
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: agent,
        })
        .await?;
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout(answer));
        switch_from(&runner, &releases[0].sha);
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();

        let deployment = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(deployment.status, ends, "{agent} {answer}");
        assert_eq!(runner.keys().contains(&"site.answer".to_owned()), asked, "{agent}");
        let health = &steps(&deployment).await?[6].output;
        assert_eq!(
            health.contains("so another server can answer there"),
            asked && answer == "200",
            "{health}"
        );
    }
    Ok(())
}

/// The app is fine, and only its domain leads somewhere else or nowhere.
#[laravel::test]
async fn a_deploy_whose_app_answered_names_the_domain_as_the_reason(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let here = IpAddr::from([203, 0, 113, 10]);
    let old_server = IpAddr::from([198, 51, 100, 7]);
    let cloudflare = IpAddr::from([104, 16, 0, 1]);
    let missing = || Some(vec![]);
    let own_proxy = Arrival::Proxies(vec![Network::parse("198.51.100.0/28").unwrap()]);
    let direct = Arrival::Direct;
    let ordinary = "The public address answered 502";
    // What the DNS says before the deploy and after its check failed, and what the public address did.
    for (arrival, says, public, reason) in [
        (&direct, vec![missing()], None, Some("has no DNS record yet")),
        (
            &direct,
            vec![Some(vec![old_server])],
            Some(404),
            Some("does not lead to this server"),
        ),
        (
            &direct,
            vec![Some(vec![here, old_server])],
            Some(404),
            Some("reach another server"),
        ),
        (
            &direct,
            vec![Some(vec![here]), missing()],
            None,
            Some("has no DNS record yet"),
        ),
        // The record was added while the deploy ran, or nobody can say it any more.
        (&direct, vec![missing(), Some(vec![here])], Some(502), None),
        (&direct, vec![missing(), None], Some(502), None),
        (&direct, vec![Some(vec![cloudflare])], Some(502), None),
        (&own_proxy, vec![Some(vec![old_server])], Some(502), None),
    ] {
        let told = format!("{arrival:?} {says:?} {public:?}");
        // Nothing is wrong with a record of Cloudflare or of the team's own proxy.
        let warns = *arrival == direct && says[0].as_ref().is_some_and(|found| found.contains(&old_server));
        let health = match public {
            Some(status) => FakeHealthChecker::always(status),
            None => FakeHealthChecker::new([FakeHealth::Error("dns error: no record found".into())]),
        };
        let runner = support::FakeRemote::new().with_health(health).install(&app);
        app.swap_as(Arc::new(Changes(Mutex::new(says))) as Arc<dyn Resolver>);
        let (mut site, _, deployment, _http) = queued_deploy(&app).await?;
        update!(site {
            current_release_id: None::<u64>,
            arrival: arrival.clone(),
        })
        .await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            ip_address: here,
            ssh_user: "sokmo",
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: "0.16.0",
        })
        .await?;
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured"),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
        runner.on_key(
            "site.diagnose",
            FakeResponse::ok().stdout(include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json")),
        );
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();

        let deployment = Deployment::find_or_fail(deployment.id).await?;
        assert_eq!(deployment.status, DeploymentStatus::Failed, "{told}");
        let health = &steps(&deployment).await?[6].output;
        assert_eq!(
            health.contains("so another server can answer there"),
            warns,
            "{told}: {health}"
        );
        let findings = json!(deployment.findings);
        assert_eq!(findings.as_array().map(Vec::len), Some(1), "{told}: {findings}");
        let message = findings[0]["message"].as_str().unwrap();
        let news = AuditLog::query()
            .filter(AuditLog::action.eq("deploy"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        let Some(reason) = reason else {
            assert_eq!(message, ordinary, "{told}");
            assert_eq!(deployment.cause, None, "{told}");
            assert!(!deployment.has_worked(), "{told}");
            continue;
        };
        let action = findings[0]["action"].as_str().unwrap();
        assert!(
            message.contains(reason) && message.contains(&site.domain),
            "{told}: {message}"
        );
        assert!(
            action.contains("The app itself answered on its server."),
            "{told}: {action}"
        );
        let named = if reason == "reach another server" {
            old_server
        } else {
            here
        };
        assert!(action.contains(&named.to_string()), "{told}: {action}");
        assert_eq!(deployment.cause, None, "the app is fine: {told}");
        let meta = json!(news.meta);
        assert!(
            meta["cause"].is_null() && meta["findings"] == findings,
            "{told}: {meta}"
        );
    }
    Ok(())
}

/// What a server says to one request: a status, and where it sends the visitor.
fn says(status: u16, to: &str) -> client::FakeHandler {
    let answer = client::response().status(status);
    match to {
        "" => answer.into(),
        to => answer.header("location", to).into(),
    }
}

/// Going back repairs neither a setting at Cloudflare nor a DNS record. Everything else rolls back as always.
#[laravel::test]
async fn a_release_stays_live_when_only_the_way_to_its_server_is_broken(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let here = IpAddr::from([203, 0, 113, 10]);
    let other = IpAddr::from([198, 51, 100, 7]);
    let cloudflare = IpAddr::from([104, 16, 0, 1]);
    // Where DNS leads, what the check got, and what the server itself says over HTTP and over HTTPS. `true`: the same
    // address again.
    for (case, leads, public, plain, secure, stays) in [
        (
            "circles",
            vec![cloudflare],
            (301, true),
            (301, true),
            (200, false),
            Some("too many redirects"),
        ),
        (
            "the app sends them",
            vec![cloudflare],
            (301, true),
            (301, true),
            (301, true),
            None,
        ),
        (
            "circles and a broken page",
            vec![cloudflare],
            (301, true),
            (301, true),
            (502, false),
            None,
        ),
        (
            "no certificate",
            vec![cloudflare],
            (525, false),
            (301, true),
            (0, false),
            Some("an error from Cloudflare"),
        ),
        (
            "an expired one",
            vec![cloudflare],
            (526, false),
            (301, true),
            (0, false),
            Some("an error from Cloudflare"),
        ),
        (
            "Cloudflare gets no answer",
            vec![cloudflare],
            (522, false),
            (301, true),
            (200, false),
            None,
        ),
        (
            "another server",
            vec![other],
            (404, false),
            (301, true),
            (200, false),
            Some("does not lead to this server"),
        ),
        (
            "some visitors",
            vec![here, other],
            (404, false),
            (301, true),
            (200, false),
            Some("reach another server"),
        ),
        (
            "another server, and none here",
            vec![other],
            (404, false),
            (301, true),
            (502, false),
            None,
        ),
        ("no record", vec![], (0, false), (301, true), (200, false), None),
        ("right", vec![here], (404, false), (301, true), (200, false), None),
    ] {
        let health = match public.0 {
            0 => FakeHealthChecker::new([FakeHealth::Error("no answer".into())]),
            status => FakeHealthChecker::always(status),
        };
        let runner = support::FakeRemote::new().with_health(health).install(&app);
        let through = leads == [cloudflare];
        app.swap_as(Arc::new(LeadsTo(leads)) as Arc<dyn Resolver>);
        let (site, releases, deployment, _github) = queued_deploy(&app).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        update!(server {
            ip_address: here,
            ssh_user: "sokmo",
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: "0.16.0",
        })
        .await?;
        let own = format!("https://{}{}", site.domain, site.health_path);
        let answer = |(status, again): (u16, bool)| match status {
            0 => client::failed_connection(),
            status => says(status, if again { &own } else { "" }),
        };
        let mut https = client::sequence();
        if through {
            https = https.push(answer(public));
        }
        let _http = client::fake()
            .prevent_stray_requests()
            .with(&format!("http://{}{}", site.domain, site.health_path), answer(plain))
            .with(&own, https.push(answer(secure)));
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured"),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
        runner.on_key(
            "site.diagnose",
            FakeResponse::ok().stdout(include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json")),
        );
        switch_from(&runner, &releases[0].sha);
        app.job(RunDeployment {
            deployment: deployment.clone(),
        })
        .await
        .assert_succeeded();

        let deployment = Deployment::find_or_fail(deployment.id).await?;
        let after = Site::find_or_fail(site.id).await?;
        let steps = steps(&deployment).await?;
        let back = runner.keys().contains(&"deploy.rollback".to_owned());
        let Some(reason) = stays else {
            assert_eq!(deployment.status, DeploymentStatus::RolledBack, "{case}");
            assert!(back && !deployment.out_of_reach(), "{case}");
            assert_eq!(after.current_release_id, Some(releases[0].id), "{case}");
            continue;
        };
        assert_eq!(deployment.status, DeploymentStatus::Failed, "{case}");
        assert_eq!(deployment.cause.as_deref(), Some("domain"), "{case}");
        assert_eq!(deployment.restored_healthy, None, "{case}");
        assert!(!back && !deployment.went_wrong(), "{case}");
        assert_eq!(after.current_release_id, Some(releases[1].id), "{case}");
        assert_eq!(after.status, SiteStatus::Down, "nobody sees it yet: {case}");
        // The log of the deploy, the finding, and the Diary with what the team is told.
        let log = &steps[7].output;
        assert_eq!(steps[7].status, StepStatus::Skipped, "{case}");
        assert!(log.contains("stays live") && log.contains(reason), "{case}: {log}");
        let findings = json!(deployment.findings);
        assert!(
            findings[0]["message"].as_str().unwrap().contains(reason),
            "{case}: {findings}"
        );
        let news = AuditLog::query()
            .filter(AuditLog::action.eq("deploy"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        assert_eq!(json!(news.meta)["cause"], "domain", "{case}");
        // It is a release like any other that worked: the next one can go back to it, and it to the one before.
        let mut site = after;
        for (live, other) in [(1, 0), (0, 1)] {
            update!(site {
                current_release: &releases[live]
            })
            .await?;
            let choices = actions::deployments::rollback_choices(&site).await?;
            let ids: Vec<_> = choices.iter().map(|choice| choice.id).collect();
            assert_eq!(ids, [releases[other].id], "{case}");
        }
    }
    Ok(())
}
