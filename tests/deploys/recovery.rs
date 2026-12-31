use crate::support;

use app::actions;
use app::actions::deployments::{Actor, SiteBusy};
use app::actions::recovery::{self, Recovered};
use app::jobs::{CheckLiveRelease, CollectServerMetrics, ProvisionServer, RunDeployment, SwitchServerAgent};
use app::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, DeploymentStep, ProvisionStep, Release, Server, ServerStatus,
    SetupStatus, Site, SiteStatus, StepStatus, Team, Trigger,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use laravel::db;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use sokmo_engine::{FakeHealthChecker, FakeResponse};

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
    let lost = running_deploy(&site, recovery::DEPLOY_LOST_AFTER_MINUTES + 1).await?;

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
        steps[0]
            .output
            .contains("[Sokmo] The panel stopped while this was running"),
        "{}",
        steps[0].output
    );
    assert!(steps[1..].iter().all(|step| step.status == StepStatus::Skipped));
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("deploy") & AuditLog::result.eq("failed") & AuditLog::actor_name.eq("Sokmo"))
            .exists()
            .await?
    );

    // The site can be deployed again.
    actions::deployments::deploy(
        &Site::find_or_fail(site.id).await?,
        &releases[0],
        Trigger::Push,
        Actor::GitHub,
    )
    .await?;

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
        .provision_started_at(laravel::now())
        .await?;
    let provisioning = Server::factory()
        .recycle(&team)
        .create()
        .name("sg-lost")
        .status(ServerStatus::Provisioning)
        .provision_started_at(laravel::now())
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
    app.assert_database_has("provision_steps", json!({"server_id": lost.id, "status":"failed"}))
        .await;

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
    let queue = queue::fake();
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
    queue.assert_not_pushed::<CheckLiveRelease>();
    assert_eq!(
        Site::find_or_fail(site.id).await?.current_release_id,
        site.current_release_id
    );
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
    app.travel((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    assert_eq!(Deployment::find_or_fail(run.id).await?.status, DeploymentStatus::Failed);
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.release_unknown());
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "site.current",
        FakeResponse::ok().stdout(format!("releases/{}", releases[1].sha)),
    );
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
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
    actions::sites::remove(&owner, &site, &site.name, true, None, None, Default::default()).await?;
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
    actions::sites::remove(&owner, &site, &site.name, false, None, None, Default::default()).await?;
    queue.assert_pushed_times::<app::jobs::RemoveSite>(2);
    app.job(app::jobs::RemoveSite {
        site_id: site.id,
        removal_id: queued.removal_id.unwrap(),
        instead: None,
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
    actions::sites::remove(&owner, &site, &site.name, false, None, None, Default::default()).await?;
    let job = app::jobs::RemoveSite {
        site_id: site.id,
        removal_id: Site::find_or_fail(site.id).await?.removal_id.unwrap(),
        instead: None,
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

async fn interrupt(site: &mut Site, mut run: Deployment, at: &str) -> laravel::Result<CheckLiveRelease> {
    update!(site {
        status: SiteStatus::Deploying
    })
    .await?;
    update!(run {
        status: DeploymentStatus::Running,
        started_at: laravel::now().minus((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes()),
    })
    .await?;
    for mut step in run.steps().order_by(DeploymentStep::position).get().await? {
        if step.key == at {
            update!(step {
                status: StepStatus::Running
            })
            .await?;
            break;
        }
        update!(step { status: StepStatus::Ok }).await?;
    }
    assert_eq!(Box::pin(recovery::recover_lost_runs()).await?.deployments, 1);
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    let saved = Deployment::find_or_fail(run.id).await?;
    assert_eq!(saved.status, DeploymentStatus::Failed);
    assert!(saved.finished_at.is_some());
    Ok(CheckLiveRelease { deployment_id: run.id })
}

#[laravel::test]
async fn an_unrecorded_switch_or_restore_uses_the_servers_release(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for (step, manual, live) in [
        ("switch", false, 1),
        ("switch", false, 0),
        ("rollback", false, 0),
        ("rollback", false, 1),
        ("switch", true, 0),
    ] {
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        let run = if manual {
            support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
            actions::deployments::rollback(&site, &releases[0], Actor::Agent("example")).await?
        } else {
            update!(site {
                current_release: &releases[0]
            })
            .await?;
            actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?
        };
        let runner = support::FakeRemote::new().install(&app);
        let check = Box::pin(interrupt(&mut site, run.clone(), step)).await?;
        queue.assert_pushed_where::<CheckLiveRelease>(|job| job.deployment_id == run.id && job.queue() == "background");
        assert!(runner.keys().is_empty());
        runner.on_key(
            "site.current",
            FakeResponse::ok().stdout(format!("releases/{}", releases[live].sha)),
        );
        app.job(check).await.assert_succeeded();
        assert_eq!(runner.keys(), ["site.current"]);
        assert!(
            runner.history()[0]
                .script
                .contains(&format!("runuser -u {} -- sh", site.unix_user()))
        );
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.current_release_id, Some(releases[live].id));
        assert_eq!(saved.status, SiteStatus::Down);
        app.get(format!("/deployments/{}", run.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("deployment.status", "failed")
            .equals("site.release_sha", &releases[live].sha)
            .equals("site.release_unknown", false);
        if manual {
            app.assert_database_has(
                "audit_logs",
                json!({"action":"rollback","target":site.domain,"result":"failed"}),
            )
            .await;
        }
    }
    Ok(())
}

#[laravel::test]
async fn first_deploy_checks_the_link_as_the_site_user_and_resumes_health_polling(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for linked in [false, true] {
        let (mut site, releases) = support::site_with_releases(&team, 1).await?;
        update!(site {
            current_release_id: None::<u64>,
            status: SiteStatus::Waiting
        })
        .await?;
        let mut server = Server::find_or_fail(site.server_id).await?;
        let keys = app::services::ssh_keys::generate("agent@example.com")?;
        update!(server {
            ssh_user: "sokmo",
            agent_private_key: keys.private_key
        })
        .await?;
        let run = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
        let check = Box::pin(interrupt(&mut site, run, "switch")).await?;
        let runner = support::FakeRemote::new().install(&app);
        let target = if linked {
            format!("{}/releases/{}", site.base_dir(), releases[0].sha)
        } else {
            "absent".into()
        };
        runner.on_key("site.current", FakeResponse::ok().stdout(target));
        app.job(check).await.assert_succeeded();
        let command = &runner.history()[0];
        assert!(
            command
                .script
                .contains(&format!("sudo -n -u {} /usr/bin/dash -c", site.unix_user()))
        );
        assert!(command.script.contains("readlink -- current"));
        assert!(command.timeout.as_secs() <= 5);
        actions::health::check_all(&sokmo_engine::FakeHealthChecker::always(200)).await?;
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.current_release_id, linked.then_some(releases[0].id));
        assert_eq!(saved.status, if linked { SiteStatus::Up } else { SiteStatus::Waiting });
    }
    Ok(())
}

#[laravel::test]
async fn a_dead_host_leaves_no_claim_about_the_live_release_and_is_asked_again_for_a_day(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let run = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    let mut remote = support::FakeRemote::new();
    remote.connect_delay = Some(std::time::Duration::from_secs(45));
    let connections = remote.connections.clone();
    remote.install(&app);
    let check = Box::pin(interrupt(&mut site, run.clone(), "switch")).await?;
    tokio::time::timeout(std::time::Duration::from_secs(5), app.job(check))
        .await?
        .assert_succeeded();
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<CheckLiveRelease>(1);
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 1);
    drop(queue);

    let queue = queue::fake();
    app.travel(6.minutes());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    queue.assert_pushed_times::<CheckLiveRelease>(1);
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 2);
    drop(queue);

    let queue = queue::fake();
    app.travel(25.hours());
    recovery::recover_lost_runs().await?;
    queue.assert_not_pushed::<CheckLiveRelease>();
    actions::health::check_all(&sokmo_engine::FakeHealthChecker::always(200)).await?;
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    for url in [
        format!("/sites/{}", site.public_id),
        format!("/deployments/{}", run.public_id),
    ] {
        app.get(url)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("site.release_unknown", true)
            .missing("site.release_sha");
    }
    Ok(())
}

/// The panel can stop after it saved how the deploy ended, and before it asked for the check.
#[laravel::test]
async fn a_check_that_never_began_is_asked_for_again_for_a_day(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    // Only the newest deploy can say something about the live release.
    untold(&site, &releases[0], 90).await?;
    let run = untold(&site, &releases[0], 60).await?;
    update!(site {
        status: SiteStatus::Down,
        current_release_id: None::<u64>,
    })
    .await?;
    assert!(run.release_check_started_at.is_none());

    let queue = queue::fake();
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<CheckLiveRelease>(1);
    queue.assert_pushed_where::<CheckLiveRelease>(|check| check.deployment_id == run.id);
    drop(queue);

    let queue = queue::fake();
    app.travel(24.hours());
    recovery::recover_lost_runs().await?;
    queue.assert_not_pushed::<CheckLiveRelease>();
    Ok(())
}

#[laravel::test]
async fn malformed_and_foreign_targets_cannot_become_current(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (_, foreign) = support::site_with_releases(&team, 1).await?;
    for prefix in ["../releases/", "releases/"] {
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let run = running_deploy(&site, recovery::DEPLOY_LOST_AFTER_MINUTES + 1).await?;
        let sha = if prefix == "releases/" {
            &foreign[0].sha
        } else {
            &releases[0].sha
        };
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("site.current", FakeResponse::ok().stdout(format!("{prefix}{sha}")));
        recovery::recover_lost_runs().await?;
        app.job(CheckLiveRelease { deployment_id: run.id })
            .await
            .assert_succeeded();
        assert!(Site::find_or_fail(site.id).await?.release_unknown());
    }
    Ok(())
}

#[laravel::test]
async fn a_late_ssh_answer_cannot_change_a_newer_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let run = running_deploy(&site, recovery::DEPLOY_LOST_AFTER_MINUTES + 1).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.current");
    let runner = remote.install(&app);
    runner.on_key(
        "site.current",
        FakeResponse::ok().stdout(format!("releases/{}", releases[1].sha)),
    );
    recovery::recover_lost_runs().await?;
    let mut attempt = Box::pin(async { app.job(CheckLiveRelease { deployment_id: run.id }).await });
    tokio::select! {
        _ = &mut attempt => panic!("check did not pause"),
        () = pause.started.notified() => {}
    }
    let site = Site::find_or_fail(site.id).await?;
    let newer = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    pause.resume.notify_one();
    attempt.await.assert_succeeded();
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    assert_eq!(
        Deployment::find_or_fail(newer.id).await?.status,
        DeploymentStatus::Queued
    );
    Ok(())
}

#[laravel::test]
async fn metrics_cannot_hide_a_lost_switch_and_the_owner_can_retry(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let url = format!("/servers/{}/agent", server.public_id);
    app.post(&url).acting_as(&owner).await.assert_redirect();
    let queued = Server::find_or_fail(server.id).await?;
    assert!(queued.agent_switch_started_at.is_some() && queued.maintenance_id.is_some());
    app.travel(4.hours());
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("provision.agent");
    remote.install(&app);
    tokio::select! {
        _ = Box::pin(async {app.job(SwitchServerAgent::new(queued.clone())).await}) => panic!("switch did not pause"),
        () = pause.started.notified() => {}
    }
    let claimed = Server::find_or_fail(server.id).await?;
    assert!(claimed.maintenance_claimed && claimed.agent_switch_started_at > queued.agent_switch_started_at);
    app.travel(184.minutes());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    app.travel(2.minutes());
    support::FakeRemote::new().refusing("SSH unavailable").install(&app);
    app.job(CollectServerMetrics {
        server: claimed.clone(),
    })
    .await
    .assert_succeeded();
    assert!(Server::find_or_fail(server.id).await?.updated_at > claimed.updated_at);
    assert_eq!(recovery::recover_lost_runs().await?.agent_switches, 1);
    let failed = Server::find_or_fail(server.id).await?;
    assert!(!failed.switching_agent && failed.agent_switch_started_at.is_none());
    assert!(failed.agent_error.unwrap().contains("retry"));
    assert_eq!(failed.agent_private_key, claimed.agent_private_key);
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.agent","target":server.name,"result":"failed"}),
    )
    .await;

    app.post(&url).acting_as(&owner).await.assert_redirect();
    queue.assert_pushed_times::<SwitchServerAgent>(2);
    let retry = Server::find_or_fail(server.id).await?;
    assert_ne!(retry.maintenance_id, queued.maintenance_id);
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.10.0 protocol 1 configured"),
    );
    app.job(SwitchServerAgent::new(queued)).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    app.job(SwitchServerAgent::new(retry)).await.assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_user, "sokmo");
    assert!(saved.agent_error.is_none() && saved.agent_switch_started_at.is_none());
    Ok(())
}

#[laravel::test]
async fn lost_setup_before_or_between_steps_can_resume_without_replaying_the_old_job(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for completed in [0i16, 6] {
        let mut server = Server::factory()
            .recycle(&team)
            .provisioning(completed)
            .create()
            .await?;
        update!(server {
            status: ServerStatus::Failed,
            host_key: "pinned",
            console_access: true
        })
        .await?;
        if completed > 0 {
            create!(server.provision_steps() {
                position: completed,
                key: "firewall",
                label: "Firewall",
                command: "firewall",
                status: StepStatus::Ok,
                output: "Done",
            })
            .await?;
        }
        let url = format!("/servers/{}/provision", server.public_id);
        app.post(&url).acting_as(&owner).await.assert_redirect();
        let mut queued = Server::find_or_fail(server.id).await?;
        assert!(queued.provision_started_at.is_some() && queued.maintenance_id.is_some());
        if completed > 0 {
            update!(queued {
                maintenance_claimed: true
            })
            .await?;
        }
        app.post(&url)
            .acting_as(&owner)
            .json(json!({}))
            .await
            .assert_status(422);
        app.travel(186.minutes());
        update!(queued { size_label: "4 GB" }).await?;
        assert_eq!(recovery::recover_lost_runs().await?.provisions, 1);
        assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
        let saved = Server::find_or_fail(server.id).await?;
        assert_eq!(saved.status, ServerStatus::Failed);
        assert_eq!(saved.provision_step, completed);
        assert!(saved.provision_started_at.is_none() && saved.provision_error.unwrap().contains("Retry"));
        app.assert_database_has(
            "audit_logs",
            json!({"action":"server.provision","target":server.name,"result":"failed"}),
        )
        .await;
        if completed > 0 {
            app.assert_database_has(
                "provision_steps",
                json!({"server_id":server.id,"position":completed,"status":"ok","output":"Done"}),
            )
            .await;
        }
        app.post(&url).acting_as(&owner).await.assert_redirect();
        let retry = Server::find_or_fail(server.id).await?;
        assert_ne!(retry.maintenance_id, queued.maintenance_id);
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.10.0 protocol 1 configured"),
        );
        app.job(ProvisionServer::new(queued)).await.assert_succeeded();
        assert!(runner.keys().is_empty());
        app.job(ProvisionServer::new(retry)).await.assert_succeeded();
        assert_eq!(
            runner.keys()[0],
            if completed == 0 {
                "provision.connect"
            } else {
                "provision.caddy"
            }
        );
        let ready = Server::find_or_fail(server.id).await?;
        assert_eq!(ready.status, ServerStatus::Ready);
        assert!(ready.provision_started_at.is_none() && ready.provision_error.is_none());
    }
    queue.assert_pushed_times::<ProvisionServer>(4);
    Ok(())
}

#[laravel::test(app = support::database_queue)]
async fn waiting_delayed_and_reserved_server_jobs_keep_their_full_run_time(app: Application) -> laravel::Result<()> {
    use laravel::db;
    let (owner, team) = support::owner().await?;
    let switching = Server::factory().recycle(&team).create().await?;
    app.post(format!("/servers/{}/agent", switching.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    let server = Server::factory().recycle(&team).provisioning(0).create().await?;
    actions::connect::start(server.clone(), true).await?;
    let queued = Server::find_or_fail(server.id).await?;
    app.assert_database_count("jobs", 2).await;
    app.travel(4.hours());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    db::query!("UPDATE jobs SET reserved_at = NOW(), attempts = 1 WHERE id = (SELECT MAX(id) FROM jobs)")
        .update()
        .await?;
    db::query!("UPDATE jobs SET available_at = NOW() + INTERVAL '6 hours' WHERE reserved_at IS NULL")
        .update()
        .await?;
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());

    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("provision.connect");
    remote.install(&app);
    let first = Box::pin(async { app.job(ProvisionServer::new(queued.clone())).await });
    // Both run together: dropping a job half way would take the test's database connection with it.
    let checks = Box::pin(async {
        pause.started.notified().await;
        let claimed = Server::find_or_fail(server.id).await?;
        assert!(claimed.maintenance_claimed && claimed.provision_started_at > queued.provision_started_at);
        let runner = support::FakeRemote::new().install(&app);
        app.job(ProvisionServer::new(queued.clone())).await.assert_succeeded();
        assert!(runner.keys().is_empty());
        db::query!("DELETE FROM jobs WHERE reserved_at IS NULL")
            .delete()
            .await?;
        app.travel(184.minutes());
        let recovered = recovery::recover_lost_runs().await?;
        assert_eq!((recovered.agent_switches, recovered.provisions), (1, 0));
        assert!(!Server::find_or_fail(switching.id).await?.switching_agent);
        app.travel(2.minutes());
        assert_eq!(recovery::recover_lost_runs().await?.provisions, 1);
        assert_eq!(Server::find_or_fail(server.id).await?.status, ServerStatus::Failed);
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(())
    });
    let (_, checked) = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        tokio::join!(first, checks)
    })
    .await?;
    checked?;
    Ok(())
}

#[laravel::test(app = support::database_queue)]
async fn site_changes_wait_for_their_own_queue_messages(app: Application) -> laravel::Result<()> {
    use laravel::db;
    let mut site = Site::factory().create().await?;
    let mut removing = Site::factory().create().await?;
    let environment_id = laravel::str::uuid();
    let removal_id = laravel::str::uuid();
    update!(site {
        environment_pending_at: laravel::now(),
        environment_id
    })
    .await?;
    update!(removing {
        removing_at: laravel::now(),
        removal_id
    })
    .await?;
    app::jobs::PushEnvironment {
        site_id: site.id,
        environment_id,
    }
    .dispatch()
    .await?;
    app::jobs::RemoveSite {
        site_id: removing.id,
        removal_id,
        instead: None,
    }
    .dispatch()
    .await?;
    app.travel(4.hours());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    db::query!("DELETE FROM jobs").delete().await?;
    app::jobs::PushEnvironment {
        site_id: site.id,
        environment_id: laravel::str::uuid(),
    }
    .dispatch()
    .await?;
    let recovered = recovery::recover_lost_runs().await?;
    assert_eq!((recovered.environments, recovered.removals), (1, 1));
    Ok(())
}

#[allow(dead_code)]
#[path = "../../database/migrations/2026_12_22_000131_track_interrupted_jobs.rs"]
mod track_interrupted_jobs;

#[laravel::test(app = support::database_queue)]
async fn an_upgrade_gives_active_servers_time_and_recognizes_old_messages(app: Application) -> laravel::Result<()> {
    use laravel::db;

    let server = Server::factory().provisioning(2).create().await?;
    let mut switching = Server::factory().create().await?;
    update!(switching { switching_agent: true }).await?;
    let ready = Server::factory().create().await?;
    db::transaction(async |tx| track_interrupted_jobs::backfill(tx).await).await?;
    let setup = Server::find_or_fail(server.id).await?;
    assert!(setup.provision_started_at.is_some() && setup.agent_switch_started_at.is_none());
    let active = Server::find_or_fail(switching.id).await?;
    assert!(active.agent_switch_started_at.is_some() && active.provision_started_at.is_none());
    let idle = Server::find_or_fail(ready.id).await?;
    assert!(idle.provision_started_at.is_none() && idle.agent_switch_started_at.is_none());

    ProvisionServer::new(server).dispatch().on_queue("high").await?;
    SwitchServerAgent::new(switching).dispatch().on_queue("high").await?;
    db::query!("UPDATE jobs SET payload = (payload::jsonb #- ARRAY['data','maintenance_id'])::text")
        .update()
        .await?;
    app.travel(4.hours());
    assert_eq!(recovery::recover_lost_runs().await?, Recovered::default());
    db::query!("DELETE FROM jobs").delete().await?;
    let recovered = recovery::recover_lost_runs().await?;
    assert_eq!((recovered.agent_switches, recovered.provisions), (1, 1));
    Ok(())
}

#[laravel::test]
async fn recovery_distinguishes_legacy_and_rebuilt_folders_for_the_same_commit(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for suffix in ["", "-41", "-42", "-43", "-041"] {
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let legacy = &releases[0];
        let first = support::rebuild(&site, legacy, 41).await?;
        let second = support::rebuild(&site, legacy, 42).await?;
        let run = running_deploy(&site, recovery::DEPLOY_LOST_AFTER_MINUTES + 1).await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "site.current",
            FakeResponse::ok().stdout(format!("releases/{}{suffix}", legacy.sha)),
        );
        Box::pin(recovery::recover_lost_runs()).await?;
        app.job(CheckLiveRelease { deployment_id: run.id })
            .await
            .assert_succeeded();
        let expected = match suffix {
            "" => Some(legacy.id),
            "-41" => Some(first.id),
            "-42" => Some(second.id),
            _ => None,
        };
        assert_eq!(Site::find_or_fail(site.id).await?.current_release_id, expected);
    }
    Ok(())
}

async fn statement(sql: &'static str) -> laravel::Result<()> {
    db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

async fn hears_about_deploys(team: &Team, name: &str) -> laravel::Result<Channel> {
    let url = "https://hooks.slack.com/services/T0/B0/deploys".to_owned();
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name,
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack { url }),
        events: vec![
            EventType::DeployRolledBack,
            EventType::DeployFailed,
            EventType::EnvironmentFailed,
            EventType::SiteRemovalFailed,
        ],
    })
    .await
}

async fn told() -> laravel::Result<(Vec<AuditLog>, Vec<Delivery>)> {
    let diary = AuditLog::query()
        .filter(AuditLog::action.is_in(["deploy", "rollback"]) & AuditLog::actor_name.eq("Sokmo"))
        .get()
        .await?;
    Ok((diary, Delivery::query().order_by(Delivery::id).get().await?))
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_deploy_that_could_not_be_told_is_told_later_and_once(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    let (site, releases, deployment, _) = support::queued_deploy(&app).await?;
    let _queue = queue::fake();
    support::switch_from(&runner, &releases[0].folder());
    let team = Team::find_or_fail(site.team_id).await?;
    hears_about_deploys(&team, "Alerts").await?;
    hears_about_deploys(&team, "Pager").await?;

    statement("ALTER TABLE audit_logs RENAME TO audit_logs_away").await?;
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await;
    statement("ALTER TABLE audit_logs_away RENAME TO audit_logs").await?;
    // What the server did is saved, whatever happens to the news about it.
    let ended = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(ended.status, DeploymentStatus::RolledBack);
    let (diary, messages) = told().await?;
    assert!(diary.is_empty() && messages.is_empty());

    // The job itself may still be about to say it.
    app.travel(1.minute());
    recovery::recover_lost_runs().await?;
    assert!(told().await?.0.is_empty());

    app.travel(2.minutes());
    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        let (diary, messages) = told().await?;
        assert_eq!(diary.len(), 1);
        assert_eq!(diary[0].result, "rolled_back");
        let meta = json!(diary[0].meta);
        assert_eq!(meta["deployment_id"], json!(deployment.id));
        assert_eq!(meta["step"], "health_check");
        assert!(
            meta["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("Original failure: ") && reason.contains("500")),
            "{meta}"
        );
        assert_eq!(messages.len(), 2);
        assert!(messages.iter().all(|sent| sent.event == EventType::DeployRolledBack));
        let text = &messages[0].message.text;
        assert!(
            text.contains("the check of the restored release failed. Original failure: "),
            "{text}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_lost_deploy_is_ended_only_together_with_its_message(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    hears_about_deploys(&team, "Alerts").await?;
    let lost = running_deploy(&site, recovery::DEPLOY_LOST_AFTER_MINUTES + 1).await?;

    // Another team waits for the same pass.
    let (_, others) = support::owner().await?;
    let (theirs, _) = support::site_with_releases(&others, 1).await?;
    let their_deploy = running_deploy(&theirs, recovery::DEPLOY_LOST_AFTER_MINUTES + 1).await?;
    let (mut setting_up, _) = support::site_with_releases(&others, 0).await?;
    update!(setting_up {
        setup_status: SetupStatus::Running,
        setup_started_at: laravel::now().minus((recovery::SETUP_LOST_AFTER_MINUTES + 1).minutes()),
    })
    .await?;

    statement("ALTER TABLE notification_deliveries ADD CONSTRAINT refused CHECK (false) NOT VALID").await?;
    let recovered = recovery::recover_lost_runs().await?;
    statement("ALTER TABLE notification_deliveries DROP CONSTRAINT refused").await?;
    assert_eq!((recovered.deployments, recovered.setups), (1, 1));
    let status = async |run: &Deployment| Ok::<_, laravel::Error>(Deployment::find_or_fail(run.id).await?.status);
    assert_eq!(status(&lost).await?, DeploymentStatus::Running);
    assert_eq!(status(&their_deploy).await?, DeploymentStatus::Failed);

    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        let (diary, messages) = told().await?;
        assert_eq!((diary.len(), messages.len()), (2, 1));
        assert_eq!(messages[0].event, EventType::DeployFailed);
    }
    Ok(())
}

const NO_MESSAGES: &str = "ALTER TABLE notification_deliveries ADD CONSTRAINT refused CHECK (false) NOT VALID";
const MESSAGES_AGAIN: &str = "ALTER TABLE notification_deliveries DROP CONSTRAINT refused";

/// A site with an environment update that waits, and one that waits to be removed.
async fn two_waiting_sites() -> laravel::Result<(Site, Site)> {
    let (_, team) = support::owner().await?;
    hears_about_deploys(&team, "Alerts").await?;
    let mut updating = Site::factory().recycle(&team).create().await?;
    update!(updating {
        environment_pending_at: laravel::now(),
        environment_id: laravel::str::uuid(),
    })
    .await?;
    let mut removing = Site::factory().recycle(&team).create().await?;
    update!(removing {
        removing_at: laravel::now(),
        removal_id: laravel::str::uuid(),
    })
    .await?;
    Ok((updating, removing))
}

async fn messages() -> laravel::Result<Vec<EventType>> {
    let names = Delivery::query().order_by(Delivery::id).pluck(Delivery::event).await?;
    Ok(names.iter().map(|name| name.known().unwrap()).collect())
}

/// The reasons that the two sites show, after checking that nothing waits on them any more.
async fn both_ended(updating: &Site, removing: &Site) -> laravel::Result<(String, String)> {
    let updating = Site::find_or_fail(updating.id).await?;
    let removing = Site::find_or_fail(removing.id).await?;
    assert!(updating.environment_pending_at.is_none() && !removing.removing());
    Ok((updating.environment_error.unwrap(), removing.removal_error.unwrap()))
}

#[laravel::test]
async fn a_lost_update_and_a_lost_removal_end_and_the_message_follows(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (updating, removing) = two_waiting_sites().await?;
    app.travel(4.hours());

    statement(NO_MESSAGES).await?;
    let recovered = recovery::recover_lost_runs().await?;
    statement(MESSAGES_AGAIN).await?;
    assert_eq!((recovered.environments, recovered.removals), (1, 1));
    both_ended(&updating, &removing).await?;
    assert!(messages().await?.is_empty());

    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        assert_eq!(
            messages().await?,
            [EventType::EnvironmentFailed, EventType::SiteRemovalFailed]
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_job_that_fails_by_itself_ends_and_the_message_follows(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().refusing("away").install(&app);
    let (updating, removing) = two_waiting_sites().await?;
    let update = app::jobs::PushEnvironment {
        site_id: updating.id,
        environment_id: updating.environment_id.unwrap(),
    };
    let removal = app::jobs::RemoveSite {
        site_id: removing.id,
        removal_id: removing.removal_id.unwrap(),
        instead: None,
    };
    statement(NO_MESSAGES).await?;
    app.job(update).await;
    app.job(removal).await;
    statement(MESSAGES_AGAIN).await?;
    assert!(messages().await?.is_empty());
    let (update_failed, removal_failed) = both_ended(&updating, &removing).await?;

    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        assert_eq!(
            messages().await?,
            [EventType::EnvironmentFailed, EventType::SiteRemovalFailed]
        );
    }
    let sent = Delivery::query().order_by(Delivery::id).get().await?;
    assert_eq!(sent[0].message.text, update_failed);
    assert!(
        sent[1].message.text.contains(&removal_failed),
        "{}",
        sent[1].message.text
    );
    Ok(())
}

#[laravel::test]
async fn the_message_stays_due_when_somebody_tries_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (mut updating, removing) = two_waiting_sites().await?;
    app.travel(4.hours());
    statement(NO_MESSAGES).await?;
    recovery::recover_lost_runs().await?;
    statement(MESSAGES_AGAIN).await?;
    let (reason, _) = both_ended(&updating, &removing).await?;
    updating = Site::find_or_fail(updating.id).await?;

    // The next update works, and so does the next removal.
    update!(updating {
        environment_error: None::<String>,
        environment_pending_at: laravel::now(),
    })
    .await?;
    removing.delete().await?;
    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        assert_eq!(
            messages().await?,
            [EventType::EnvironmentFailed, EventType::SiteRemovalFailed]
        );
    }
    let sent = Delivery::query().order_by(Delivery::id).first_or_fail().await?;
    assert_eq!(sent.message.text, reason);
    Ok(())
}

#[laravel::test]
async fn trouble_with_one_message_of_a_site_does_not_keep_the_other(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (mut both, _) = two_waiting_sites().await?;
    app.travel(4.hours());
    statement(
        "ALTER TABLE notification_deliveries ADD CONSTRAINT refused CHECK (event <> 'environment_failed') NOT VALID",
    )
    .await?;
    recovery::recover_lost_runs().await?;
    update!(both {
        removing_at: laravel::now(),
        removal_id: laravel::str::uuid(),
    })
    .await?;
    app.travel(4.hours());
    recovery::recover_lost_runs().await?;
    assert_eq!(
        messages().await?,
        [EventType::SiteRemovalFailed, EventType::SiteRemovalFailed]
    );
    statement(MESSAGES_AGAIN).await?;
    recovery::recover_lost_runs().await?;
    assert_eq!(messages().await?.last(), Some(&EventType::EnvironmentFailed));
    Ok(())
}

/// A deploy that failed this long ago, without a line in the Diary and without a message.
async fn untold(site: &Site, release: &Release, minutes: i64) -> laravel::Result<Deployment> {
    let mut deployment = support::deployed(site, release, DeploymentStatus::Failed).await?;
    update!(deployment {
        started_at: laravel::now().minus((minutes + 1).minutes()),
        finished_at: laravel::now().minus(minutes.minutes()),
    })
    .await?;
    Ok(deployment)
}

#[laravel::test]
async fn after_a_day_only_the_diary_hears_of_a_deploy(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    hears_about_deploys(&team, "Alerts").await?;
    let old = untold(&site, &releases[0], 3 * 24 * 60).await?;
    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        let (diary, messages) = told().await?;
        assert_eq!((diary.len(), messages.len()), (1, 0));
        assert_eq!(json!(diary[0].meta)["deployment_id"], json!(old.id));
    }
    assert!(Deployment::find_or_fail(old.id).await?.told_at.is_some());
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_the_worker_of_before_told_about_is_not_told_twice(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    hears_about_deploys(&team, "Alerts").await?;
    // It ended during an update, by a worker that does not know `told_at`.
    let ended = untold(&site, &releases[0], 5).await?;
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "deploy",
        target: &site.domain,
        result: "failed",
        meta: json!({ "deployment_id": ended.id }),
    })
    .await?;
    recovery::recover_lost_runs().await?;
    let (diary, messages) = told().await?;
    assert_eq!((diary.len(), messages.len()), (1, 0));
    assert!(Deployment::find_or_fail(ended.id).await?.told_at.is_some());
    Ok(())
}

#[laravel::test]
async fn late_news_does_not_describe_the_site_of_now(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    hears_about_deploys(&team, "Alerts").await?;
    update!(site { status: SiteStatus::Up }).await?;
    untold(&site, &releases[0], 10).await?;
    let text = async || {
        recovery::recover_lost_runs().await?;
        let sent = Delivery::query().order_by(Delivery::id.desc()).first_or_fail().await?;
        Ok::<_, laravel::Error>(sent.message.text.clone())
    };
    assert!(
        text()
            .await?
            .contains("The release that was live before is still live.")
    );

    // The health check gets its answer from an app that still runs the release before.
    update!(site {
        health_path: "/healthz",
        running_release: &releases[0].sha,
    })
    .await?;
    untold(&site, &releases[1], 10).await?;
    let behind = text().await?;
    assert!(
        !behind.contains("is live anyway") && behind.contains("part of the app still runs a different release"),
        "{behind}"
    );
    update!(site {
        running_release: None::<String>
    })
    .await?;

    // The check found that the switch had worked after all.
    let mut ended = untold(&site, &releases[1], 10).await?;
    update!(ended {
        previous_release_id: releases[0].id
    })
    .await?;
    let went = text().await?;
    assert!(
        !went.contains("still live") && went.contains(&format!("Release {} is live anyway", releases[1].short_sha())),
        "{went}"
    );
    assert!(
        went.contains("the health check at /healthz passes") && !went.contains("/up"),
        "{went}"
    );

    // The same, but the next deploy has put another release live by now.
    untold(&site, &releases[1], 10).await?;
    let mut next = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    update!(next {
        started_at: laravel::now().minus(9.minutes()),
        finished_at: laravel::now().minus(8.minutes()),
        told_at: laravel::now(),
    })
    .await?;
    let late = text().await?;
    assert!(
        !late.contains("still live") && late.contains("A newer deploy has run since."),
        "{late}"
    );
    Ok(())
}

/// What the server says about the link and the processes, before and after the restart.
fn runs(runner: &sokmo_engine::FakeRunner, site: &Site, live: &str, before: &[(&str, &str)], after: &[(&str, &str)]) {
    let answer = |processes: &[(&str, &str)]| {
        let mut lines = FakeResponse::ok().stdout(format!("releases/{live}"));
        for (kind, folder) in processes {
            lines = lines.stdout(format!("{kind} {}/releases/{folder}", site.base_dir()));
        }
        lines
    };
    let asked = std::sync::atomic::AtomicU32::new(0);
    runner.on(
        move |command| command.key == "site.current" && asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0,
        answer(before),
    );
    runner.on_key("site.current", answer(after));
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
}

#[laravel::test]
async fn an_app_that_still_runs_the_old_release_restarts_before_it_counts_as_live(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for (old_parts, restarted) in [
        (&["web", "worker"][..], &["web", "worker@1"][..]),
        (&["worker"], &["worker@1"]),
        (&[], &[]),
    ] {
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        let (old, new) = (&releases[0].sha, &releases[1].sha);
        let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
        let check = Box::pin(interrupt(&mut site, run, "switch")).await?;
        let runner = support::FakeRemote::new().install(&app);
        let before = ["web", "worker"].map(|part| (part, if old_parts.contains(&part) { old } else { new }.as_str()));
        runs(&runner, &site, new, &before, &[("web", new), ("worker", new)]);
        app.job(check).await.assert_succeeded();

        let restarts: Vec<_> = runner
            .history()
            .into_iter()
            .filter(|c| c.key == "site.restart")
            .collect();
        assert_eq!(restarts.len(), restarted.len(), "{old_parts:?}");
        for (restart, unit) in restarts.iter().zip(restarted) {
            assert!(
                restart.script.contains(&format!("-{unit}.service")),
                "{}",
                restart.script
            );
        }
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.current_release_id, Some(releases[1].id));
        assert_eq!(saved.running_release, None);
    }
    Ok(())
}

/// A deploy that starts between two restarts would have its new workers stopped by the second one.
#[laravel::test]
async fn no_deploy_starts_while_an_old_release_is_restarted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let (old, new) = (&releases[0].sha, &releases[1].sha);
    let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    let check = Box::pin(interrupt(&mut site, run, "switch")).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    let runner = remote.install(&app);
    runs(
        &runner,
        &site,
        new,
        &[("web", old), ("worker", old)],
        &[("web", new), ("worker", new)],
    );
    let deploy = async || {
        let site = Site::find_or_fail(site.id).await?;
        actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await
    };
    let during = async {
        pause.started.notified().await;
        let refused = deploy().await;
        pause.resume.notify_one();
        pause.started.notified().await;
        pause.resume.notify_one();
        refused
    };
    let (job, refused) = tokio::join!(async { app.job(check).await }, during);
    job.assert_succeeded();
    assert!(refused.is_err_and(|error| error.is::<actions::deployments::SiteBusy>()));
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.restart").count(), 2);
    deploy().await?;
    Ok(())
}

/// Only a newer panel knows what the site does now, so the app is left alone.
#[laravel::test]
async fn an_unknown_status_or_setup_only_finds_the_release_and_restarts_nothing(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for column in ["status", "setup_status"] {
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        let (old, new) = (&releases[0].sha, &releases[1].sha);
        let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
        let check = Box::pin(interrupt(&mut site, run, "switch")).await?;
        let id = i64::try_from(site.id)?;
        let odd = |name: &str| if name == column { Some("dreaming") } else { None };
        let (status, setup) = (odd("status"), odd("setup_status"));
        laravel::db::query!(
            "UPDATE sites SET status = COALESCE({status}::text, status), setup_status = COALESCE({setup}::text, setup_status)
             WHERE id = {id}"
        )
        .update()
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        runs(&runner, &site, new, &[("web", old)], &[("web", new)]);
        app.job(check).await.assert_succeeded();
        assert!(!runner.keys().iter().any(|key| *key == "site.restart"), "{column}");
        assert_eq!(
            Site::find_or_fail(site.id).await?.current_release_id,
            Some(releases[1].id)
        );
    }
    Ok(())
}

/// The server said where `current` leads, but not what the worker runs.
#[laravel::test]
async fn a_look_that_failed_does_not_take_the_warning_away(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let (old, new) = (&releases[0].sha, &releases[1].sha);
    let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    let check = Box::pin(interrupt(&mut site, run.clone(), "switch")).await?;
    let runner = support::FakeRemote::new().install(&app);
    runs(&runner, &site, new, &[("worker", old)], &[("worker", old)]);
    app.job(check).await.assert_succeeded();
    let warned = async || laravel::Result::<bool>::Ok(Site::find_or_fail(site.id).await?.running_release.is_some());
    assert!(warned().await?);

    for (says, still) in [("worker ?", true), ("web ?", true)] {
        app.travel(6.minutes());
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "site.current",
            FakeResponse::ok().stdout(format!("releases/{new}")).stdout(says),
        );
        app.job(CheckLiveRelease { deployment_id: run.id })
            .await
            .assert_succeeded();
        assert_eq!(warned().await?, still, "{says}");
    }
    app.travel(6.minutes());
    let runner = support::FakeRemote::new().install(&app);
    runs(&runner, &site, new, &[("worker", new)], &[("worker", new)]);
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
    assert!(!warned().await?);
    Ok(())
}

#[laravel::test]
async fn a_site_says_when_the_restart_did_not_bring_the_new_release(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let (old, new) = (&releases[0].sha, &releases[1].sha);
    let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    let check = Box::pin(interrupt(&mut site, run.clone(), "switch")).await?;
    let runner = support::FakeRemote::new().install(&app);
    runs(&runner, &site, new, &[("web", old)], &[("web", old)]);
    app.job(check).await.assert_succeeded();
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.current_release_id, Some(releases[1].id));
    assert_eq!(saved.running_release.as_deref(), Some(old.as_str()));
    actions::health::check_all(&sokmo_engine::FakeHealthChecker::always(200)).await?;
    let page = async || {
        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
            .page()
            .props["site"]["running_sha"]
            .clone()
    };
    assert_eq!(page().await, json!(old));

    // It asks again, but restarts no second time.
    let restarts =
        |runner: &sokmo_engine::FakeRunner| runner.keys().iter().filter(|key| *key == "site.restart").count();
    drop(queue);
    let queue = queue::fake();
    app.travel(6.minutes());
    Box::pin(recovery::recover_lost_runs()).await?;
    queue.assert_pushed_where::<CheckLiveRelease>(|job| job.deployment_id == run.id);
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
    assert_eq!(restarts(&runner), 1);
    assert!(Site::find_or_fail(site.id).await?.running_release.is_some());

    // The button restarts it, and the page is right at once.
    let runner = support::FakeRemote::new().install(&app);
    runs(&runner, &site, new, &[("web", old)], &[("web", new)]);
    app.post(format!("/sites/{}/restart", site.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(restarts(&runner), 2, "web and workers");
    assert_eq!(page().await, serde_json::Value::Null);
    Ok(())
}

#[laravel::test]
async fn a_site_without_a_release_has_nothing_to_restart(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        current_release_id: None::<u64>
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    let response = app
        .post(format!("/sites/{}/restart", site.public_id))
        .acting_as(&owner)
        .json(serde_json::json!({}))
        .await;
    response.assert_status(422);
    let said = response.json()["errors"]["daemon"][0].to_string();
    assert!(said.contains("nothing to restart yet"), "{said}");
    assert!(runner.keys().is_empty());
    let entry = serde_json::json!({ "action": "daemon.restart", "result": "succeeded" });
    app.assert_database_missing("audit_logs", entry).await;
    Ok(())
}

#[laravel::test]
async fn a_second_restart_does_not_start_before_the_first_is_done(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (other, _) = support::site_with_releases(&team, 1).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    let restart = async |site: &Site| {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(serde_json::json!({ "daemon": "web" }))
            .await
    };
    let first = laravel::cache::lock(&format!("site:restart:{}", site.id), 4.minutes())?;
    assert!(first.acquire().await?);
    let response = restart(&site).await;
    response.assert_status(422);
    let said = response.json()["errors"]["daemon"][0].to_string();
    assert!(said.contains("may still run"), "{said}");
    assert!(runner.keys().is_empty());
    restart(&other).await.assert_redirect();

    first.release().await?;
    // Each one gives its turn back.
    restart(&site).await.assert_redirect();
    restart(&site).await.assert_redirect();
    assert_eq!(runner.keys(), ["site.restart"; 3]);
    Ok(())
}

#[laravel::test]
async fn nothing_comes_between_the_web_server_and_the_workers(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    let runner = remote.install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    let restart = async |daemons| {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(daemons)
            .await
    };
    let another = async || {
        restart(json!({ "daemon": "web" })).await.assert_status(422);
    };
    let meanwhile = async {
        pause.started.notified().await;
        another().await;
        pause.resume.notify_one();
        pause.started.notified().await;
        another().await;
        pause.resume.notify_one();
    };
    let (both, ()) = tokio::join!(restart(json!({})), meanwhile);
    both.assert_redirect();
    assert_eq!(runner.keys(), ["site.restart"; 2]);
    Ok(())
}

#[laravel::test]
async fn the_workers_restart_only_in_the_turn_of_the_web_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    let runner = remote.install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    let url = format!("/sites/{}/restart", site.public_id);
    let meanwhile = async {
        pause.started.notified().await;
        let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 1.minutes()).unwrap();
        turn.force_release().await.unwrap();
        pause.resume.notify_one();
    };
    let (both, ()) = tokio::join!(app.post(url).acting_as(&owner).json(json!({})), meanwhile);
    both.assert_status(422);
    assert_eq!(runner.keys(), ["site.restart"]);
    Ok(())
}

#[laravel::test]
async fn a_restart_keeps_its_turn_when_the_browser_stops_waiting(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let restart = async || {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(json!({ "daemon": "worker" }))
            .await
    };
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.restart");
    remote.install(&app);
    tokio::select! {
        _ = restart() => panic!("the restart did not pause"),
        () = pause.started.notified() => {}
    }

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    restart().await.assert_status(422);
    assert!(runner.keys().is_empty());
    app.travel(9.minutes());
    restart().await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn the_check_of_a_release_does_not_restart_into_another_restart(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let (old, new) = (&releases[0].sha, &releases[1].sha);
    let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    let check = Box::pin(interrupt(&mut site, run.clone(), "switch")).await?;
    let asked = laravel::cache::lock(&format!("site:restart:{}", site.id), 4.minutes())?;
    assert!(asked.acquire().await?);
    let runner = support::FakeRemote::new().install(&app);
    runs(&runner, &site, new, &[("web", old)], &[("web", old)]);
    app.job(check).await.assert_succeeded();
    let restarts = || runner.keys().iter().filter(|key| *key == "site.restart").count();
    assert_eq!(restarts(), 0);
    assert!(Site::find_or_fail(site.id).await?.release_unknown());

    // The next check does it.
    asked.release().await?;
    app.travel(6.minutes());
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
    assert_eq!(restarts(), 1);
    assert!(!Site::find_or_fail(site.id).await?.release_unknown());
    Ok(())
}

#[laravel::test]
async fn the_check_of_a_release_does_not_repeat_a_restart_without_an_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let (old, new) = (&releases[0].sha, &releases[1].sha);
    let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    let check = Box::pin(interrupt(&mut site, run.clone(), "switch")).await?;
    let runner = support::FakeRemote::new().install(&app);
    let both = [("web", old.as_str()), ("worker", old.as_str())];
    // Only the first of the two gets no answer.
    let lost = std::sync::atomic::AtomicBool::new(false);
    runner.on(
        move |command| command.key == "site.restart" && !lost.swap(true, std::sync::atomic::Ordering::Relaxed),
        FakeResponse::exit(255),
    );
    runs(&runner, &site, new, &both, &both);
    app.job(check).await.assert_succeeded();
    let restarts = || runner.keys().iter().filter(|key| *key == "site.restart").count();
    assert_eq!(restarts(), 2, "web and workers, once each");
    assert!(Site::find_or_fail(site.id).await?.running_release.is_some());
    let turn = laravel::cache::lock(&format!("site:restart:{}", site.id), 1.minutes())?;
    assert!(!turn.acquire().await?, "the first may still run");

    app.travel(9.minutes());
    app.job(CheckLiveRelease { deployment_id: run.id })
        .await
        .assert_succeeded();
    assert_eq!(restarts(), 2, "web and workers, once each");
    Ok(())
}

#[laravel::test]
async fn a_restart_without_an_answer_keeps_its_turn(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let restart = async || {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(json!({ "daemon": "web" }))
            .await
    };
    let runner = support::FakeRemote::new().install(&app);
    let lost = [FakeResponse::exit(255), FakeResponse::killed(), FakeResponse::exit(124)];
    for (times, lost) in lost.into_iter().enumerate() {
        runner.forget_answers();
        runner.on_key("site.restart", lost);
        restart().await.assert_status(422);
        runner.forget_answers();
        runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
        restart().await.assert_status(422);
        assert_eq!(runner.keys().len(), 2 * times + 1);
        app.travel(9.minutes());
        restart().await.assert_redirect();
    }
    // The server's own no is an answer.
    runner.forget_answers();
    runner.on_key("site.restart", FakeResponse::exit(1));
    restart().await.assert_status(422);
    restart().await.assert_status(422);
    assert_eq!(runner.keys().len(), 8);
    Ok(())
}

#[laravel::test]
async fn a_restart_after_a_first_deploy_that_died_does_not_say_restarted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        current_release_id: None::<u64>,
        status: SiteStatus::Down,
    })
    .await?;
    let restart = async || {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(serde_json::json!({}))
            .await
    };
    // Without `current`, systemd starts nothing and does not call that a failure.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("inactive"));
    let response = restart().await;
    response.assert_status(422);
    let said = response.json()["errors"]["daemon"][0].to_string();
    assert!(said.contains("no release of this site"), "{said}");
    assert_eq!(runner.keys(), ["site.restart"], "no other question");

    // The panel only did not know it.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", FakeResponse::ok().stdout("active"));
    restart().await.assert_redirect();
    assert_eq!(runner.keys(), ["site.restart", "site.restart"]);
    Ok(())
}

#[laravel::test]
async fn a_php_site_restarts_only_its_workers(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        runtime: app::models::Runtime::Php,
        php_version: "8.4",
        binary_name: app::models::PHP_PROGRAM,
    })
    .await?;
    let run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
    let check = Box::pin(interrupt(&mut site, run, "switch")).await?;
    let runner = support::FakeRemote::new().install(&app);
    let (old, new) = (&releases[0].sha, &releases[1].sha);
    runs(&runner, &site, new, &[("worker", old)], &[("worker", new)]);
    app.job(check).await.assert_succeeded();
    let history = runner.history();
    // The web pages follow the link by themselves.
    assert!(!history[0].script.contains("-web.service"), "{}", history[0].script);
    let restarts: Vec<_> = history.iter().filter(|c| c.key == "site.restart").collect();
    assert_eq!(restarts.len(), 1);
    assert!(restarts[0].script.contains("-worker@1.service"));
    Ok(())
}

/// The server can have gone on to releases that the copy does not know, so the panel only says what runs there.
#[laravel::test]
async fn after_a_restore_the_check_of_a_release_restarts_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    // The deploy ran while the copy was made, or had failed before it.
    for ended in [false, true] {
        let (mut site, releases) = support::site_with_releases(&team, 2).await?;
        let (old, new) = (&releases[0].sha, &releases[1].sha);
        let mut run = actions::deployments::deploy(&site, &releases[1], Trigger::Push, Actor::GitHub).await?;
        if ended {
            Box::pin(interrupt(&mut site, run.clone(), "switch")).await?;
        } else {
            update!(run {
                status: DeploymentStatus::Running,
                started_at: laravel::now(),
            })
            .await?;
        }
        app.travel(1.minute());
        app.command("sokmo:after-restore").await.assert_successful();
        assert!(Site::find_or_fail(site.id).await?.release_unknown());
        let page = async || {
            let page = app.get(format!("/sites/{}", site.public_id)).acting_as(&owner).await;
            page.assert_inertia().page().props["site"].clone()
        };
        let runner = support::FakeRemote::new().install(&app);
        runs(&runner, &site, new, &[("web", old)], &[("web", new)]);
        for _ in 0..2 {
            app.travel(6.minutes());
            app.job(CheckLiveRelease { deployment_id: run.id })
                .await
                .assert_succeeded();
            let keys = runner.keys();
            assert!(!keys.iter().any(|key| key == "site.restart"), "{ended}: {keys:?}");
            if keys.len() == 1 {
                let saved = Site::find_or_fail(site.id).await?;
                assert_eq!(saved.current_release_id, Some(releases[1].id));
                assert_eq!(saved.running_release.as_deref(), Some(old.as_str()));
                let site = page().await;
                assert_eq!(site["running_sha"], json!(old));
                assert!(site["restored_at"].is_string(), "{site}");
            }
        }
        assert_eq!(page().await["running_sha"], json!(null));

        // A deploy of now is no old work.
        app.travel(1.minute());
        let mut site = Site::find_or_fail(site.id).await?;
        update!(site { status: SiteStatus::Up }).await?;
        let next = actions::deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
        let check = Box::pin(interrupt(&mut site, next, "switch")).await?;
        let runner = support::FakeRemote::new().install(&app);
        runs(&runner, &site, old, &[("web", new)], &[("web", old)]);
        app.job(check).await.assert_succeeded();
        assert!(runner.keys().iter().any(|key| key == "site.restart"));
    }
    Ok(())
}
