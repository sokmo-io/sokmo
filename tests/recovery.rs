mod support;

use app::actions;
use app::actions::deployments::{Actor, SiteBusy};
use app::actions::recovery::{self, Recovered};
use app::models::{
    AuditLog, Deployment, DeploymentStatus, DeploymentStep, ProvisionStep, Server, ServerStatus, SetupStatus, Site,
    SiteStatus, StepStatus, Trigger,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

/// A deploy whose job started `minutes` ago and is still marked running, with its first step running.
async fn running_deploy(site: &Site, minutes: i64) -> laravel::Result<Deployment> {
    let release = app::models::Release::find_or_fail(site.current_release_id.or_abort(500)?).await?;
    let mut deployment = actions::deployments::deploy(site, &release, Trigger::Push, Actor::GitHub).await?;
    update!(deployment {
        status: DeploymentStatus::Running,
        started_at: laravel::now().minus(minutes.minutes()),
    })
    .await?;
    let mut first = deployment
        .steps()
        .order_by(DeploymentStep::position)
        .first_or_fail()
        .await?;
    update!(first {
        status: StepStatus::Running,
        output: "Downloading the artifact\n",
    })
    .await?;
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        status: SiteStatus::Deploying
    })
    .await?;

    Ok(deployment)
}

#[laravel::test]
async fn a_deploy_lost_by_a_dead_worker_is_failed_and_unblocks_the_site(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let lost = running_deploy(&site, 50).await?;

    // While it is marked running, no other deploy can start.
    let blocked = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await;
    assert!(blocked.is_err_and(|error| error.is::<SiteBusy>()));

    let recovered = recovery::recover_lost_runs().await?;
    assert_eq!(recovered.deployments, 1);

    let lost = Deployment::find_or_fail(lost.id).await?;
    assert_eq!(lost.status, DeploymentStatus::Failed);
    assert!(lost.finished_at.is_some());
    let steps = lost.steps().order_by(DeploymentStep::position).get().await?;
    assert_eq!(steps[0].status, StepStatus::Failed);
    assert!(
        steps[0].output.contains("The panel stopped while this was running"),
        "{}",
        steps[0].output
    );
    assert!(steps[1..].iter().all(|step| step.status == StepStatus::Skipped));
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("deploy") & AuditLog::result.eq("failed") & AuditLog::actor_name.eq("Sokmo"))
            .exists()
            .await?
    );

    // The site can be deployed again.
    actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;

    Ok(())
}

#[laravel::test]
async fn a_deploy_within_its_time_limit_is_left_alone(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let running = running_deploy(&site, 30).await?;

    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    assert_eq!(
        Deployment::find_or_fail(running.id).await?.status,
        DeploymentStatus::Running
    );

    Ok(())
}

#[laravel::test]
async fn a_lost_site_setup_and_a_lost_provisioning_run_are_failed(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;

    let (site, _) = support::site_with_releases(&team, 0).await?;
    let mut setting_up = Site::find_or_fail(site.id).await?;
    update!(setting_up {
        setup_status: SetupStatus::Running
    })
    .await?;
    let fresh = Server::factory()
        .recycle(&team)
        .create()
        .name("sg-fresh")
        .status(ServerStatus::Provisioning)
        .await?;
    let provisioning = Server::factory()
        .recycle(&team)
        .create()
        .name("sg-lost")
        .status(ServerStatus::Provisioning)
        .await?;
    for (server, key) in [(&fresh, "connect"), (&provisioning, "packages")] {
        create!(ProvisionStep {
            server_id: server.id,
            position: 1i16,
            key,
            label: "Step",
            command: key,
            status: StepStatus::Running,
        })
        .await?;
    }

    // An hour later the setup is lost, the provisioning run still has time.
    app.travel_to(laravel::now().plus(60.minutes()));
    let recovered = recovery::recover_lost_runs().await?;
    assert_eq!((recovered.setups, recovered.provisions), (1, 0));
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert!(
        site.setup_error
            .as_deref()
            .is_some_and(|error| error.contains("start it again"))
    );

    // Past the provisioning job's 3 hours, both servers' running steps are lost.
    app.travel_to(laravel::now().plus(190.minutes()));
    let recovered = recovery::recover_lost_runs().await?;
    assert_eq!(recovered.provisions, 2);
    let lost = Server::find_or_fail(provisioning.id).await?;
    assert_eq!(lost.status, ServerStatus::Failed);
    assert!(lost.provision_error.is_some());

    Ok(())
}

#[laravel::test]
async fn health_checks_cannot_keep_a_lost_setup_alive(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.user");
    remote.install(&app);
    // Drop the worker after it claims the site, before it can finish setup.
    tokio::select! {
        _ = async { app.job(app::jobs::SetUpSite { site: site.clone() }).await } => panic!("setup did not pause"),
        () = pause.started.notified() => {}
    }
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Running);
    assert!(site.setup_started_at.is_some());
    let healthy = sokmo_engine::FakeHealthChecker::always(200);
    let started = site.updated_at;
    for _ in 0..recovery::SETUP_LOST_AFTER_MINUTES - 1 {
        app.travel(1.minutes());
        actions::health::check_all(&healthy).await?;
    }
    assert_eq!(Site::find_or_fail(site.id).await?.updated_at, started);
    app.travel(1.minutes());
    actions::health::check_all(&sokmo_engine::FakeHealthChecker::always(503)).await?;
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Down);
    app.travel(1.minutes());
    actions::health::check_all(&healthy).await?;
    assert_eq!(recovery::recover_lost_runs().await?.setups, 1);
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    assert!(site.setup_started_at.is_none());
    assert_eq!(site.status, SiteStatus::Up);
    Ok(())
}

#[laravel::test(app = support::database_queue)]
async fn a_waiting_or_reserved_deploy_survives_until_its_own_message_is_gone(app: Application) -> laravel::Result<()> {
    use laravel::db;

    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let queued = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    let (other, releases) = support::site_with_releases(&team, 1).await?;
    let other_run = actions::deployments::deploy(&other, &releases[0], Trigger::Push, Actor::GitHub).await?;
    app.assert_database_count("jobs", 2).await;

    app.travel(4.hours());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    db::query!("UPDATE jobs SET reserved_at = NOW(), attempts = 1 WHERE id = (SELECT MIN(id) FROM jobs)")
        .update()
        .await?;
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    assert_eq!(
        Deployment::find_or_fail(queued.id).await?.status,
        DeploymentStatus::Queued
    );
    assert!(
        queued
            .steps()
            .get()
            .await?
            .iter()
            .all(|step| step.status == StepStatus::Pending)
    );

    db::query!("DELETE FROM jobs WHERE reserved_at IS NOT NULL")
        .delete()
        .await?;
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    assert_eq!(
        Deployment::find_or_fail(queued.id).await?.status,
        DeploymentStatus::Failed
    );
    assert_eq!(
        Deployment::find_or_fail(other_run.id).await?.status,
        DeploymentStatus::Queued
    );
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());

    let mut claimed = other_run;
    update!(claimed {
        status: DeploymentStatus::Running,
        started_at: laravel::now()
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    app.travel((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    assert_eq!(
        Deployment::find_or_fail(claimed.id).await?.status,
        DeploymentStatus::Failed
    );
    Ok(())
}

#[laravel::test]
async fn a_missing_message_is_recovered_after_the_grace_period_and_the_site_can_deploy_again(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let lost = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    app.travel((recovery::DEPLOY_LOST_AFTER_MINUTES - 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    assert_eq!(
        Deployment::find_or_fail(lost.id).await?.status,
        DeploymentStatus::Queued
    );
    app.travel(2.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    let lost = Deployment::find_or_fail(lost.id).await?;
    assert_eq!(lost.status, DeploymentStatus::Failed);
    assert!(lost.finished_at.is_some());
    assert!(
        lost.steps()
            .get()
            .await?
            .iter()
            .all(|step| step.status == StepStatus::Skipped)
    );
    app.assert_database_has(
        "audit_logs",
        json!({"team_id":team.id, "action":"deploy", "target":site.domain, "result":"failed"}),
    )
    .await;
    let next = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    assert_eq!(
        Deployment::find_or_fail(next.id).await?.status,
        DeploymentStatus::Queued
    );
    Ok(())
}

#[laravel::test]
async fn an_interrupted_revoke_releases_the_tunnel_for_reconciliation(app: Application) -> laravel::Result<()> {
    let mut site = Site::factory().create().await?;
    update!(site {
        database_revoking_at: laravel::now(),
        ssh_keys_version: 2,
        ssh_keys_synced_version: 1,
    })
    .await?;
    recovery::recover_lost_runs().await?;
    assert!(Site::find_or_fail(site.id).await?.database_revoking_at.is_some());
    app.travel(26.minutes());
    recovery::recover_lost_runs().await?;
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.database_revoking_at.is_none());
    assert_eq!(site.ssh_keys_version, 3);
    Ok(())
}

#[laravel::test]
async fn recovery_does_not_report_the_old_release_up_after_a_completed_switch(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        current_release: &releases[0]
    })
    .await?;
    let mut run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    update!(site {
        status: SiteStatus::Deploying
    })
    .await?;
    update!(run {
        status: DeploymentStatus::Running,
        started_at: laravel::now()
    })
    .await?;
    for mut step in run.steps().order_by(DeploymentStep::position).get().await? {
        if step.key == "restart" {
            update!(step {
                status: StepStatus::Running
            })
            .await?;
            break;
        }
        update!(step { status: StepStatus::Ok }).await?;
    }
    app.travel(50.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    assert_eq!(Deployment::find_or_fail(run.id).await?.status, DeploymentStatus::Failed);
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.current_release_id, Some(releases[1].id));
    assert_eq!(saved.status, SiteStatus::Down);
    app.assert_database_has(
        "deployment_steps",
        json!({"deployment_id":run.id,"key":"restart","status":"failed"}),
    )
    .await;
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
    Ok(())
}

#[laravel::test]
async fn lost_removals_allow_retry_without_reviving_old_jobs(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server { ssh_user: "sokmo" }).await?;
    let site = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .create()
        .await?;
    let mut legacy = Site::factory().recycle(&team).create().await?;
    update!(legacy {
        removing_at: laravel::now()
    })
    .await?;
    actions::sites::remove(&owner, &site, &site.name, true).await?;
    let queued = Site::find_or_fail(site.id).await?;
    app.travel((recovery::REMOVAL_LOST_AFTER_MINUTES - 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.removals, 0);
    app.travel(2.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.removals, 2);
    assert_eq!(recovery::recover_lost_runs().await?.removals, 0);
    for id in [site.id, legacy.id] {
        let failed = Site::find_or_fail(id).await?;
        assert!(!failed.removing());
        assert!(failed.removal_error.is_some());
        app.assert_database_has(
            "audit_logs",
            json!({"action":"site.delete","result":"failed","target":failed.domain}),
        )
        .await;
    }
    actions::sites::remove(&owner, &site, &site.name, false).await?;
    queue.assert_pushed_times::<app::jobs::RemoveSite>(2);
    app.job(app::jobs::RemoveSite {
        site_id: site.id,
        removal_id: queued.removal_id.unwrap(),
    })
    .await
    .assert_succeeded();
    assert!(runner.keys().is_empty());
    let retry = Site::find_or_fail(site.id).await?;
    assert!(retry.removing());
    assert!(!retry.removal_claimed);
    assert!(!retry.drop_database);
    assert!(retry.removal_error.is_none());
    Ok(())
}

#[laravel::test]
async fn removal_timeout_runs_from_worker_claim_even_after_a_long_queue_wait(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("agent.version");
    remote.install(&app);
    let (owner, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    actions::sites::remove(&owner, &site, &site.name, false).await?;
    let job = app::jobs::RemoveSite {
        site_id: site.id,
        removal_id: Site::find_or_fail(site.id).await?.removal_id.unwrap(),
    };
    app.travel((recovery::REMOVAL_LOST_AFTER_MINUTES - 1).minutes());
    tokio::select! {
        _ = async { app.job(job).await } => panic!("removal did not pause"),
        () = pause.started.notified() => {}
    }
    assert!(Site::find_or_fail(site.id).await?.removal_claimed);
    app.travel(2.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.removals, 0);
    app.travel(recovery::REMOVAL_LOST_AFTER_MINUTES.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.removals, 1);
    let failed = Site::find_or_fail(site.id).await?;
    assert!(!failed.removing());
    assert!(failed.removal_error.is_some());
    Ok(())
}
