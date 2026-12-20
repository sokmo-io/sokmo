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
