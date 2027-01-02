use super::*;
use crate::support::{
    SignsIn as _,
    backups::World,
    s3::{self, local_storage},
};
use app::actions::{backup_keys, backup_plans, restore_tests};
use app::models::{Backup, BackupEvery, BackupKind, BackupPlan, BackupRestore, BackupStatus};

async fn plan(site: &Site, storage: u64) -> laravel::Result<BackupPlan> {
    create!(BackupPlan {
        team_id: site.team_id,
        site_id: site.id,
        storage_connection_id: storage,
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        turned_on_at: laravel::now(),
        next_run_at: laravel::now(),
        next_test_at: laravel::now(),
    })
    .await
}

#[laravel::test]
async fn a_due_backup_keeps_its_turn_and_uses_the_current_server(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let _queue = queue::fake();
    let team = Team::find_or_fail(site.team_id).await?;
    let storage = s3::connection(&team, "https://storage.example.com").await?;
    let (_, key) = backup_keys::download(&user, &team).await?;
    backup_keys::saved(&team, &key).await?;
    let plan = plan(&site, storage.id).await?;
    let row = site_move::begin(&site, &to, &user).await?;
    app.post(format!("/sites/{}/backups", site.public_id))
        .signed_in_as(&user)
        .json(json!({"storage":storage.public_id}))
        .await
        .assert_invalid_messages(&[("backup", MESSAGE)]);
    app.post(format!("/sites/{}/storage", site.public_id))
        .signed_in_as(&user)
        .json(json!({"connection":storage.public_id}))
        .await
        .assert_invalid_messages(&[("key", MESSAGE)]);
    app.put("/backup-plans")
        .signed_in_as(&user)
        .json(json!({"sites":[site.public_id],"every":"off"}))
        .await
        .assert_invalid_messages(&[("plan", MESSAGE)]);
    backup_plans::start_due().await?;
    assert_eq!(BackupPlan::find_or_fail(plan.id).await?.next_run_at, plan.next_run_at);
    assert!(!Backup::query().exists().await?);
    update!(site { server_id: to.id }).await?;
    site_move::finish(&row).await?;
    backup_plans::start_due().await?;
    backup_plans::start_due().await?;
    assert_eq!(Backup::query().count().await?, 1);
    assert_eq!(Backup::query().first_or_fail().await?.server_id, Some(to.id));
    Ok(())
}

#[laravel::test(app=local_storage)]
async fn a_backup_in_the_queue_waits_and_then_starts_on_the_new_server(app: Application) -> laravel::Result<()> {
    let (owner, mut site, to) = shop().await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let s3 = s3::FakeS3::start();
    let connection = s3::connection(&team, &s3.endpoint).await?;
    let world = World {
        app,
        queue: queue::fake(),
        owner,
        team,
        site: site.clone(),
        connection,
        s3,
    };
    world.save_key().await?;
    let row = site_move::begin(&site, &to, &world.owner).await?;
    let key = app::models::BackupKey::query().first_or_fail().await?;
    let backup = create!(Backup {
        team_id: site.team_id,
        site_id: site.id,
        server_id: site.server_id,
        storage_connection_id: world.connection.id,
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        actor: "Owner",
        status: BackupStatus::Queued,
        public_key: key.public_key
    })
    .await?;
    assert!(!world.start(&backup).await?.1);
    assert_eq!(world.latest().await?.status, BackupStatus::Queued);
    update!(site { server_id: to.id }).await?;
    site_move::finish(&row).await?;
    assert!(world.start(&backup).await?.1);
    let started = world.latest().await?;
    assert_eq!(started.server_id, Some(to.id));
    assert_eq!(started.status, BackupStatus::Running);
    Ok(())
}

#[laravel::test]
async fn a_queued_backup_waits_only_for_the_current_database_server(_app: Application) -> laravel::Result<()> {
    use app::actions::backups::move_along;
    use app::jobs::StartBackup;

    let (_, mut site, to) = shop().await?;
    let queue = queue::fake();
    let old = site.server_id;
    let waiting = create!(Backup {
        team_id: site.team_id,
        site_id: site.id,
        server_id: old,
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        actor: "Owner",
        status: BackupStatus::Queued,
        public_key: "example"
    })
    .await?;
    update!(site { server_id: to.id }).await?;
    let mut running = create!(Backup {
        team_id: site.team_id,
        server_id: to.id,
        kind: BackupKind::Database,
        site_name: "Other",
        domain: "other.example.com",
        database_name: "other",
        actor: "Owner",
        status: BackupStatus::Running,
        public_key: "example"
    })
    .await?;
    move_along(&Default::default()).await?;
    queue.assert_not_pushed::<StartBackup>();

    update!(running { server_id: old }).await?;
    move_along(&Default::default()).await?;
    queue.assert_pushed_where::<StartBackup>(|job| job.backup_id == waiting.id);
    Ok(())
}

#[laravel::test]
async fn restores_and_their_tests_wait_for_the_move(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let _queue = queue::fake();
    let team = Team::find_or_fail(site.team_id).await?;
    let storage = s3::connection(&team, "https://storage.example.com").await?;
    let backup = create!(Backup {
        team_id: site.team_id,
        site_id: site.id,
        server_id: site.server_id,
        storage_connection_id: storage.id,
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        actor: "Owner",
        status: BackupStatus::Succeeded,
        public_key: "example",
        postgres_version: 18_i16,
        bytes: 100_i64,
        started_at: laravel::now(),
        finished_at: laravel::now()
    })
    .await?;
    let plan = plan(&site, storage.id).await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let restore = || {
        app.post(format!("/backups/{}/restore", backup.public_id))
            .signed_in_as(&user)
            .json(json!({}))
    };
    restore().await.assert_invalid_messages(&[("restore", MESSAGE)]);
    app.post(format!("/sites/{}/restore-tests", site.public_id))
        .signed_in_as(&user)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("test", MESSAGE)]);
    restore_tests::start_due().await?;
    assert_eq!(BackupPlan::find_or_fail(plan.id).await?.next_test_at, plan.next_test_at);
    assert!(!BackupRestore::query().exists().await?);
    site_move::call_off(&row, "Stay here.").await?;
    restore().await.assert_redirect();
    assert_eq!(BackupRestore::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn queued_copies_end_when_the_app_leaves_its_managed_database(app: Application) -> laravel::Result<()> {
    use crate::site_setup_job::{NEW_URL, live_with_remote_database};
    use app::actions::{backups, restores};
    use app::models::RestoreStatus;

    let (user, team) = support::owner().await?;
    let _queue = queue::fake();
    let site = live_with_remote_database(&team).await?;
    let server = site.database_server_id.unwrap();
    let backup = create!(Backup {
        team_id: team.id,
        site_id: site.id,
        server_id: server,
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        actor: "Owner",
        status: BackupStatus::Queued,
        public_key: "example"
    })
    .await?;
    let restore = create!(BackupRestore {
        team_id: team.id,
        site_id: site.id,
        server_id: server,
        site_name: &site.name,
        domain: &site.domain,
        database_name: site.database_name(),
        restored_name: "restored",
        actor: "Owner",
        status: RestoreStatus::Queued,
        backup_at: laravel::now(),
        backup_bytes: 100_i64,
    })
    .await?;
    support::FakeRemote::new().install(&app);
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&user)
        .json(json!({"key":"DATABASE_URL","value":NEW_URL}))
        .await
        .assert_redirect();
    Box::pin(app.job(support::environment_job(&site).await?).into_future())
        .await
        .assert_succeeded();
    let changed = Site::find_or_fail(site.id).await?;
    assert!(!changed.uses_program());
    assert!(changed.database_server_id.is_none());

    let host = Server::find_or_fail(server).await?;
    let other = Site::factory().recycle(&team).recycle(&host).create().await?;
    let test = create!(BackupRestore {
        team_id: team.id,
        site_id: other.id,
        server_id: server,
        site_name: &other.name,
        domain: &other.domain,
        database_name: other.database_name(),
        restored_name: "test_copy",
        actor: "Owner",
        purpose: app::models::RestorePurpose::TestNow,
        status: RestoreStatus::Restoring,
        job_id: laravel::str::uuid7(),
        sent_at: laravel::now(),
        backup_at: laravel::now(),
        backup_bytes: 100_i64,
    })
    .await?;
    let remote = support::FakeRemote::new();
    assert!(!Box::pin(backups::start(&remote, &Default::default(), backup.id)).await?);
    assert!(!Box::pin(restores::advance(&remote, &Default::default(), restore.id)).await?);
    assert!(remote.asked.lock().unwrap().is_empty());
    let running = BackupRestore::find_or_fail(test.id).await?;
    assert_eq!(running.job_id, test.job_id);
    assert!(running.stopping.is_none());
    let ended = Backup::find_or_fail(backup.id).await?;
    assert_eq!(ended.server_id, Some(server));
    assert_eq!(ended.status, BackupStatus::Stopped);
    let ended = BackupRestore::find_or_fail(restore.id).await?;
    assert_eq!(ended.server_id, Some(server));
    assert_eq!(ended.status, RestoreStatus::Removed);
    Ok(())
}

#[laravel::test]
async fn both_schedulers_skip_a_moving_site_in_the_due_query(_app: Application) -> laravel::Result<()> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (user, site, to) = shop().await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let storage = s3::connection(&team, "https://storage.example.com").await?;
    plan(&site, storage.id).await?;
    site_move::begin(&site, &to, &user).await?;
    let queries = Arc::new(AtomicUsize::new(0));
    let count = queries.clone();
    db::listen(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    backup_plans::start_due().await?;
    assert_eq!(queries.swap(0, Ordering::Relaxed), 2);
    restore_tests::start_due().await?;
    assert_eq!(queries.load(Ordering::Relaxed), 1);
    Ok(())
}

#[laravel::test]
async fn queued_recovery_stays_with_the_confirmed_missing_database(_app: Application) -> laravel::Result<()> {
    use app::actions::restores;
    use app::models::RestoreStatus;

    let (_, mut site, to) = shop().await?;
    let remote = support::FakeRemote::new();
    for database in ["none", "server"] {
        let restore = create!(BackupRestore {
            team_id: site.team_id,
            site_id: site.id,
            server_id: site.server_id,
            site_name: &site.name,
            domain: &site.domain,
            database_name: site.database_name(),
            restored_name: "restored",
            actor: "Owner",
            status: RestoreStatus::RecoveryQueued,
            backup_at: laravel::now(),
            backup_bytes: 100_i64,
        })
        .await?;
        update!(site {
            database,
            database_server_id: (database == "server").then_some(to.id)
        })
        .await?;
        assert!(!Box::pin(restores::advance(&remote, &Default::default(), restore.id)).await?);
        let ended = BackupRestore::find_or_fail(restore.id).await?;
        assert_eq!(ended.status, RestoreStatus::Removed);
        assert_eq!(ended.server_id, Some(site.server_id));
        assert!(remote.asked.lock().unwrap().is_empty());
    }
    Ok(())
}
