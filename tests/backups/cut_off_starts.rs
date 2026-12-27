//! The panel can go away while a worker starts or follows a backup or a restore. The next worker takes over soon, but never
//! while the first one is still at work.

use crate::restores::{Restores, answer};
use crate::support::backups::*;
use crate::support::s3::local_storage;
use app::actions::{backups, restores};
use app::jobs::FollowBackup;
use app::models::{Backup, BackupRestore, BackupStatus, RestoreStatus};
use app::services::public_http::Resolver;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

/// Waits until the worker says that it is still there, which takes it 20 seconds.
async fn a_sign(
    before: Option<Timestamp>,
    claimed: impl AsyncFn() -> laravel::Result<Option<Timestamp>>,
) -> laravel::Result<()> {
    for _ in 0..200 {
        if claimed().await? != before {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("the worker said nothing");
}

#[laravel::test(app = local_storage)]
async fn a_backup_whose_worker_is_gone_starts_again_soon(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    update!(Backup::query().filter(Backup::id.eq(backup.id)) {
        claimed_at: Some(laravel::now().timestamp())
    })
    .await?;
    world.app.travel(80.seconds());
    let (early, started) = world.start(&backup).await?;
    assert!(!started && early.history().is_empty(), "the worker can still be there");

    world.app.travel(20.seconds());
    assert!(world.start(&backup).await?.1);
    assert_eq!(world.latest().await?.status, BackupStatus::Running);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_takes_long_to_start_keeps_its_worker(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    runner.on_key("job.start", job(&backup, "running", 0, "null"));
    let mut slow = remote(&runner);
    let pause = slow.pause("agent.version");
    let resolver = Resolver::default();
    let claimed = async || Ok(Backup::find_or_fail(backup.id).await?.claimed_at);
    let meanwhile = async {
        pause.started.notified().await;
        let before = claimed().await?;
        world.app.travel(80.seconds());
        a_sign(before, claimed).await?;
        world.app.travel(80.seconds());
        let (second, started) = world.start(&backup).await?;
        assert!(!started && second.history().is_empty(), "two workers start one backup");
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (started, looked) = tokio::join!(
        Box::pin(backups::start(&slow, &resolver, backup.id)),
        Box::pin(meanwhile)
    );
    looked?;
    assert!(started?);
    assert_eq!(world.latest().await?.status, BackupStatus::Running);
    Ok(())
}

/// Its machine stood still for longer than a claim lasts, and something else can have begun on the server.
#[laravel::test(app = local_storage)]
async fn a_worker_that_was_held_up_for_too_long_stops(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    let mut slow = remote(&runner);
    let pause = slow.pause("agent.version");
    let resolver = Resolver::default();
    let meanwhile = async {
        pause.started.notified().await;
        world.app.travel(100.seconds());
    };
    let both = async { tokio::join!(Box::pin(backups::start(&slow, &resolver, backup.id)), meanwhile).0 };
    let started = tokio::time::timeout(std::time::Duration::from_secs(40), both).await;
    assert!(!started.expect("the worker goes on")?);
    assert_eq!(world.latest().await?.status, BackupStatus::Queued);
    assert!(world.start(&backup).await?.1, "the next worker starts it");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_whose_worker_is_gone_starts_again_soon(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    update!(BackupRestore::query().filter(BackupRestore::id.eq(restore.id)) {
        claimed_at: Some(laravel::now().timestamp())
    })
    .await?;
    it.world.app.travel(80.seconds());
    let early = server("0.15.0");
    assert_eq!(Box::pin(it.advance(&early)).await?.0.status, RestoreStatus::Queued);
    assert!(early.history().is_empty(), "the worker can still be there");

    it.world.app.travel(20.seconds());
    Box::pin(it.sent()).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Restoring);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_that_takes_long_to_start_keeps_its_worker(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    let runner = server("0.15.0");
    runner.on_key("job.start", answer("running", "reading_backup", ""));
    let mut slow = remote(&runner);
    let pause = slow.pause("agent.version");
    let resolver = Resolver::default();
    let claimed = async || Ok(BackupRestore::find_or_fail(restore.id).await?.claimed_at);
    let meanwhile = async {
        pause.started.notified().await;
        let before = claimed().await?;
        it.world.app.travel(80.seconds());
        a_sign(before, claimed).await?;
        it.world.app.travel(80.seconds());
        let second = server("0.15.0");
        Box::pin(it.advance(&second)).await?;
        assert!(second.history().is_empty(), "two workers start one restore");
        pause.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (sent, looked) = tokio::join!(
        Box::pin(restores::advance(&slow, &resolver, restore.id)),
        Box::pin(meanwhile)
    );
    looked?;
    sent?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Restoring);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_whose_follower_is_gone_is_followed_again_soon(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    world.start(&backup).await?;
    let runner = server("0.12.0");
    runner.on_key("job.status", job(&backup, "running", 5, "null"));
    let mut slow = remote(&runner);
    let pause = slow.pause("job.status");
    slow.install(&world.app);
    let follow = || world.app.job(FollowBackup { backup_id: backup.id }).into_future();

    // The panel is killed while the server answers, so this one releases nothing.
    let mut killed = Box::pin(follow());
    tokio::select! {
        _ = &mut killed => panic!("the server does not answer"),
        () = pause.started.notified() => {}
    }
    std::mem::forget(killed);

    let healthy = server("0.12.0");
    healthy.on_key("job.status", job(&backup, "running", 5, "null"));
    remote(&healthy).install(&world.app);
    world.app.travel(80.seconds());
    follow().await.assert_succeeded();
    assert!(healthy.history().is_empty(), "the worker can still be there");

    world.app.travel(20.seconds());
    follow().await.assert_released_after(4.seconds());
    assert_eq!(healthy.keys(), ["job.status"]);
    Ok(())
}
