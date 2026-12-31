//! The file that is restored is the file that was made.

use crate::support::backups::*;
use crate::support::s3::{Mode, local_storage};
use app::actions::{backup_seals, restores};
use app::jobs::SealBackups;
use app::models::{AuditLog, Backup, BackupRestore, BackupSeal, BackupStatus, RestoreStatus};
use app::services::public_http::Resolver;
use laravel::db;
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

/// Asks for a restore and lets the panel send it. Returns why it did not, or nothing.
async fn restored(world: &World, backup: &Backup) -> laravel::Result<Option<String>> {
    world.app.travel(1.minute());
    world
        .app
        .post(format!("/backups/{}/restore", backup.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_redirect();
    let runner = server("0.15.0");
    runner.on_key(
        "job.start",
        FakeResponse::ok().stdout(
            r#"{"answer":"job","id":"JOB","kind":"restore_database","state":"running","step":"preparing","started_at":1,"updated_at":9,"finished_at":null,"bytes":0,"postgres":18,"problem":null}"#,
        ),
    );
    let latest = async || {
        BackupRestore::query()
            .order_by(BackupRestore::id.desc())
            .first_or_fail()
            .await
    };
    let restore = latest().await?;
    remote(&runner).install(&world.app);
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), restore.id)).await?;
    let restore = latest().await?;
    let sent = sent_job(&runner).is_some();
    assert_eq!(sent, restore.status != RestoreStatus::Failed, "{:?}", restore.error);
    if sent {
        BackupRestore::query()
            .filter(BackupRestore::id.eq(restore.id))
            .delete()
            .await?;
    }
    Ok(restore.error.filter(|_| !sent))
}

/// Puts another file in the place of this backup. Its size is never what gives it away.
async fn put(world: &World, backup: &Backup, file: &[u8]) -> laravel::Result<()> {
    let name = backup.object_key.as_ref().unwrap();
    for (key, object) in &mut world.s3.contents().objects {
        if key.ends_with(name) {
            *object = file.to_vec();
        }
    }
    let bytes = i64::try_from(file.len())?;
    update!(Backup::query().filter(Backup::id.eq(backup.id)) { bytes: Some(bytes) }).await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_the_file_that_was_made_is_restored(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let (second, other) = Box::pin(world.finished()).await?;
    assert_eq!(BackupSeal::query().count().await?, 2);

    // Made for the same key of the team, and still another file.
    put(&world, &first, &other).await?;
    let said = Box::pin(restored(&world, &first)).await?.unwrap();
    assert!(said.contains("not the one that Sokmo put there"), "{said}");
    put(&world, &first, &file).await?;
    assert_eq!(Box::pin(restored(&world, &first)).await?, None);
    assert_eq!(Box::pin(restored(&world, &second)).await?, None);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_server_cannot_send_the_file_of_another_backup(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let copied = async || {
        let backup = world.request().await?;
        let (runner, _) = world.start(&backup).await?;
        send_parts(&upload(&runner), &file);
        Box::pin(world.follow(&backup, job(&backup, "succeeded", file.len(), "null"))).await
    };
    let (backup, running) = Box::pin(copied()).await?;
    assert!(!running);
    assert_eq!(backup.status, BackupStatus::Failed);
    assert!(backup.error.unwrap().contains("the key of another backup"));
    assert_eq!(world.s3.contents().objects.len(), 1);
    assert_eq!(Box::pin(restored(&world, &first)).await?, None);

    // Also when the first one is gone, because somebody can have kept a copy of its file.
    BackupRestore::query().delete().await?;
    Backup::query().filter(Backup::id.eq(first.id)).delete().await?;
    let (backup, _) = Box::pin(copied()).await?;
    assert_eq!(backup.status, BackupStatus::Failed);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn storage_that_does_not_give_the_start_is_asked_again(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (backup, file) = Box::pin(world.sent()).await?;
    let done = || job(&backup, "succeeded", file.len(), "null");
    world.s3.behave(Mode::Refuses("GET", 503, "SlowDown"));
    let (waiting, running) = Box::pin(world.follow(&backup, done())).await?;
    assert!(running && waiting.status == BackupStatus::Running);
    world.s3.behave(Mode::Works);
    world.app.travel(2.hours());
    let (backup, _) = Box::pin(world.follow(&backup, done())).await?;
    assert_eq!(backup.status, BackupStatus::Succeeded, "{:?}", backup.error);
    assert_eq!(BackupSeal::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn backups_from_before_still_open_and_get_their_key_by_themselves(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;

    // A restore remembers it.
    assert_eq!(Box::pin(restored(&world, &first)).await?, None);
    assert_eq!(BackupSeal::query().count().await?, 1);

    // The job does the rest, and then there is nothing left for it.
    backup_seals::seal_old().await?;
    world.queue.assert_pushed_times::<SealBackups>(1);
    let storage_connection_id = world.connection.id;
    world
        .app
        .job(SealBackups { storage_connection_id })
        .await
        .assert_succeeded();
    assert_eq!(BackupSeal::query().count().await?, 2);
    backup_seals::seal_old().await?;
    world.queue.assert_pushed_times::<SealBackups>(1);

    // The oldest goes first, so a copy does not take the key of the file it was made from.
    BackupSeal::query().delete().await?;
    put(&world, &second, &file).await?;
    backup_seals::seal_in(&Resolver::default(), storage_connection_id).await?;
    let sealed = BackupSeal::query().pluck(BackupSeal::backup_id).await?;
    assert_eq!(sealed, [first.id]);
    assert_eq!(Box::pin(restored(&world, &first)).await?, None);
    Ok(())
}

/// Who asks for the copy first does not decide whose file it is.
#[laravel::test(app = local_storage)]
async fn a_restore_of_a_copy_leaves_the_file_to_the_older_backup(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    put(&world, &second, &file).await?;
    let said = Box::pin(restored(&world, &second)).await?.unwrap();
    assert!(said.contains("is the file of another backup"), "{said}");
    assert_eq!(Box::pin(restored(&world, &first)).await?, None);
    Ok(())
}

/// The panel cannot open the older one, but the file is still its own.
#[laravel::test(app = local_storage)]
async fn an_older_backup_of_an_unfamiliar_kind_keeps_its_file(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    put(&world, &second, &file).await?;
    let id = i64::try_from(first.id)?;
    db::query!("UPDATE backups SET kind = 'new_kind' WHERE id = {id}")
        .update()
        .await?;
    let said = Box::pin(restored(&world, &second)).await?.unwrap();
    assert!(said.contains("is the file of another backup"), "{said}");
    Ok(())
}

/// Storage does not answer for the older one, so nobody knows yet whose file the newer one has.
#[laravel::test(app = local_storage)]
async fn a_restore_waits_until_the_older_backups_are_checked(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, _) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    let name: &'static str = first.object_key.clone().unwrap().leak();
    world.s3.behave(Mode::RefusesObject(name, 503, "SlowDown"));
    let said = Box::pin(restored(&world, &second)).await?.unwrap();
    assert!(said.contains("checks the older backups"), "{said}");
    world.queue.assert_pushed_times::<SealBackups>(1);
    // The check of every hour keeps the order too.
    backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
    assert_eq!(BackupSeal::query().count().await?, 0);

    // One that storage keeps closed, such as in an archive, holds nobody up.
    world.s3.behave(Mode::RefusesObject(name, 403, "InvalidObjectState"));
    assert_eq!(Box::pin(restored(&world, &second)).await?, None);
    world.s3.behave(Mode::Works);
    assert_eq!(Box::pin(restored(&world, &first)).await?, None);
    Ok(())
}

/// Many closed files must not use up the time of every check.
#[laravel::test(app = local_storage)]
async fn a_closed_file_is_asked_for_once_a_day(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    let name: &'static str = first.object_key.clone().unwrap().leak();
    world.s3.behave(Mode::RefusesObject(name, 403, "InvalidObjectState"));
    let asked = || {
        let seen = world.s3.seen();
        let reads = seen.iter().filter(|one| one.starts_with("GET") && one.contains(name));
        reads.count()
    };
    let before = asked();
    for _ in 0..2 {
        backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
        assert_eq!(asked() - before, 1);
    }
    world.app.travel(25.hours());
    backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
    assert_eq!(asked() - before, 2);
    Ok(())
}

/// Storage was closed during the check of the hour, and is open again when a person restores the copy.
#[laravel::test(app = local_storage)]
async fn a_restore_asks_again_for_what_was_closed(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    put(&world, &second, &file).await?;
    let name: &'static str = first.object_key.clone().unwrap().leak();
    world.s3.behave(Mode::RefusesObject(name, 403, "AccessDenied"));
    let only_the_first = Backup::query().filter(Backup::id.eq(second.id));
    update!(only_the_first.clone() { storage_connection_id: None::<u64> }).await?;
    backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
    update!(only_the_first {
        storage_connection_id: world.connection.id
    })
    .await?;
    world.s3.behave(Mode::Works);
    let said = Box::pin(restored(&world, &second)).await?.unwrap();
    assert!(said.contains("is the file of another backup"), "{said}");
    Ok(())
}

/// Some storage says only 404 about a file that is gone, which can also be a wrong address.
#[laravel::test(app = local_storage)]
async fn a_missing_file_holds_up_no_other_backup(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, _) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    let name: &'static str = first.object_key.clone().unwrap().leak();
    world.s3.behave(Mode::RefusesObject(name, 404, ""));
    // The file is there, so the answer is no proof.
    backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
    assert_eq!(BackupSeal::query().count().await?, 0);
    world.s3.contents().objects.retain(|path, _| !path.contains(name));
    assert_eq!(Box::pin(restored(&world, &second)).await?, None);
    Ok(())
}

/// An old backup has the file of a newer one, which has its key.
#[laravel::test(app = local_storage)]
async fn a_saved_key_never_moves_to_another_backup(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (old, _) = Box::pin(world.finished()).await?;
    let (new, file) = Box::pin(world.finished()).await?;
    BackupSeal::query()
        .filter(BackupSeal::backup_id.eq(old.id))
        .delete()
        .await?;
    put(&world, &old, &file).await?;
    let said = Box::pin(restored(&world, &old)).await?.unwrap();
    assert!(said.contains("is the file of another backup"), "{said}");
    assert_eq!(Box::pin(restored(&world, &new)).await?, None);
    Ok(())
}

/// The server sent every byte, but the start of the file is not what the key of the team opens.
#[laravel::test(app = local_storage)]
async fn a_new_backup_that_does_not_open_is_not_a_good_one(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let backup = world.request().await?;
    let (runner, _) = world.start(&backup).await?;
    let file = vec![b'x'; 33 * MIB];
    send_parts(&upload(&runner), &file);
    let (backup, running) = Box::pin(world.follow(&backup, job(&backup, "succeeded", file.len(), "null"))).await?;
    assert!(!running);
    assert_eq!(backup.status, BackupStatus::Failed);
    let said = backup.error.unwrap();
    assert!(said.contains("does not open with the backup key"), "{said}");
    assert!(world.s3.contents().objects.is_empty());
    Ok(())
}

/// An old one stays as it is. Its file can come back, and the owner hears about it once.
#[laravel::test(app = local_storage)]
async fn an_old_backup_that_does_not_open_is_told_once(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let (first, file) = Box::pin(world.finished()).await?;
    let (second, _) = Box::pin(world.finished()).await?;
    BackupSeal::query().delete().await?;
    put(&world, &first, &vec![b'x'; file.len()]).await?;
    // It waited in the queue. The list of backups shows when it began.
    let began = laravel::now().minus(1.day()).timestamp();
    update!(Backup::query().filter(Backup::id.eq(first.id)) { started_at: began }).await?;
    let told = async || {
        let rows = AuditLog::query().filter(AuditLog::action.eq("backup.check"));
        rows.order_by(AuditLog::id).get().await
    };
    for _ in 0..2 {
        backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
        let rows = told().await?;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].target.as_str(), rows[0].result.as_str()),
            ("1 old backup", "failed")
        );
    }
    // As the page of the Diary gets it: which backup it was.
    let page = world.app.get("/audit").acting_as(&world.owner).await.assert_inertia();
    let made = began.strftime("%-d %b %Y %H:%M UTC");
    let entries = page.prop("entries").unwrap().as_array().unwrap().clone();
    let entry = entries.iter().find(|entry| entry["action"] == "backup.check").unwrap();
    assert_eq!(
        entry["meta"]["names"],
        json!([format!("{} of {made}", world.site.domain)])
    );
    let sealed = BackupSeal::query().pluck(BackupSeal::backup_id).await?;
    assert_eq!(sealed, [second.id]);
    let first = Backup::find_or_fail(first.id).await?;
    assert_eq!(first.status, BackupStatus::Succeeded);

    // Another one that does not open is news.
    BackupSeal::query().delete().await?;
    put(&world, &second, &vec![b'x'; file.len()]).await?;
    backup_seals::seal_in(&Resolver::default(), world.connection.id).await?;
    assert_eq!(told().await?.last().unwrap().target, "2 old backups");
    Ok(())
}
