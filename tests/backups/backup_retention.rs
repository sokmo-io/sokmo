//! Which old backups are deleted, and above all which are not.

use crate::support;

use crate::support::backups::*;
use crate::support::s3::{self, FakeS3, Mode, local_storage};
use app::actions::{backup_retention, backups};
use app::jobs::DeleteOldBackups;
use app::models::{
    AuditLog, Backup, BackupEvery, BackupKind, BackupPlan, BackupRestore, BackupStatus, BackupTrigger, RestorePurpose,
    RestoreStatus, Site, StorageConnection,
};
use app::services::public_http::Resolver;
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

/// The panel deletes nothing by itself for a site without a plan, so every test starts with one
/// that keeps backups for 14 days.
pub(super) async fn world(app: Application) -> laravel::Result<World> {
    app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>().expect("a timestamp"));
    let world = World::new(app).await?;
    plan(&world, &world.site).await?;
    Ok(world)
}

async fn plan(world: &World, site: &Site) -> laravel::Result<BackupPlan> {
    create!(BackupPlan {
        team_id: world.team.id,
        site_id: site.id,
        storage_connection_id: Some(world.connection.id),
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        next_run_at: Some(laravel::now().plus(1.day()).timestamp()),
        turned_on_at: Some(laravel::now().minus(1.year()).timestamp()),
    })
    .await
}

pub(super) fn path(backup: &Backup) -> String {
    format!("/acme-files/{}", backup.object_key.as_deref().unwrap())
}

/// A good scheduled backup that ended `days` ago, with its file in the bucket.
pub(super) async fn good(world: &World, site: &Site, days: i64) -> laravel::Result<Backup> {
    let ended = laravel::now().minus(days.days()).timestamp();
    let name = laravel::str::uuid7();
    let backup = create!(Backup {
        team_id: world.team.id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        storage_connection_id: Some(world.connection.id),
        kind: BackupKind::Database,
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        actor: "The schedule",
        status: BackupStatus::Succeeded,
        public_key: "age1",
        trigger: BackupTrigger::Schedule,
        object_key: Some(format!("shop/sokmo/backups/{}/{name}.dump.age", site.domain)),
        bytes: Some(4_i64),
        started_at: Some(ended),
        finished_at: Some(ended),
    })
    .await?;
    world.s3.contents().objects.insert(path(&backup), b"file".to_vec());
    Ok(backup)
}

/// Marks what is old, and does the work of every job that this starts.
pub(super) async fn clean(world: &World) -> laravel::Result<()> {
    backup_retention::delete_old().await?;
    backup_retention::delete_from(&Resolver::default(), world.connection.id).await
}

/// How many days old the backups are that are still there, newest first. Rows and files agree.
async fn left(world: &World) -> laravel::Result<Vec<i64>> {
    let rows = Backup::query()
        .filter(Backup::status.eq(BackupStatus::Succeeded))
        .order_by(Backup::finished_at.desc())
        .get()
        .await?;
    let contents = world.s3.contents();
    assert_eq!(contents.objects.len(), rows.len());
    assert!(rows.iter().all(|row| contents.objects.contains_key(&path(row))));
    let now = laravel::now().timestamp();
    Ok(rows
        .iter()
        .map(|row| now.duration_since(row.finished_at.unwrap()).as_hours() / 24)
        .collect())
}

#[laravel::test(app = local_storage)]
async fn backups_past_their_time_go_and_nothing_else(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 5, 13, 15, 40] {
        good(&world, &world.site, days).await?;
    }
    // Files that are not in the panel's table, also in the same folder, are not the panel's.
    let foreign = format!("/acme-files/shop/sokmo/backups/{}/by-hand.dump.age", world.site.domain);
    world.s3.contents().objects.insert(foreign.clone(), b"mine".to_vec());
    let before = world.s3.seen().len();
    clean(&world).await?;
    let seen = world.s3.seen()[before..].to_vec();
    assert!(
        seen.len() == 2
            && seen
                .iter()
                .all(|call| call.starts_with("DELETE ") && !call.contains('?')),
        "two exact names and no list: {seen:?}"
    );
    assert!(world.s3.contents().objects.remove(&foreign).is_some());
    assert_eq!(left(&world).await?, [0, 1, 5, 13]);
    assert_eq!(Backup::query().count().await?, 4, "a deleted backup leaves the list");

    let line = AuditLog::query().first_or_fail().await?;
    assert_eq!(
        (line.action.as_str(), line.target.as_str()),
        ("backup.expire", "2 old backups")
    );
    assert_eq!(line.meta.unwrap()["names"], json!([world.site.domain]));
    // A round that deletes nothing says nothing.
    clean(&world).await?;
    assert_eq!(AuditLog::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_a_restore_reads_stays_until_that_is_done(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 5] {
        good(&world, &world.site, days).await?;
    }
    let now = laravel::now().timestamp();
    for (days, purpose, status, finished_at) in [
        (20, RestorePurpose::Keep, RestoreStatus::Queued, None),
        (30, RestorePurpose::WeeklyTest, RestoreStatus::Restoring, None),
        (40, RestorePurpose::Keep, RestoreStatus::Failed, Some(now)),
    ] {
        let backup = good(&world, &world.site, days).await?;
        create!(BackupRestore {
            team_id: world.team.id,
            site_id: Some(world.site.id),
            server_id: Some(world.site.server_id),
            backup_id: Some(backup.id),
            site_name: &world.site.name,
            domain: &world.site.domain,
            database_name: "shop",
            restored_name: format!("shop_restored_{days}"),
            actor: "Ada",
            purpose,
            status,
            finished_at,
            backup_at: backup.created_at,
            backup_bytes: 4_i64,
        })
        .await?;
    }
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 5, 20, 30]);

    update!(BackupRestore::query() { status: RestoreStatus::Removed }).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 5]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_unfamiliar_restore_keeps_its_backup_until_it_finishes(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 5, 30] {
        good(&world, &world.site, days).await?;
    }
    let backup = good(&world, &world.site, 20).await?;
    let restore = create!(BackupRestore {
        team_id: world.team.id,
        site_id: Some(world.site.id),
        server_id: Some(world.site.server_id),
        backup_id: Some(backup.id),
        site_name: &world.site.name,
        domain: &world.site.domain,
        database_name: "shop",
        restored_name: "shop_restored",
        actor: "Ada",
        status: RestoreStatus::Queued,
        backup_at: backup.created_at,
        backup_bytes: 4_i64,
    })
    .await?;
    let id = i64::try_from(restore.id)?;
    for (status, purpose, stopping) in [
        ("new_status", "keep", None),
        ("ready", "new_purpose", None),
        ("removing", "weekly_test", Some("new_cause")),
    ] {
        db::query!(
            "UPDATE backup_restores SET status = {status}, purpose = {purpose}, stopping = {stopping} WHERE id = {id}"
        )
        .update()
        .await?;
        clean(&world).await?;
        assert_eq!(left(&world).await?, [0, 1, 5, 20]);
        world
            .app
            .delete(format!("/backups/{}", backup.public_id))
            .acting_as(&world.owner)
            .with_session(confirmed())
            .json(json!({}))
            .await
            .assert_invalid(&["backup"]);
    }
    // A known status that still reads the file counts whatever its times say.
    db::query!(
        "UPDATE backup_restores SET status = 'restoring', purpose = 'keep', stopping = NULL,
            finished_at = updated_at WHERE id = {id}"
    )
    .update()
    .await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 5, 20]);
    db::query!("UPDATE backup_restores SET status = 'new_status', finished_at = NULL WHERE id = {id}")
        .update()
        .await?;
    // An earlier panel may already have marked the file for deletion.
    update!(Backup::query().filter(Backup::id.eq(backup.id)) {
        status: BackupStatus::Expired,
        clean_up_at: laravel::now().timestamp(),
    })
    .await?;
    clean(&world).await?;
    assert!(world.s3.contents().objects.contains_key(&path(&backup)));
    db::query!("UPDATE backup_restores SET finished_at = updated_at WHERE id = {id}")
        .update()
        .await?;
    assert!(!backup.being_restored().await?);
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 5]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_last_three_good_backups_stay(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [1, 30, 31, 32, 33] {
        good(&world, &world.site, days).await?;
    }
    // One that failed is not a good one, however new it is.
    let failed = good(&world, &world.site, 0).await?;
    world.s3.contents().objects.remove(&path(&failed));
    update!(Backup::query().filter(Backup::id.eq(failed.id)) {
        status: BackupStatus::Failed
    })
    .await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [1, 30, 31]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_late_backup_is_deleted_by_the_age_of_its_data(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2] {
        good(&world, &world.site, days).await?;
    }
    // Storage had it only today. Its data is 20 days old, so three others are newer.
    let late = good(&world, &world.site, 0).await?;
    update!(Backup::query().filter(Backup::id.eq(late.id)) {
        started_at: Some(laravel::now().minus(20.days()).timestamp())
    })
    .await?;
    clean(&world).await?;
    assert!(Backup::query().find(late.id).await?.is_none());
    assert_eq!(left(&world).await?, [0, 1, 2]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_last_backup_that_passed_a_restore_test_stays(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20, 30, 40, 50] {
        let backup = good(&world, &world.site, days).await?;
        if [30, 40].contains(&days) {
            update!(Backup::query().filter(Backup::id.eq(backup.id)) {
                restore_tested_at: backup.finished_at
            })
            .await?;
        }
    }
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 2, 30], "only the last one that was tested");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn nothing_goes_while_backups_do_not_work(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let all = [1, 2, 3, 4, 20, 30];
    for days in all {
        good(&world, &world.site, days).await?;
    }
    let failing = async |since: Option<Timestamp>| {
        update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
            failing_since: since
        })
        .await
    };
    failing(Some(laravel::now().timestamp())).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, all);

    // The queue stood still: nothing failed, but there is no new one either.
    failing(None).await?;
    world.app.travel(2.days());
    clean(&world).await?;
    assert_eq!(left(&world).await?.len(), all.len());

    good(&world, &world.site, 0).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 3, 4, 5, 6]);
    Ok(())
}

/// The schedule stands still, and somebody made a copy by hand somewhere else. That is no reason to delete what
/// the bucket of the schedule still has.
#[laravel::test(app = local_storage)]
async fn a_new_copy_in_another_bucket_deletes_nothing(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let all = [3, 4, 5, 20, 30];
    for days in all {
        good(&world, &world.site, days).await?;
    }
    let mut own = good(&world, &world.site, 0).await?;
    let elsewhere = s3::connection(&world.team, &world.s3.endpoint).await?;
    update!(own {
        storage_connection_id: Some(elsewhere.id),
        trigger: BackupTrigger::Manual,
    })
    .await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 3, 4, 5, 20, 30]);

    // The page says why the old ones stay.
    let page = world
        .app
        .get(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .await;
    page.assert_ok()
        .assert_inertia()
        .equals("backups.plan.state", "good")
        .equals("backups.plan.keeps_old", "backup");

    good(&world, &world.site, 1).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 3, 4, 5]);
    Ok(())
}

/// Marked by an older version of the panel, or before the schedule went to another bucket. Marked is not deleted:
/// the rules hold until the file goes.
#[laravel::test(app = local_storage)]
async fn a_marked_copy_stays_while_backups_do_not_work(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let all = [3, 4, 5, 20, 30];
    for days in all {
        good(&world, &world.site, days).await?;
    }
    let old = Backup::started_at.le(laravel::now().minus(14.days()).timestamp());
    let now = laravel::now().timestamp();
    db::query!(
        "UPDATE backups SET status = 'expired', clean_up_at = {now}, updated_at = {now} WHERE trigger = 'schedule'
        AND started_at <= {now}::timestamptz - interval '14 days'"
    )
    .update()
    .await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, all, "they can be restored again");
    assert_eq!(
        Backup::query()
            .filter(old)
            .filter(Backup::clean_up_at.is_null())
            .count()
            .await?,
        2
    );

    good(&world, &world.site, 0).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 3, 4, 5]);
    Ok(())
}

/// Storage did not say whether the file is gone, and then the backups stopped working. The panel does not promise
/// a copy that may be gone, and it does not ask for the deletion again before backups work.
#[laravel::test(app = local_storage)]
async fn a_copy_that_storage_was_asked_to_delete_waits_too(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20] {
        good(&world, &world.site, days).await?;
    }
    world.s3.behave(Mode::Refuses("DELETE", 503, "SlowDown"));
    clean(&world).await?;
    world.s3.behave(Mode::Works);
    let waiting = || Backup::query().filter(Backup::status.eq(BackupStatus::Expired));
    assert_eq!(waiting().count().await?, 1);

    let failing = async |since: Option<Timestamp>| {
        update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
            failing_since: since
        })
        .await
    };
    failing(Some(laravel::now().timestamp())).await?;
    world.app.travel(7.hours());
    let asked = world.s3.seen().len();
    clean(&world).await?;
    assert_eq!((waiting().count().await?, world.s3.seen().len()), (1, asked));

    failing(None).await?;
    world.app.travel(7.hours());
    clean(&world).await?;
    assert_eq!(waiting().count().await?, 0);
    assert_eq!(left(&world).await?, [0, 1, 2]);
    Ok(())
}

/// The name of the bucket is not found, so nobody asked storage to delete anything. Once the rules keep the copy, it
/// is a good one again.
#[laravel::test]
async fn a_copy_stays_good_when_its_bucket_was_not_found(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20] {
        good(&world, &world.site, days).await?;
    }
    update!(StorageConnection::query().filter(StorageConnection::id.eq(world.connection.id)) {
        endpoint: "https://files.example.com"
    })
    .await?;
    let not_found = Resolver::fake(Vec::new());
    backup_retention::delete_old().await?;
    backup_retention::delete_from(&not_found, world.connection.id).await?;
    let marked = Backup::query().filter(Backup::status.eq(BackupStatus::Expired));
    let marked = marked.first_or_fail().await?;
    assert!(marked.error.unwrap().contains("Could not find files.example.com"));

    comes_back(&world, &not_found).await
}

/// Storage answered that the key may not delete, so the file is there.
#[laravel::test(app = local_storage)]
async fn a_copy_stays_good_when_storage_refused_to_delete_it(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20] {
        good(&world, &world.site, days).await?;
    }
    world.s3.behave(Mode::Refuses("DELETE", 403, "AccessDenied"));
    clean(&world).await?;
    comes_back(&world, &Resolver::default()).await
}

/// Without its schedule nothing is deleted any more, so the marked copy has to be a good one again.
async fn comes_back(world: &World, resolver: &Resolver) -> laravel::Result<()> {
    update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
        every: BackupEvery::Off
    })
    .await?;
    world.app.travel(7.hours());
    backup_retention::delete_from(resolver, world.connection.id).await?;
    assert_eq!(left(world).await?, [0, 1, 2, 20]);
    assert_eq!(Backup::query().filter(Backup::error.is_not_null()).count().await?, 0);
    Ok(())
}

/// Storage says a clear no to a person, so the file is there. The mark of Sokmo is what it was before, and once the
/// rules keep the copy it is a good one again.
#[laravel::test(app = local_storage)]
async fn a_no_to_a_person_leaves_the_mark_as_it_was(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20] {
        good(&world, &world.site, days).await?;
    }
    backup_retention::delete_old().await?;
    let marked = || Backup::query().filter(Backup::status.eq(BackupStatus::Expired));
    let mut old = marked().first_or_fail().await?;
    old.load(Backup::storage_connection).await?;
    world.app.travel(1.minute());
    world.s3.behave(Mode::Refuses("DELETE", 403, "AccessDenied"));
    let removal = backups::remove(&world.owner, &Resolver::default(), &old, false).await?;
    assert!(removal.is_err());
    world.s3.behave(Mode::Works);

    update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
        every: BackupEvery::Off
    })
    .await?;
    clean(&world).await?;
    assert_eq!(marked().count().await?, 0);
    assert_eq!(left(&world).await?, [0, 1, 2, 20]);
    Ok(())
}

/// A person decided. That holds also when storage was slow, and when backups fail.
#[laravel::test(app = local_storage)]
async fn a_copy_that_a_person_deletes_goes_also_while_backups_fail(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [3, 4, 5, 20] {
        good(&world, &world.site, days).await?;
    }
    let mut old = Backup::query().order_by(Backup::finished_at).first_or_fail().await?;
    old.load(Backup::storage_connection).await?;
    world.s3.behave(Mode::Hangs);
    let removal = backups::remove(&world.owner, &Resolver::default(), &old, false).await?;
    assert!(matches!(removal, Ok(backups::Removal::Waits)));
    world.s3.behave(Mode::Refuses("DELETE", 503, "SlowDown"));
    world.app.travel(1.minute());
    clean(&world).await?;
    assert_eq!(Backup::query().count().await?, 4, "it is tried later");
    world.s3.behave(Mode::Works);
    world.app.travel(7.hours());
    clean(&world).await?;
    assert_eq!(left(&world).await?, [3, 4, 5]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn nothing_goes_while_restore_tests_fail(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [1, 2, 3, 40] {
        good(&world, &world.site, days).await?;
    }
    let failing = async |since: Option<Timestamp>| {
        update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
            test_failing_since: since
        })
        .await
    };
    failing(Some(laravel::now().timestamp())).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [1, 2, 3, 40]);

    failing(None).await?;
    clean(&world).await?;
    assert_eq!(left(&world).await?, [1, 2, 3]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn backups_of_removed_sites_of_people_and_without_a_plan_stay(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let old = [1, 2, 3, 60, 70];
    // A person's own backups.
    for days in [60, 70] {
        let own = good(&world, &world.site, days).await?;
        update!(Backup::query().filter(Backup::id.eq(own.id)) {
            trigger: BackupTrigger::Manual
        })
        .await?;
    }
    // Newer good ones, so that nothing but who made them keeps these two.
    for days in [1, 2, 3] {
        good(&world, &world.site, days).await?;
    }
    // A site that is gone, one that is on its way out, one whose plan is off, and one without a plan.
    for kind in 0..4 {
        let mut other = site(&world.team).await?;
        for days in old {
            good(&world, &other, days).await?;
        }
        if kind < 3 {
            let mut plan = plan(&world, &other).await?;
            if kind == 2 {
                update!(plan {
                    every: BackupEvery::Off
                })
                .await?;
            }
        }
        match kind {
            0 => other.delete().await?,
            1 => {
                update!(other {
                    removing_at: Some(laravel::now().timestamp())
                })
                .await?;
            }
            _ => {}
        }
    }
    let before = left(&world).await?.len();
    clean(&world).await?;
    assert_eq!((before, left(&world).await?.len()), (25, 25));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn two_workers_delete_each_file_once(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20, 21, 22, 23, 24, 25] {
        good(&world, &world.site, days).await?;
    }
    let (one, two) = tokio::join!(
        Box::pin(backup_retention::delete_old()),
        Box::pin(backup_retention::delete_old())
    );
    one.and(two)?;
    world.queue.assert_pushed::<DeleteOldBackups>();
    let resolver = Resolver::default();
    let before = world.s3.seen().len();
    let (one, two) = tokio::join!(
        Box::pin(backup_retention::delete_from(&resolver, world.connection.id)),
        Box::pin(backup_retention::delete_from(&resolver, world.connection.id))
    );
    one.and(two)?;
    let mut seen = world.s3.seen()[before..].to_vec();
    assert_eq!(seen.len(), 6);
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 6, "no file was asked for twice");
    assert_eq!(left(&world).await?, [0, 1, 2]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_bucket_in_trouble_loses_nothing_and_is_tried_later(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20, 21, 22, 23, 24] {
        good(&world, &world.site, days).await?;
    }
    world.s3.behave(Mode::Refuses("DELETE", 503, "SlowDown"));
    let before = world.s3.seen().len();
    clean(&world).await?;
    let tries = |seen: usize| seen - before;
    assert_eq!(tries(world.s3.seen().len()), 3, "it stops asking after three failures");
    let waiting = || Backup::query().filter(Backup::status.eq(BackupStatus::Expired));
    assert_eq!(waiting().count().await?, 5);
    let told = waiting().filter(Backup::error.is_not_null()).get().await?;
    assert_eq!(told.len(), 3);
    assert!(told[0].error.as_deref().unwrap().contains("problem right now"));
    assert_eq!(AuditLog::query().count().await?, 0);

    // They hold the connection, they cannot be downloaded, and a person can still delete one.
    let waits = &told[0];
    world.app.travel(1.minute());
    world
        .app
        .delete(format!("/storage/{}", world.connection.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_status(422);
    world
        .app
        .post(format!("/backups/{}/download", waits.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_not_found();
    world.s3.behave(Mode::Works);
    let connection = StorageConnection::find_or_fail(world.connection.id).await?;
    let mut mine = Backup::find_or_fail(waits.id).await?;
    mine.load(Backup::storage_connection).await?;
    backups::remove(&world.owner, &Resolver::default(), &mine, false)
        .await?
        .expect("storage works again");
    assert!(!world.s3.contents().objects.contains_key(&path(&mine)));

    // The two that were not tried go now, and the others after their pause.
    backup_retention::delete_from(&Resolver::default(), connection.id).await?;
    assert_eq!(waiting().count().await?, 2);
    world.app.travel(7.hours());
    clean(&world).await?;
    assert_eq!(left(&world).await?.len(), 3);
    assert_eq!(waiting().count().await?, 0);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_file_that_is_already_gone_is_done(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    for days in [0, 1, 2, 20] {
        good(&world, &world.site, days).await?;
    }
    // The panel stopped after storage deleted the file, or the bucket has its own rule.
    let old = Backup::query().order_by(Backup::finished_at).first_or_fail().await?;
    world.s3.contents().objects.remove(&path(&old));
    clean(&world).await?;
    assert_eq!(left(&world).await?, [0, 1, 2]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_silent_bucket_holds_up_only_itself(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let other = FakeS3::start();
    let second = support::s3::connection(&world.team, &other.endpoint).await?;
    for days in [0, 1, 2, 20] {
        good(&world, &world.site, days).await?;
    }
    let shop = site(&world.team).await?;
    let mut there = plan(&world, &shop).await?;
    update!(there {
        storage_connection_id: Some(second.id)
    })
    .await?;
    for days in [0, 1, 2, 20] {
        let backup = good(&world, &shop, days).await?;
        let file = world.s3.contents().objects.remove(&path(&backup)).unwrap();
        other.contents().objects.insert(path(&backup), file);
        update!(Backup::query().filter(Backup::id.eq(backup.id)) {
            storage_connection_id: Some(second.id)
        })
        .await?;
    }
    world.s3.behave(Mode::Hangs);
    backup_retention::delete_old().await?;
    world.queue.assert_pushed_times::<DeleteOldBackups>(2);
    backup_retention::delete_from(&Resolver::default(), second.id).await?;
    assert_eq!(other.contents().objects.len(), 3);
    backup_retention::delete_from(&Resolver::default(), world.connection.id).await?;
    let waiting = Backup::query()
        .filter(Backup::status.eq(BackupStatus::Expired))
        .get()
        .await?;
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].error.is_some() && waiting[0].clean_up_at.unwrap() > laravel::now().timestamp());
    assert_eq!(world.s3.contents().objects.len(), 4);
    Ok(())
}
