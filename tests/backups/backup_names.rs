use crate::backup_retention::{clean, good, path, world};
use crate::support::backups::{World, confirmed, job, remote, server, site};
use crate::support::{FakeRemote, owner, s3};
use app::actions::{after_restore, backup_plans, backups, restore_tests, restores, retention};
use app::jobs::{FollowBackup, RemoveSite, StartBackup};
use app::models::{
    Backup, BackupEvery, BackupKind, BackupPlan, BackupRestore, BackupStatus, BackupTrigger, RestoreStatus, Site,
    VisitorAnswer, VisitorChoice, VisitorQuestion,
};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};
use sokmo_engine::FakeRunner;

#[test]
fn a_new_kind_has_a_neutral_name_for_history() {
    let kind: BackupKind = serde_json::from_value(json!("new_kind")).unwrap();
    assert_eq!(json!(kind), "unknown");
}

#[test]
fn a_new_status_has_a_neutral_name_for_history() {
    let status: BackupStatus = serde_json::from_value(json!("new_status")).unwrap();
    assert_eq!(json!(status), "unknown");
}

#[test]
fn a_new_trigger_has_a_neutral_name_for_history() {
    let trigger: BackupTrigger = serde_json::from_value(json!("before_a_change")).unwrap();
    assert_eq!(json!(trigger), "unknown");
}

pub(super) async fn queued(site: &Site) -> laravel::Result<u64> {
    insert(site, BackupStatus::Queued).await
}

/// One of the schedule, whose time has come.
pub(super) async fn scheduled(site: &Site) -> laravel::Result<u64> {
    let id = queued(site).await?;
    update!(Backup::query().filter(Backup::id.eq(id)) {
        trigger: BackupTrigger::Schedule
    })
    .await?;
    Ok(id)
}

async fn insert(site: &Site, status: BackupStatus) -> laravel::Result<u64> {
    let backup = create!(Backup {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        actor: "Ada",
        status,
        public_key: "age1",
    })
    .await?;
    Ok(backup.id)
}

/// It has not reached a server, so only its site waits for it.
async fn queued_as_unknown(site: &Site) -> laravel::Result<u64> {
    // A site can have one with a known status beside it, but not two of those.
    insert(site, BackupStatus::Unknown).await
}

#[laravel::test]
async fn an_unfamiliar_replacement_stops_removal_before_it_stops_a_backup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = owner().await?;
    let mut shop = site(&team).await?;
    let backup = queued(&shop).await?;
    create!(VisitorAnswer {
        server_id: shop.server_id,
        question: VisitorQuestion::Domain,
        answer: VisitorChoice::Site,
        site_id: Some(shop.id),
    })
    .await?;
    let removal_id = laravel::str::uuid();
    update!(shop {
        removing_at: laravel::now(),
        removal_id,
    })
    .await?;
    let remote = remote(&server("0.17.0"));
    let connections = remote.connections.clone();
    remote.install(&app);
    app.job(RemoveSite {
        site_id: shop.id,
        removal_id,
        instead: Some(serde_json::from_value(json!({"answer":"redirect"}))?),
    })
    .await
    .assert_succeeded();
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(Backup::find_or_fail(backup).await?.status, BackupStatus::Queued);
    let site = Site::find_or_fail(shop.id).await?;
    assert_eq!(
        site.removal_error.as_deref(),
        Some("Update Sokmo before changing what visitors see on this server.")
    );
    Ok(())
}

#[laravel::test]
async fn the_loop_leaves_unfamiliar_jobs_alone_and_starts_both_teams(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = owner().await?;
    let (_, other) = owner().await?;
    let kind = i64::try_from(queued(&site(&team).await?).await?)?;
    let status = i64::try_from(queued(&site(&team).await?).await?)?;
    db::query!("UPDATE backups SET kind = 'new_kind', first = true WHERE id = {kind}")
        .update()
        .await?;
    let now = laravel::now().timestamp();
    db::query!("UPDATE backups SET status = 'new_status', upload_open = true, clean_up_at = {now} WHERE id = {status}")
        .update()
        .await?;
    let same_team = queued(&site(&team).await?).await?;
    let other_team = queued(&site(&other).await?).await?;
    let resolver = Resolver::default();
    backups::move_along(&resolver).await?;
    queue.assert_pushed_times::<StartBackup>(2);
    for expected in [same_team, other_team] {
        queue.assert_pushed_where::<StartBackup>(move |job| job.backup_id == expected);
    }
    queue.assert_not_pushed::<FollowBackup>();
    assert!(!backups::start(&FakeRemote::new(), &resolver, u64::try_from(kind)?).await?);
    backups::clean_up(&resolver, u64::try_from(status)?).await?;
    after_restore::close_unfinished().await?;
    app.assert_database_has(
        "backups",
        json!({"id": kind, "kind": "new_kind", "status": "queued", "finished_at": null}),
    )
    .await;
    app.assert_database_has(
        "backups",
        json!({"id": status, "status": "new_status", "upload_open": true}),
    )
    .await;
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn old_backup_jobs_leave_new_names_and_the_next_backup_finishes(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let kind = queued(&site(&world.team).await?).await?;
    let status = queued(&site(&world.team).await?).await?;
    db::query!("UPDATE backups SET kind = 'new_kind' WHERE id = {kind}")
        .update()
        .await?;
    db::query!("UPDATE backups SET status = 'new_status' WHERE id = {status}")
        .update()
        .await?;
    let runner = FakeRemote::new().install(&world.app);
    for backup_id in [kind, status] {
        world.app.job(StartBackup { backup_id }).await.assert_succeeded();
        world.app.job(FollowBackup { backup_id }).await.assert_succeeded();
    }
    assert!(runner.keys().is_empty());
    let (done, _) = Box::pin(world.finished()).await?;
    assert_eq!(done.site_id, Some(world.site.id));
    world
        .app
        .assert_database_has("backups", json!({"id":kind,"kind":"new_kind","status":"queued"}))
        .await;
    world
        .app
        .assert_database_has("backups", json!({"id":status,"status":"new_status"}))
        .await;
    Ok(())
}

/// Who or what asked for it changes nothing about the backup itself.
#[laravel::test(app = s3::local_storage)]
async fn a_backup_with_a_new_trigger_runs_like_any_other(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut first = world.request().await?;
    update!(first {
        stopping: Some(app::models::StopCause::Deploy)
    })
    .await?;
    let id = first.id.cast_signed();
    db::query!("UPDATE backups SET trigger = 'before_a_change' WHERE id = {id}")
        .update()
        .await?;
    // A deploy put it off. The next one does not get a name that this version cannot read.
    world.start(&Backup::find_or_fail(first.id).await?).await?;
    let again = world.latest().await?;
    assert_eq!(
        (again.status, again.trigger),
        (BackupStatus::Queued, BackupTrigger::Manual)
    );
    world
        .app
        .assert_database_has(
            "backups",
            json!({"id":id,"trigger":"before_a_change","status":"stopped"}),
        )
        .await;

    let next = again.id.cast_signed();
    db::query!("UPDATE backups SET trigger = 'before_a_change' WHERE id = {next}")
        .update()
        .await?;
    world.app.travel(25.hours());
    let queue = queue::fake();
    backups::move_along(&Resolver::default()).await?;
    queue.assert_not_pushed::<StartBackup>();
    let page = format!("/sites/{}/backups", world.site.public_id);
    world
        .app
        .get(page)
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("backups.rows.0.status", "failed")
        .equals("backups.rows.0.trigger", "unknown");
    world
        .app
        .assert_database_has(
            "backups",
            json!({"id":next,"trigger":"before_a_change","status":"failed"}),
        )
        .await;
    Ok(())
}

#[laravel::test]
async fn a_scheduled_backup_waits_for_the_version_that_knows_the_setup(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = owner().await?;
    let odd = site(&team).await?;
    let backup_id = scheduled(&odd).await?;
    let other = scheduled(&site(&team).await?).await?;
    let id = i64::try_from(odd.id)?;
    db::query!("UPDATE sites SET setup_status = 'new_status' WHERE id = {id}")
        .update()
        .await?;
    let resolver = Resolver::default();
    backups::move_along(&resolver).await?;
    queue.assert_pushed_times::<StartBackup>(1);
    queue.assert_pushed_where::<StartBackup>(move |job| job.backup_id == other);
    assert_eq!(Backup::find_or_fail(backup_id).await?.status, BackupStatus::Queued);

    db::query!("UPDATE sites SET setup_status = 'ok' WHERE id = {id}")
        .update()
        .await?;
    backups::move_along(&resolver).await?;
    queue.assert_pushed_where::<StartBackup>(move |job| job.backup_id == backup_id);
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn an_unfinished_backup_holds_its_site_and_only_a_recent_job_holds_the_server(
    app: Application,
) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let waiting = world.request().await?;
    let mut other = site(&world.team).await?;
    update!(other {
        server_id: world.site.server_id
    })
    .await?;
    let id = i64::try_from(queued(&other).await?)?;
    let now = laravel::now().timestamp();
    db::query!("UPDATE backups SET status = 'new_status', job_id = public_id, started_at = {now} WHERE id = {id}")
        .update()
        .await?;
    assert!(!world.start(&waiting).await?.1);
    let choice = backup_plans::Choice {
        every: BackupEvery::Daily,
        keep_days: 14,
        storage: Some(world.connection.public_id),
        new_sites: None,
    };
    backup_plans::configure(&world.owner, vec![other.public_id], &choice, "UTC", &|| Ok(())).await?;
    world.app.travel(6.hours());
    assert!(!world.start(&waiting).await?.1);
    world.app.travel(1.hour());
    assert!(world.start(&waiting).await?.1);
    world.app.travel(1.day());
    backup_plans::start_due().await?;
    world.app.assert_database_count("backups", 2).await;
    world
        .app
        .post(format!("/sites/{}/backups", other.public_id))
        .acting_as(&world.owner)
        .json(json!({"storage": world.connection.public_id}))
        .await
        .assert_invalid(&["backup"]);
    db::query!("UPDATE backups SET finished_at = updated_at WHERE id = {id}")
        .update()
        .await?;
    backups::request(&world.owner, &other, world.connection.public_id).await?;
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn the_schedule_cannot_take_over_or_stop_an_unfamiliar_kind(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let id = i64::try_from(queued(&world.site).await?)?;
    db::query!(
        "UPDATE backups SET kind = 'new_kind', trigger = 'schedule', first = true, start_after = updated_at WHERE id = {id}"
    )
    .update()
    .await?;
    world
        .app
        .post(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .json(json!({"storage": world.connection.public_id}))
        .await
        .assert_invalid(&["backup"]);
    let choice = backup_plans::Choice {
        every: BackupEvery::Daily,
        keep_days: 14,
        storage: Some(world.connection.public_id),
        new_sites: None,
    };
    backup_plans::configure(&world.owner, vec![world.site.public_id], &choice, "UTC", &|| Ok(())).await?;
    world.app.travel(2.days());
    backup_plans::start_due().await?;
    let off = backup_plans::Choice {
        every: BackupEvery::Off,
        storage: None,
        ..choice
    };
    backup_plans::configure(&world.owner, vec![world.site.public_id], &off, "UTC", &|| Ok(())).await?;
    world.app.assert_database_count("backups", 1).await;
    world
        .app
        .assert_database_has(
            "backups",
            json!({"id": id, "kind": "new_kind", "status": "queued", "first": true, "finished_at": null}),
        )
        .await;
    Ok(())
}

pub(super) async fn coverage_pages(app: &Application, user: &app::models::User, site: &Site) -> laravel::Result<()> {
    let project = app::models::Project::find_or_fail(site.project_id).await?;
    let mut host = site.server().first_or_fail().await?;
    update!(host {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    for url in [
        "/",
        &format!("/projects/{}", project.public_id),
        &format!("/servers/{}", host.public_id),
        &format!("/servers/{}/backups", host.public_id),
        &format!("/servers/{}/security", host.public_id),
    ] {
        app.get(url).acting_as(user).await.assert_ok();
    }
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn the_pages_never_count_an_unfamiliar_backup_as_good(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let copy = good(&world, &world.site, 0).await?;
    let id = i64::try_from(copy.id)?;
    update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
        turned_on_at: Some(laravel::now().timestamp())
    })
    .await?;
    for (kind, status) in [("new_kind", "succeeded"), ("database", "new_status")] {
        db::query!("UPDATE backups SET kind = {kind}, status = {status}, first = true, restore_tested_at = finished_at WHERE id = {id}")
            .update()
            .await?;
        coverage_pages(&world.app, &world.owner, &world.site).await?;
        world
            .app
            .get(format!("/sites/{}/backups", world.site.public_id))
            .acting_as(&world.owner)
            .await
            .assert_inertia()
            .equals("backups.rows.0.status", "unknown")
            .equals("backups.last_good", json!(null))
            .equals("backups.nights.13.copies", 0);
        world
            .app
            .get("/backups?view=history")
            .acting_as(&world.owner)
            .await
            .assert_inertia()
            .equals("backups.0.status", "unknown");
        world
            .app
            .get("/backups")
            .acting_as(&world.owner)
            .await
            .assert_inertia()
            .equals("summary.fresh", 0)
            .equals("sites.0.last_good_at", json!(null))
            .missing("sites.0.first");
        world
            .app
            .get("/storage")
            .acting_as(&world.owner)
            .await
            .assert_inertia()
            .equals("connections.0.copies.sites", 0);
        world
            .app
            .post(format!("/backups/{}/download", copy.public_id))
            .acting_as(&world.owner)
            .json(json!({}))
            .await
            .assert_not_found();
        world
            .app
            .delete(format!("/backups/{}/run", copy.public_id))
            .acting_as(&world.owner)
            .json(json!({}))
            .await
            .assert_invalid(&["backup"]);
        world
            .app
            .post(format!("/backups/{}/restore", copy.public_id))
            .acting_as(&world.owner)
            .json(json!({}))
            .await
            .assert_invalid(&["restore"]);
        world
            .app
            .delete(format!("/backups/{}", copy.public_id))
            .acting_as(&world.owner)
            .with_session(confirmed())
            .json(json!({"keep_file": true}))
            .await
            .assert_invalid(&["backup"]);
        world
            .app
            .assert_database_has("backups", json!({"id": id, "kind": kind, "status": status}))
            .await;
    }
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn weekly_tests_open_the_newest_known_copy(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let older = good(&world, &world.site, 1).await?;
    let id = i64::try_from(good(&world, &world.site, 0).await?.id)?;
    db::query!("UPDATE backups SET kind = 'new_kind' WHERE id = {id}")
        .update()
        .await?;
    update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
        next_test_at: Some(laravel::now().timestamp())
    })
    .await?;
    restore_tests::start_due().await?;
    assert_eq!(BackupRestore::query().first_or_fail().await?.backup_id, Some(older.id));
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn retention_keeps_unfamiliar_files_and_the_three_newest_known_ones(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let mut kept = Vec::new();
    for days in [0, 15, 16, 17, 19, 20] {
        let copy = good(&world, &world.site, days).await?;
        let id = i64::try_from(copy.id)?;
        if matches!(days, 15 | 19 | 20) {
            db::query!("UPDATE backups SET kind = 'new_kind' WHERE id = {id}")
                .update()
                .await?;
        }
        if days == 20 {
            db::query!("UPDATE backups SET status = 'expired', clean_up_at = finished_at, deletion_asked_at = finished_at WHERE id = {id}")
                .update().await?;
        }
        kept.push(copy);
    }
    let gone = good(&world, &world.site, 18).await?;
    clean(&world).await?;
    world.app.assert_model_missing(&gone).await;
    for copy in kept {
        world.app.assert_model_exists(&copy).await;
        assert!(world.s3.contents().objects.contains_key(&path(&copy)));
    }
    Ok(())
}

#[laravel::test]
async fn old_failed_backups_of_an_unfamiliar_kind_stay(app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let id = i64::try_from(queued(&site(&team).await?).await?)?;
    db::query!("UPDATE backups SET kind = 'new_kind', status = 'failed', finished_at = updated_at WHERE id = {id}")
        .update()
        .await?;
    app.travel(2.years());
    retention::delete_old_history().await?;
    app.assert_database_has("backups", json!({"id": id, "kind": "new_kind", "status": "failed"}))
        .await;
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn a_test_of_an_unfamiliar_copy_does_not_vouch_for_another(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let copy = good(&world, &world.site, 1).await?;
    restore_tests::start_now(&world.owner, &world.site).await?;
    let id = i64::try_from(copy.id)?;
    db::query!("UPDATE backup_restores SET status = 'passed', ready_at = updated_at, finished_at = updated_at WHERE backup_id = {id}")
        .update()
        .await?;
    db::query!("UPDATE backups SET kind = 'new_kind' WHERE id = {id}")
        .update()
        .await?;
    let current = good(&world, &world.site, 0).await?;
    world
        .app
        .get(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("backups.last_good.id", current.public_id)
        .equals("backups.tests.passed", json!(null));
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn a_waiting_restore_says_that_the_backup_needs_a_newer_version(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (copy, _) = Box::pin(world.finished()).await?;
    world
        .app
        .post(format!("/backups/{}/restore", copy.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_redirect();
    let id = i64::try_from(copy.id)?;
    db::query!("UPDATE backups SET kind = 'new_kind' WHERE id = {id}")
        .update()
        .await?;
    let runner = server("0.15.0");
    let restore = BackupRestore::query().first_or_fail().await?;
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), restore.id)).await?;
    let restore = BackupRestore::find_or_fail(restore.id).await?;
    assert_eq!(restore.status, RestoreStatus::Failed);
    let said = restore.error.unwrap();
    assert!(said.contains("Update Sokmo"), "{said}");
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn a_deploy_waits_for_an_unfamiliar_backup_that_can_still_run(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let id = i64::try_from(queued(&world.site).await?)?;
    let now = laravel::now().timestamp();
    db::query!("UPDATE backups SET status = 'new_status', job_id = public_id, started_at = {now} WHERE id = {id}")
        .update()
        .await?;
    let runner = FakeRunner::new();
    let still = backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert!(still.is_some() && runner.history().is_empty());
    world.app.travel(7.hours());
    let still = backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(still, None);
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn a_backup_that_made_way_keeps_its_turn_beside_an_unfamiliar_one(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.sent().await?;
    let id = i64::try_from(queued_as_unknown(&world.site).await?)?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", job(&backup, "stopped", 5, "null"));
    backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Stopped);
    let again = world.latest().await?;
    assert_eq!((again.status, again.deploy_stops), (BackupStatus::Queued, 1));
    assert!(!world.start(&again).await?.1);
    db::query!("UPDATE backups SET finished_at = updated_at WHERE id = {id}")
        .update()
        .await?;
    assert!(world.start(&again).await?.1);
    Ok(())
}

#[laravel::test(app = s3::local_storage)]
async fn a_first_backup_that_waits_for_an_unfamiliar_one_lets_the_next_site_go(
    app: Application,
) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut other = site(&world.team).await?;
    update!(other {
        server_id: world.site.server_id
    })
    .await?;
    queued_as_unknown(&other).await?;
    let held = queued(&other).await?;
    let next = queued(&world.site).await?;
    update!(Backup::query().filter(Backup::id.is_in([held, next])) { first: true }).await?;
    backups::go_on(world.site.server_id).await?;
    world.queue.assert_pushed_times::<StartBackup>(1);
    world
        .queue
        .assert_pushed_where::<StartBackup>(move |job| job.backup_id == next);
    Ok(())
}

#[laravel::test]
async fn backups_skip_an_unknown_runtime(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = owner().await?;
    let future = site(&team).await?;
    let mut known = site(&team).await?;
    update!(known {
        server_id: future.server_id
    })
    .await?;
    let held = queued(&future).await?;
    let next = queued(&known).await?;
    let id = future.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;

    backups::move_along(&Resolver::default()).await?;
    queue.assert_pushed_times::<StartBackup>(1);
    queue.assert_pushed_where::<StartBackup>(|job| job.backup_id == next);
    app.job(StartBackup { backup_id: held }).await.assert_succeeded();
    let saved = Backup::find_or_fail(held).await?;
    assert_eq!(saved.status, BackupStatus::Queued);
    assert!(saved.claimed_at.is_none());
    Ok(())
}
