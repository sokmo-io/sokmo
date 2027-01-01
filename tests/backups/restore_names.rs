use crate::support::{FakeRemote, backups::site, owner, s3};
use app::actions::{backup_plans, backups, restore_tests, restores};
use app::jobs::MoveRestore;
use app::models::{
    Backup, BackupEvery, BackupKind, BackupPlan, BackupRestore, BackupStatus, DeploymentStatus, Release, RestoreStatus,
    Site, SiteBuild,
};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

async fn queued(site: &Site) -> laravel::Result<u64> {
    let restore = create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored",
        actor: "Ada",
        status: RestoreStatus::Queued,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 4_i64,
    })
    .await?;
    Ok(restore.id)
}

pub(super) async fn unfamiliar_restore(site: &Site) -> laravel::Result<()> {
    let id = i64::try_from(queued(site).await?)?;
    db::query!("UPDATE backup_restores SET status = 'new_status' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_restore_leaves_the_others_in_both_teams_running(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = owner().await?;
    let (_, other) = owner().await?;
    let id = i64::try_from(queued(&site(&team).await?).await?)?;
    db::query!("UPDATE backup_restores SET status = 'new_status', site_id = NULL WHERE id = {id}")
        .update()
        .await?;
    let purpose = queued(&site(&team).await?).await?;
    let cause = queued(&site(&team).await?).await?;
    db::query!("UPDATE backup_restores SET purpose = 'new_purpose' WHERE id = {purpose}")
        .update()
        .await?;
    db::query!("UPDATE backup_restores SET stopping = 'new_cause' WHERE id = {cause}")
        .update()
        .await?;
    let same_team = queued(&site(&team).await?).await?;
    let other_team = queued(&site(&other).await?).await?;

    restores::move_along().await?;

    queue.assert_pushed_times::<MoveRestore>(2);
    for expected in [same_team, other_team] {
        queue.assert_pushed_where::<MoveRestore>(move |job| job.restore_id == expected);
    }
    let runner = FakeRemote::new().install(&app);
    for restore_id in [u64::try_from(id)?, purpose, cause] {
        app.job(MoveRestore { restore_id }).await.assert_succeeded();
    }
    assert!(runner.keys().is_empty());
    for row in [
        json!({"id":purpose, "purpose":"new_purpose", "status":"queued", "finished_at":null}),
        json!({"id":cause, "stopping":"new_cause", "status":"queued", "finished_at":null}),
    ] {
        app.assert_database_has("backup_restores", row).await;
    }
    app.assert_database_has(
        "backup_restores",
        json!({"id": id, "status": "new_status", "finished_at": null}),
    )
    .await;
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn the_next_restore_reaches_the_server_beside_unfamiliar_rows(app: Application) -> laravel::Result<()> {
    let restores = Box::pin(crate::restores::Restores::new(app)).await?;
    let world = &restores.world;
    let odd = queued(&site(&world.team).await?).await?;
    db::query!("UPDATE backup_restores SET status = 'new_status' WHERE id = {odd}")
        .update()
        .await?;
    let wanted = restores.requested().await?;
    Box::pin(app::console::move_restores_along()).await?;
    Box::pin(restores.sent()).await?;
    assert!(BackupRestore::find_or_fail(wanted.id).await?.job_id.is_some());
    world
        .app
        .assert_database_has(
            "backup_restores",
            json!({"id":odd, "status":"new_status", "job_id":null}),
        )
        .await;
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_restore_holds_the_site_until_it_ends(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = owner().await?;
    let shop = site(&team).await?;
    let id = i64::try_from(queued(&shop).await?)?;
    let storage = s3::connection(&team, "https://storage.example.com").await?;
    let now = laravel::now().timestamp();
    let backup = create!(Backup {
        team_id: team.id,
        site_id: Some(shop.id),
        server_id: Some(shop.server_id),
        storage_connection_id: Some(storage.id),
        kind: BackupKind::Database,
        site_name: &shop.name,
        domain: &shop.domain,
        database_name: "shop",
        actor: "Ada",
        status: BackupStatus::Succeeded,
        bytes: Some(4_i64),
        public_key: "age1",
        started_at: Some(now),
        finished_at: Some(now),
    })
    .await?;
    let other = site(&team).await?;
    let waiting = queued(&other).await?;
    let other_id = i64::try_from(waiting)?;
    let server = i64::try_from(shop.server_id)?;
    db::query!("UPDATE backup_restores SET server_id = {server} WHERE id = {other_id}")
        .update()
        .await?;
    for (status, purpose, stopping) in [
        ("queued", "new_purpose", None),
        ("switching", "weekly_test", Some("new_cause")),
        ("new_status", "keep", None),
    ] {
        db::query!(
            "UPDATE backup_restores SET status = {status}, purpose = {purpose}, stopping = {stopping},
                claimed_at = updated_at WHERE id = {id}"
        )
        .update()
        .await?;
        app.get(format!("/sites/{}/backups", shop.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("backups.tests.unknown_restore", true)
            .equals("backups.restore", json!(null));
        assert!(restores::current(&shop).await?.is_none());
        assert!(restores::before_removal(&shop, true).await.is_err());
        assert!(restores::switching(&shop).await?);
        assert_eq!(
            restores::held_by_switch(&shop).await?.unwrap().to_string(),
            "This version of Sokmo cannot read an unfinished restore of this site. Update Sokmo, then deploy again."
        );
        assert!(!restores::wait_for_switch(&shop).await?);
        app.post(format!("/backups/{}/restore", backup.public_id))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["restore"]);
        app.post(format!("/sites/{}/restore-tests", shop.public_id))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["test"]);
        assert!(!restores::advance(&FakeRemote::new(), &Resolver::default(), waiting).await?);
        app.assert_database_has(
            "backup_restores",
            json!({"id": waiting, "status": "queued", "claimed_at": null}),
        )
        .await;
    }
    db::query!("UPDATE backup_restores SET finished_at = updated_at WHERE id = {id}")
        .update()
        .await?;
    assert!(!restores::switching(&shop).await?);
    assert!(restores::held_by_switch(&shop).await?.is_none());
    assert!(restores::wait_for_switch(&shop).await?);
    restores::request(&user, &backup).await?;
    restore_tests::start_now(&user, &shop).await?;
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn an_unfamiliar_job_releases_the_server_after_the_limit_but_keeps_its_site(
    app: Application,
) -> laravel::Result<()> {
    let world = crate::support::backups::World::ready(app).await?;
    let mut other = site(&world.team).await?;
    update!(other {
        server_id: world.site.server_id
    })
    .await?;
    let backup = world.request().await?;
    let test = i64::try_from(queued(&other).await?)?;
    let now = laravel::now().timestamp();
    db::query!(
        "UPDATE backup_restores SET status = 'new_status', job_id = public_id, sent_at = {now} WHERE id = {test}"
    )
    .update()
    .await?;

    world.app.travel(12.hours());
    assert!(!world.start(&backup).await?.1);
    world.app.travel(1.hour());
    assert!(world.start(&backup).await?.1);
    assert!(restores::switching(&other).await?);
    Ok(())
}

/// A worker stopped before it sent the job, and only a newer version can finish the backup.
#[laravel::test(app = s3::local_storage)]
async fn a_backup_of_an_unknown_language_does_not_hold_the_server_for_ever(app: Application) -> laravel::Result<()> {
    let world = crate::support::backups::World::ready(app).await?;
    let mut other = site(&world.team).await?;
    update!(other {
        server_id: world.site.server_id
    })
    .await?;
    let backup = world.request().await?;
    let now = laravel::now().timestamp();
    update!(Backup::query().filter(Backup::id.eq(backup.id)) {
        status: BackupStatus::Running,
        started_at: Some(now),
        job_id: Some(laravel::str::uuid()),
    })
    .await?;
    let id = world.site.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let restore = queued(&other).await?;
    // Its turn ends at once here, because the server is offline.
    let had_its_turn = async || -> laravel::Result<bool> {
        let remote = FakeRemote::new().refusing("offline");
        restores::advance(&remote, &Resolver::default(), restore).await?;
        Ok(BackupRestore::find_or_fail(restore).await?.status != RestoreStatus::Queued)
    };
    assert!(!had_its_turn().await?, "the job can still run");
    world.app.travel(20.hours());
    assert!(had_its_turn().await?);
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Running);
    Ok(())
}

async fn scheduled_copy(shop: &Site) -> laravel::Result<(BackupPlan, i64)> {
    let now = laravel::now().timestamp();
    let plan = create!(BackupPlan {
        team_id: shop.team_id,
        site_id: shop.id,
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        turned_on_at: Some(now),
        next_test_at: Some(now),
    })
    .await?;
    let backup = create!(Backup {
        team_id: shop.team_id,
        site_id: Some(shop.id),
        server_id: Some(shop.server_id),
        kind: BackupKind::Database,
        site_name: &shop.name,
        domain: &shop.domain,
        database_name: "shop",
        database_kind: &shop.database_kind,
        actor: "The schedule",
        status: BackupStatus::Succeeded,
        first: true,
        public_key: "age1",
        started_at: Some(now),
        finished_at: Some(now),
        restore_tested_at: Some(now),
    })
    .await?;
    Ok((plan, i64::try_from(backup.id)?))
}

#[laravel::test]
async fn both_backup_pages_open_with_an_unfamiliar_first_test(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let shop = site(&team).await?;
    let (_, copy) = scheduled_copy(&shop).await?;
    let test = i64::try_from(queued(&shop).await?)?;
    for (status, purpose, stopping) in [
        ("queued", "new_purpose", None),
        ("queued", "weekly_test", Some("new_cause")),
        ("new_status", "weekly_test", None),
    ] {
        db::query!(
            "UPDATE backup_restores SET purpose = {purpose}, status = {status}, stopping = {stopping},
                backup_id = {copy}, tables = 9 WHERE id = {test}"
        )
        .update()
        .await?;
        app.get("/backups")
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("sites.0.id", shop.public_id)
            .missing("sites.0.first");
        crate::backup_names::coverage_pages(&app, &user, &shop).await?;
    }
    app.get(format!("/sites/{}/backups", shop.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("backups.tests.unknown_restore", true)
        .equals("backups.tests.running", json!(null))
        .equals("backups.rows.0.tested_tables", json!(null));
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_weekly_test_stays_as_it_is_when_the_schedule_stops(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = owner().await?;
    let shop = site(&team).await?;
    let id = queued(&shop).await?;
    let test = i64::try_from(id)?;
    let (plan, copy) = scheduled_copy(&shop).await?;
    db::query!("UPDATE backup_restores SET status = 'new_status' WHERE id = {test}")
        .update()
        .await?;
    restore_tests::start_due().await?;
    assert_eq!(BackupPlan::find_or_fail(plan.id).await?.next_test_at, plan.next_test_at);
    db::query!(
        "UPDATE backup_restores SET purpose = 'weekly_test', status = 'new_status', backup_id = {copy}
         WHERE id = {test}"
    )
    .update()
    .await?;
    backups::go_on(shop.server_id).await?;
    restores::move_along().await?;
    queue.assert_not_pushed::<MoveRestore>();
    assert!(!restores::advance(&FakeRemote::new(), &Resolver::default(), id).await?);
    restore_tests::after_job(id).await?;
    db::query!("UPDATE backup_restores SET job_id = public_id WHERE id = {test}")
        .update()
        .await?;
    restore_tests::make_way(&FakeRemote::new(), &[shop.server_id]).await?;
    app.assert_database_has(
        "backup_restores",
        json!({"id": id, "status": "new_status", "stopping": null}),
    )
    .await;
    db::query!("UPDATE backup_restores SET job_id = NULL, status = 'queued', stopping = 'new_cause' WHERE id = {test}")
        .update()
        .await?;
    let off = backup_plans::Choice {
        every: BackupEvery::Off,
        keep_days: 14,
        storage: None,
        new_sites: None,
    };
    backup_plans::configure(&user, vec![shop.public_id], &off, "UTC", &|| Ok(())).await?;
    app.assert_database_has(
        "backup_restores",
        json!({"id": id, "status": "queued", "stopping": "new_cause", "finished_at": null}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn unknown_runtime_restores(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = owner().await?;
    let future = site(&team).await?;
    let mut known = site(&team).await?;
    update!(known {
        server_id: future.server_id
    })
    .await?;
    let first = queued(&future).await?;
    let next = queued(&known).await?;
    let id = future.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    restores::move_along().await?;
    queue.assert_pushed_times::<MoveRestore>(1);
    queue.assert_pushed_where::<MoveRestore>(|job| job.restore_id == next);
    let remote = FakeRemote::new().refusing("offline");
    assert!(!restores::advance(&remote, &Resolver::default(), first).await?);
    let held = BackupRestore::find_or_fail(first).await?;
    assert_eq!(held.status, RestoreStatus::Queued);
    assert!(held.claimed_at.is_none());
    update!(BackupRestore::query().filter(BackupRestore::id.eq(first)) {
        status: RestoreStatus::Switching,
    })
    .await?;
    restores::move_along().await?;
    app.assert_database_has(
        "backup_restores",
        json!({"id":first,"status":"switching","finished_at":null}),
    )
    .await;
    let job = laravel::str::uuid();
    update!(BackupRestore::query().filter(BackupRestore::id.eq(first)) {
        status: RestoreStatus::Restoring,
        purpose: app::models::RestorePurpose::WeeklyTest,
        job_id: Some(job),
        sent_at: laravel::now().minus(24.hours()),
    })
    .await?;
    restore_tests::make_way(&remote, &[known.server_id]).await?;
    restores::advance(&remote, &Resolver::default(), first).await?;
    let held = BackupRestore::find_or_fail(first).await?;
    assert_eq!(held.job_id, Some(job));
    assert!(held.stopping.is_none() && held.finished_at.is_none());
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    restores::advance(&remote, &Resolver::default(), next).await?;
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 1);
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_program_holds_only_its_queued_weekly_test(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = owner().await?;
    let mut mysql = site(&team).await?;
    update!(mysql { database_kind: "mysql" }).await?;
    let mut postgres = site(&team).await?;
    update!(postgres {
        server_id: mysql.server_id
    })
    .await?;
    let weekly = async |shop: &Site| -> laravel::Result<u64> {
        let (_, copy) = scheduled_copy(shop).await?;
        let test = queued(shop).await?.cast_signed();
        db::query!("UPDATE backup_restores SET purpose = 'weekly_test', backup_id = {copy} WHERE id = {test}")
            .update()
            .await?;
        Ok(test.cast_unsigned())
    };
    let waits = weekly(&mysql).await?;
    let next = weekly(&postgres).await?;
    crate::support::upgrading_mysql(mysql.server_id).await?;
    let remote = FakeRemote::new().refusing("offline");
    let resolver = Resolver::default();
    restores::advance(&remote, &resolver, waits).await?;
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    let held = BackupRestore::find_or_fail(waits).await?;
    assert_eq!(held.status, RestoreStatus::Queued);
    assert!(held.claimed_at.is_none() && held.job_id.is_none());
    restores::advance(&remote, &resolver, next).await?;
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 1);
    Ok(())
}

#[laravel::test]
async fn unknown_runtime_weekly_test(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = owner().await?;
    let future = site(&team).await?;
    let mut known = site(&team).await?;
    update!(known {
        server_id: future.server_id
    })
    .await?;
    let first = queued(&future).await?;
    let (_, copy) = scheduled_copy(&known).await?;
    let test = queued(&known).await?.cast_signed();
    db::query!("UPDATE backup_restores SET purpose = 'weekly_test', backup_id = {copy} WHERE id = {test}")
        .update()
        .await?;
    let id = future.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let remote = FakeRemote::new().refusing("offline");
    restores::advance(&remote, &Resolver::default(), test.cast_unsigned()).await?;
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(BackupRestore::find_or_fail(first).await?.status, RestoreStatus::Queued);
    Ok(())
}

#[laravel::test]
async fn a_build_waiting_for_its_place_lets_another_site_test_its_backup(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = owner().await?;
    let other = site(&team).await?;
    let mut known = site(&team).await?;
    update!(known {
        server_id: other.server_id
    })
    .await?;
    let release = Release::factory().for_(Release::site, &other).create().await?;
    let deploy = crate::support::deployed(&other, &release, DeploymentStatus::Queued).await?;
    let build = create!(SiteBuild {
        deployment_id: deploy.id,
        site_id: other.id,
        server_id: other.server_id,
        memory_mib: 600,
    })
    .await?;
    let (_, copy) = scheduled_copy(&known).await?;
    let test = queued(&known).await?.cast_signed();
    db::query!("UPDATE backup_restores SET purpose = 'weekly_test', backup_id = {copy} WHERE id = {test}")
        .update()
        .await?;
    let remote = FakeRemote::new().refusing("offline");
    let resolver = Resolver::default();
    restores::advance(&remote, &resolver, test.cast_unsigned()).await?;
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 0);

    let id = other.id.cast_signed();
    db::query!("UPDATE sites SET builds_on = 'cloud' WHERE id = {id}")
        .update()
        .await?;
    super::backup_names::scheduled(&other).await?;
    restores::advance(&remote, &resolver, test.cast_unsigned()).await?;
    assert_eq!(remote.connections.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(SiteBuild::find_or_fail(build.id).await?.is_open());
    Ok(())
}
