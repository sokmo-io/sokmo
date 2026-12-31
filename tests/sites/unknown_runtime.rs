use app::actions::{database_passwords, database_programs, favicons, health, php_versions, recovery, site_redis};
use app::jobs::{
    ChangeDatabasePassword, ChangeSitePhp, ChangeSiteRedis, CheckLiveRelease, FetchFavicon, PushEnvironment,
    RemoveSite, RunDeployment, ServerUpkeep, SetUpSite, SyncSiteKeys,
};
use app::models::{
    Deployment, DeploymentStatus, HealthCheck, PhpChangeState, RedisChangeKind, RedisChangeState, RedisPlaces,
    RedisStep, Release, Server, SetupStatus, Site, SiteFavicon, SitePasswordChange, SitePhpChange, SiteRedisChange,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};
use sokmo_engine::FakeHealthChecker;

use crate::support;

async fn neighbours() -> laravel::Result<(Site, Site)> {
    let (_, team) = support::owner().await?;
    let (future, _) = support::site_with_releases(&team, 1).await?;
    let (mut known, _) = support::site_with_releases(&team, 1).await?;
    update!(known {
        server_id: future.server_id
    })
    .await?;
    Ok((future, known))
}

async fn newer(site: &Site) -> laravel::Result<()> {
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn health_checks(_app: Application) -> laravel::Result<()> {
    let (future, known) = neighbours().await?;
    newer(&future).await?;
    health::check_all(&FakeHealthChecker::always(200)).await?;
    assert_eq!(HealthCheck::query().pluck(HealthCheck::site_id).await?, [known.id]);
    Ok(())
}

#[laravel::test]
async fn favicons(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    newer(&future).await?;
    favicons::refresh_due().await?;
    queue.assert_pushed_times::<FetchFavicon>(1);
    assert_eq!(SiteFavicon::query().pluck(SiteFavicon::site_id).await?, [known.id]);
    Ok(())
}

#[laravel::test]
async fn setup(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (future, known) = neighbours().await?;
    update!(Site::query().filter(Site::id.is_in([future.id, known.id])) {
        setup_status: SetupStatus::Pending,
    })
    .await?;
    newer(&future).await?;
    database_programs::move_along().await?;
    queue.assert_pushed_times::<SetUpSite>(1);
    queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == known.id);
    app.job(SetUpSite { site_id: future.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    app.assert_database_has(
        "sites",
        json!({"id":future.id,"runtime":"future","setup_status":"pending"}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn deploy(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    let mut runs = Vec::new();
    for site in [&future, &known] {
        let release = Release::factory().for_(Release::site, site).create().await?;
        runs.push(support::deployed(site, &release, DeploymentStatus::Queued).await?);
    }
    newer(&future).await?;
    let runner = support::FakeRemote::new().install(&app);
    app.job(RunDeployment {
        deployment: runs[0].clone(),
    })
    .await
    .assert_succeeded();
    assert!(runner.keys().is_empty());
    queue.assert_not_pushed::<RunDeployment>();
    app.travel((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    assert_eq!(
        Deployment::find_or_fail(runs[1].id).await?.status,
        DeploymentStatus::Failed
    );
    let held = Deployment::find_or_fail(runs[0].id).await?;
    assert_eq!(held.status, DeploymentStatus::Queued);
    assert!(held.claim_id.is_none() && held.started_at.is_none() && held.finished_at.is_none());
    Ok(())
}

#[laravel::test]
async fn live_release(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (future, known) = neighbours().await?;
    let mut runs = Vec::new();
    for site in [&future, &known] {
        let release = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        runs.push(support::deployed(site, &release, DeploymentStatus::Failed).await?);
    }
    newer(&future).await?;
    for run in &runs {
        app.job(CheckLiveRelease { deployment_id: run.id })
            .await
            .assert_succeeded();
    }
    assert!(
        Deployment::find_or_fail(runs[0].id)
            .await?
            .release_check_started_at
            .is_none()
    );
    assert!(
        Deployment::find_or_fail(runs[1].id)
            .await?
            .release_check_started_at
            .is_some()
    );
    Ok(())
}

#[laravel::test]
async fn removal(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (future, known) = neighbours().await?;
    let runner = support::FakeRemote::new().install(&app);
    super::site_setup_job::removal_agent(&runner);
    update!(Server::query().filter(Server::id.eq(known.server_id)) {
        ssh_user: "sokmo", agent_private_key: "fake key",
    })
    .await?;
    let removal_id = laravel::str::uuid();
    update!(Site::query().filter(Site::id.is_in([future.id, known.id])) {
        removing_at: laravel::now(), removal_id,
    })
    .await?;
    newer(&future).await?;
    for site_id in [future.id, known.id] {
        Box::pin(
            app.job(RemoveSite {
                site_id,
                removal_id,
                instead: None,
            })
            .into_future(),
        )
        .await
        .assert_succeeded();
    }
    app.assert_model_missing(&known).await;
    app.travel((recovery::REMOVAL_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.removals, 0);
    app.assert_database_has(
        "sites",
        json!({"id":future.id,"runtime":"future","removal_id":removal_id,"removal_claimed":false}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn environment(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (future, known) = neighbours().await?;
    let environment_id = laravel::str::uuid();
    update!(Site::query().filter(Site::id.is_in([future.id, known.id])) {
        environment_pending_at: laravel::now(), environment_id,
    })
    .await?;
    newer(&future).await?;
    for site_id in [future.id, known.id] {
        app.job(PushEnvironment {
            site_id,
            environment_id,
        })
        .await
        .assert_succeeded();
    }
    assert!(Site::find_or_fail(known.id).await?.environment_pending_at.is_none());
    app.travel((recovery::ENVIRONMENT_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.environments, 0);
    app.assert_database_has(
        "sites",
        json!({"id":future.id,"runtime":"future","environment_id":environment_id,"environment_claimed":false}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn upkeep(app: Application) -> laravel::Result<()> {
    let (future, known) = neighbours().await?;
    let server_id = known.server_id;
    update!(Server::query().filter(Server::id.eq(server_id)) {
        ssh_user: "sokmo", agent_private_key: "fake key",
    })
    .await?;
    update!(Site::query().filter(Site::id.is_in([future.id, known.id])) { ssh_keys_version: 1 }).await?;
    newer(&future).await?;
    let runner = support::FakeRemote::new().install(&app);
    super::site_setup_job::removal_agent(&runner);
    app.job(SyncSiteKeys { site_id: future.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty());
    app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(known.id).await?.ssh_keys_synced_version, 1);
    app.assert_database_has(
        "sites",
        json!({"id":future.id,"runtime":"future","ssh_keys_synced_version":0}),
    )
    .await;
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.app_key").count(), 1);
    Ok(())
}

#[laravel::test]
async fn php(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    let mut changes = Vec::new();
    for site in [&future, &known] {
        changes.push(
            create!(SitePhpChange {
                site_id: site.id,
                actor: "Ada",
                from_version: "8.5",
                to_version: "8.4",
            })
            .await?,
        );
    }
    newer(&future).await?;
    php_versions::move_along().await?;
    queue.assert_pushed_times::<ChangeSitePhp>(1);
    queue.assert_pushed_where::<ChangeSitePhp>(|job| job.change_id == changes[1].id);
    app.job(ChangeSitePhp {
        change_id: changes[0].id,
    })
    .await
    .assert_succeeded();
    assert_eq!(
        SitePhpChange::find_or_fail(changes[0].id).await?.state,
        PhpChangeState::Queued
    );
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn redis(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    let mut changes = Vec::new();
    for site in [&future, &known] {
        changes.push(
            create!(SiteRedisChange {
                site_id: site.id,
                actor: "Ada",
                kind: RedisChangeKind::Add,
                limit_mb: Some(64),
                places: db::Json(RedisPlaces::default()),
                replaces: db::Json(Vec::new()),
                step: RedisStep::Server,
            })
            .await?,
        );
    }
    newer(&future).await?;
    site_redis::move_along().await?;
    queue.assert_pushed_times::<ChangeSiteRedis>(1);
    queue.assert_pushed_where::<ChangeSiteRedis>(|job| job.change_id == changes[1].id);
    app.job(ChangeSiteRedis {
        change_id: changes[0].id,
    })
    .await
    .assert_succeeded();
    assert_eq!(
        SiteRedisChange::find_or_fail(changes[0].id).await?.state,
        RedisChangeState::Queued
    );
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn database_passwords(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    let held = create!(SitePasswordChange { site_id: future.id }).await?;
    let next = create!(SitePasswordChange { site_id: known.id }).await?;
    newer(&future).await?;
    database_passwords::move_along().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    queue.assert_pushed_where::<ChangeDatabasePassword>(|job| job.change_id == next.id);
    app.job(ChangeDatabasePassword { change_id: held.id })
        .await
        .assert_succeeded();
    let saved = SitePasswordChange::find_or_fail(held.id).await?;
    assert!(saved.claim_id.is_none() && saved.finished_at.is_none());
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn tuning_refused(app: Application) -> laravel::Result<()> {
    use app::jobs::TuneServer;
    use app::models::{ServerRole, ServerTuning};
    use support::SignsIn as _;

    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = super::site_setup_job::ready_server(&team, ServerRole::AppDatabase).await?;
    let future = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .create()
        .await?;
    let known = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .create()
        .await?;
    update!(server.sites() { database: "local" }).await?;
    newer(&future).await?;
    app.post(format!("/servers/{}/tuning", server.public_id))
        .signed_in_as(&owner)
        .json(json!({"direction":"use","sites":[known.public_id]}))
        .await
        .assert_invalid_messages(&[(
            "tuning",
            "Sokmo cannot read the language of a site on this server. Update Sokmo before changing database addresses.",
        )]);
    assert!(ServerTuning::latest(server.id).await?.is_none());
    queue.assert_not_pushed::<TuneServer>();
    Ok(())
}

#[laravel::test]
async fn tuning_interrupted(app: Application) -> laravel::Result<()> {
    use app::jobs::TuneServer;
    use app::models::{ServerTuning, ServerTuningSite, TunedState, TuningDirection};

    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (future, known) = neighbours().await?;
    let run = create!(ServerTuning {
        server_id: future.server_id,
        direction: TuningDirection::Use,
        actor: "Ada",
        waits_since: laravel::now().minus(2.hours()),
    })
    .await?;
    let held = create!(ServerTuningSite {
        tuning_id: run.id,
        site_id: Some(future.id),
        name: &future.name,
        state: TunedState::Checking,
        write_tried: true,
        holds_site: true,
    })
    .await?;
    let next = create!(ServerTuningSite {
        tuning_id: run.id,
        site_id: Some(known.id),
        name: &known.name,
    })
    .await?;
    newer(&future).await?;
    app.job(TuneServer { tuning_id: run.id }).await.assert_succeeded();
    let run = ServerTuning::find_or_fail(run.id).await?;
    assert!(run.finished_at.is_none() && run.claim_id.is_none());
    let reason = run.error.unwrap();
    assert!(
        reason.contains(&future.name) && reason.contains("may have changed") && reason.contains("Update Sokmo"),
        "{reason}"
    );
    let held = ServerTuningSite::find_or_fail(held.id).await?;
    assert!(held.holds_site && held.finished_at.is_none());
    assert_eq!(
        ServerTuningSite::find_or_fail(next.id).await?.state,
        TunedState::Waiting
    );
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn tuning_goes_on_without_a_site_that_it_did_not_touch(app: Application) -> laravel::Result<()> {
    use app::jobs::TuneServer;
    use app::models::{ServerTuning, ServerTuningSite, TunedState, TuningDirection};

    let _queue = queue::fake();
    let _runner = support::FakeRemote::new().install(&app);
    let (future, known) = neighbours().await?;
    let run = create!(ServerTuning {
        server_id: future.server_id,
        direction: TuningDirection::Use,
        actor: "Ada",
    })
    .await?;
    for site in [&future, &known] {
        create!(ServerTuningSite {
            tuning_id: run.id,
            site_id: Some(site.id),
            name: &site.name,
        })
        .await?;
    }
    newer(&future).await?;
    app.job(TuneServer { tuning_id: run.id }).await.assert_succeeded();
    app.job(TuneServer { tuning_id: run.id }).await.assert_succeeded();
    let rows = ServerTuningSite::query()
        .filter(ServerTuningSite::tuning_id.eq(run.id))
        .order_by(ServerTuningSite::id)
        .get()
        .await?;
    assert_eq!(rows[0].state, TunedState::Left);
    assert!(rows[0].reason.as_ref().unwrap().contains("Update Sokmo"));
    assert_ne!(rows[1].state, TunedState::Waiting, "the next site had its turn");
    Ok(())
}

#[laravel::test]
async fn setup_name(app: Application) -> laravel::Result<()> {
    use super::site_setup_job::{TAKEN, ready_server, removal_agent, shop, stdin};
    use app::models::{LoginAccess, ServerRole, SiteDatabaseLogin};

    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let server = ready_server(&team, ServerRole::AppDatabase).await?;
    let known = shop(&app, &owner, &server, None).await?;
    let mut future = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .create()
        .await?;
    update!(future {
        database_role: "shop_2",
        user_name: "shop2"
    })
    .await?;
    create!(SiteDatabaseLogin {
        site_id: future.id,
        label: "Reports",
        username: "shop_3",
        access: LoginAccess::Read,
    })
    .await?;
    newer(&future).await?;
    runner.on(
        |command| command.key == "site.apply" && stdin(command).contains(r#""database":"shop""#),
        sokmo_engine::FakeResponse::exit(1).stderr(TAKEN),
    );
    Box::pin(app.job(SetUpSite { site_id: known.id }).into_future())
        .await
        .assert_succeeded();
    let known = Site::find_or_fail(known.id).await?;
    assert_eq!(known.setup_status, SetupStatus::Ok, "{:?}", known.setup_error);
    assert_eq!(known.database_name(), "shop_4");
    assert_eq!(known.unix_user(), "shop3");
    Ok(())
}

#[laravel::test]
async fn hosted_names(_app: Application) -> laravel::Result<()> {
    use app::actions::kept_databases;
    use app::models::{LoginAccess, SiteDatabaseLogin};

    let (future, known) = neighbours().await?;
    let host = Server::factory().create().team_id(known.team_id).await?;
    update!(Site::query().filter(Site::id.is_in([known.id, future.id])) { database_server_id: host.id }).await?;
    update!(Site::query().filter(Site::id.eq(future.id)) { database_role: "shop_2" }).await?;
    create!(SiteDatabaseLogin {
        site_id: future.id,
        label: "Reports",
        username: "shop_3",
        access: LoginAccess::Read,
    })
    .await?;
    newer(&future).await?;
    let names = kept_databases::taken_on_host(host.id).await?;
    assert!(names.contains(&"shop_2".to_owned()) && names.contains(&"shop_3".to_owned()));
    Ok(())
}
