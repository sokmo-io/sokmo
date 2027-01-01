//! Backups: from the click, over a server that has only signed URLs, to a file the owner can open.

use crate::support;

use std::time::Duration;

use crate::support::FakeRemote;
use crate::support::backups::*;
use crate::support::s3::{ACCESS_KEY, Mode, SECRET_KEY, local_storage, send};
use app::actions::{backup_retention, backups};
use app::jobs::{FollowBackup, StartBackup};
use app::models::{
    AuditLog, Backup, BackupKey, BackupStatus, BackupTrigger, BuildState, Deployment, DeploymentStatus, PhpChangeState,
    Release, Server, Site, SiteBuild, SitePhpChange, StopCause, Team, TeamRole, Trigger, User,
};
use app::services::object_storage::Bucket;
use app::services::public_http::Resolver;
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::JobWork;
use sokmo_engine::{FakeResponse, FakeRunner};

#[laravel::test(app = local_storage)]
async fn a_backup_reaches_the_bucket_encrypted_and_opens_with_the_owners_key(app: Application) -> laravel::Result<()> {
    let world = World::new(app).await?;
    let key = world.save_key().await?;
    let backup = world.request().await?;
    assert_eq!(backup.status, BackupStatus::Queued);
    world.queue.assert_pushed_times::<StartBackup>(1);

    let (runner, started) = world.start(&backup).await?;
    assert!(started);
    let request = sent_request(&runner);
    assert!(matches!(&request.work, JobWork::BackUp { database, .. } if *database == world.site.database_identity()));
    let text = serde_json::to_string(&request)?;
    assert!(!text.contains(SECRET_KEY) && !text.contains("AGE-SECRET-KEY"));
    assert!(
        !runner
            .history()
            .iter()
            .any(|c| c.script.contains("X-Amz") || c.display.contains("X-Amz"))
    );

    let upload = upload(&runner);
    let dump = dump();
    let file = work(&upload, &dump);
    // The signatures allow nothing but parts of this upload.
    let part = upload.part_url(1).unwrap();
    assert_eq!(send("GET", &part, b"").0, 403);
    assert_eq!(send("DELETE", &part, b"").0, 403);
    assert_eq!(send("PUT", &part.replace("shop/sokmo", "shop/other"), b"x").0, 403);
    assert_eq!(send("PUT", &part.replace("partNumber=1", "partNumber=2"), b"x").0, 403);

    let (running, more) = world.follow(&backup, job(&backup, "running", 16 * MIB, "null")).await?;
    assert!(more && running.status == BackupStatus::Running);
    assert_eq!(running.bytes, Some(16 * MIB as i64));
    assert!(
        world.s3.contents().objects.is_empty(),
        "nothing looks like a backup yet"
    );

    let (done, more) = world
        .follow(&running, job(&running, "succeeded", file.len(), "null"))
        .await?;
    assert!(!more);
    assert_eq!((done.status, done.error.as_deref()), (BackupStatus::Succeeded, None));
    assert_eq!((done.bytes, done.postgres_version), (Some(file.len() as i64), Some(18)));
    assert!(!done.upload_open && done.finished_at.is_some());

    let object_key = done.object_key.clone().unwrap();
    let folder = format!("shop/sokmo/backups/{}/", world.site.domain);
    assert!(
        object_key.starts_with(&folder) && object_key.ends_with(".dump.age"),
        "{object_key}"
    );
    {
        let contents = world.s3.contents();
        assert!(contents.uploads.is_empty());
        let stored = &contents.objects[&format!("/acme-files/{object_key}")];
        assert!(stored == &file && !stored.windows(64).any(|bytes| bytes == &dump[..64]));
        assert!(open(&key, stored) == dump);
    }
    assert_eq!(
        diary().await?,
        [
            "backup_key.download succeeded",
            "backup.start succeeded",
            "backup.finish succeeded"
        ]
    );

    // Looking again changes nothing.
    world.follow(&done, job(&done, "failed", 1, "\"dump_failed\"")).await?;
    assert_eq!(world.latest().await?.status, BackupStatus::Succeeded);

    let link = world
        .app
        .post(format!("/backups/{}/download", done.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await;
    link.assert_ok().assert_header("cache-control", "no-store");
    let url = link.json()["url"].as_str().unwrap().to_owned();
    assert!(url.contains("X-Amz-Expires=300") && !url.contains(SECRET_KEY));
    let (status, downloaded) = send("GET", &url, b"");
    assert!(status == 200 && downloaded == file);
    assert_eq!(send("PUT", &url, b"x").0, 403);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn there_is_no_backup_without_a_saved_key(app: Application) -> laravel::Result<()> {
    let world = World::new(app).await?;
    let path = format!("/sites/{}/backups", world.site.public_id);
    let ask = async || {
        world.app.travel(1.minute());
        world
            .app
            .post(&path)
            .acting_as(&world.owner)
            .json(json!({ "storage": world.connection.public_id }))
            .await
    };
    ask().await.assert_status(422).assert_invalid(&["backup"]);
    world.app.assert_database_empty("backups").await;

    let admin = User::factory()
        .recycle(&world.team)
        .with_role(TeamRole::Admin)
        .create()
        .await?;
    world
        .app
        .post("/backups/key")
        .acting_as(&admin)
        .with_session(confirmed())
        .json(json!({}))
        .await
        .assert_forbidden();
    // The owner too must confirm who they are.
    world
        .app
        .post("/backups/key")
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_status(423);
    world.app.assert_database_empty("backup_keys").await;

    let first = world.save_key().await?;
    assert!(first == world.save_key().await?, "it is the same key every time");
    let stored: String = laravel::db::table("backup_keys")
        .value("private_key")
        .await?
        .unwrap_or_default();
    assert!(!stored.is_empty() && !stored.contains("AGE-SECRET-KEY"));
    let public_key = BackupKey::query().first_or_fail().await?.public_key;
    assert!(first.contains(&public_key));

    ask().await.assert_redirect();
    ask().await.assert_status(422).assert_invalid(&["backup"]);
    assert_eq!(Backup::query().count().await?, 1);

    let site_page = format!("/sites/{}", world.site.public_id);
    for page in ["/backups", "/backups?view=history", site_page.as_str()] {
        support::assert_page_hides(
            &world.app,
            &world.owner,
            page,
            &["AGE-SECRET-KEY", SECRET_KEY, ACCESS_KEY, "upload_id"],
        )
        .await;
    }
    Ok(())
}

/// A build has its own place on the server, and the database hears nothing of it.
#[laravel::test(app = local_storage)]
async fn a_backup_does_not_wait_for_a_build(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let release = Release::factory().for_(Release::site, &world.site).create().await?;
    let deployment = create!(Deployment {
        team_id: world.team.id,
        site: &world.site,
        release: &release,
        trigger: Trigger::Push,
        actor: "GitHub",
        status: DeploymentStatus::Queued,
    })
    .await?;
    let mut build = create!(SiteBuild {
        deployment_id: deployment.id,
        site_id: world.site.id,
        server_id: world.site.server_id,
        memory_mib: 600,
        state: BuildState::Built,
    })
    .await?;
    // Its deploy has begun.
    let (runner, started) = world.start(&backup).await?;
    assert!(!started && runner.history().is_empty());

    update!(build {
        state: BuildState::Waiting
    })
    .await?;
    let mut change = create!(SitePhpChange {
        site_id: world.site.id,
        actor: "Ada",
        from_version: "8.5",
        to_version: "8.4",
    })
    .await?;
    assert!(!world.start(&backup).await?.1, "PHP changes");
    update!(change {
        state: PhpChangeState::Done
    })
    .await?;
    assert!(world.start(&backup).await?.1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_waits_for_deploys_and_for_the_server(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let mut server_row = Server::find_or_fail(world.site.server_id).await?;
    let refused = async || -> laravel::Result<()> {
        let (runner, started) = world.start(&backup).await?;
        assert!(!started && runner.history().is_empty());
        assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Queued);
        Ok(())
    };

    let release = Release::factory().for_(Release::site, &world.site).create().await?;
    let mut deploy = create!(Deployment {
        team_id: world.team.id,
        site: &world.site,
        release: &release,
        trigger: Trigger::Manual,
        actor: "Ada",
        status: DeploymentStatus::Queued,
    })
    .await?;
    refused().await?;
    update!(deploy {
        status: DeploymentStatus::Succeeded
    })
    .await?;

    update!(server_row { switching_agent: true }).await?;
    refused().await?;
    update!(server_row { switching_agent: false }).await?;

    // Another site of the same server is being backed up.
    let mut other = backup.clone();
    let neighbour = Site::factory()
        .recycle(&world.team)
        .recycle(&server_row)
        .create()
        .await?;
    other = create!(Backup {
        team_id: other.team_id,
        site_id: Some(neighbour.id),
        server_id: Some(server_row.id),
        storage_connection_id: other.storage_connection_id,
        kind: other.kind,
        site_name: "Other",
        domain: "other.example.com",
        database_name: "other",
        actor: "Ada",
        status: BackupStatus::Running,
        public_key: other.public_key,
    })
    .await?;
    refused().await?;
    update!(other {
        status: BackupStatus::Succeeded
    })
    .await?;

    // The first message is still in the queue, so there is no second one until it counts as lost.
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<StartBackup>(1);
    world.app.travel((StartBackup::TIMEOUT_MINUTES + 2).minutes());
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<StartBackup>(2);
    assert!(world.start(&backup).await?.1);
    // The same message twice starts one job.
    let (again, started) = world.start(&backup).await?;
    assert!(!started && again.history().is_empty());

    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<FollowBackup>(1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_cannot_start_says_why_and_leaves_nothing(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let fail = async |runner: FakeRunner, expected: &str| -> laravel::Result<()> {
        let backup = world.request().await?;
        assert!(!world.start_on(&runner, &backup).await?);
        let failed = world.latest().await?;
        let error = failed.error.unwrap_or_default();
        assert_eq!(failed.status, BackupStatus::Failed);
        assert!(error.contains(expected), "{error}");
        assert!(!failed.upload_open);
        assert!(world.s3.is_empty());
        Ok(())
    };

    fail(server("0.11.0"), "need sokmo-agent 0.12.0").await?;

    let refuses = server("0.12.0");
    refuses.on_key("job.start", FakeResponse::exit(1).stderr("Error: planted detail"));
    refuses.on_key("job.status", unknown());
    fail(refuses, "did not accept the backup").await?;

    let busy = server("0.12.0");
    busy.on_key(
        "job.start",
        FakeResponse::ok().stdout(r#"{"answer":"busy","running":"other"}"#),
    );
    fail(busy, "still busy").await?;

    world.s3.set(Mode::Refuses("POST", 403, "AccessDenied"));
    let runner = server("0.12.0");
    fail(runner.clone(), "may not write to acme-files").await?;
    assert!(!runner.keys().contains(&"job.start".to_owned()));
    world.s3.set(Mode::Works);

    let backup = world.request().await?;
    let away = FakeRemote::new().refusing("connect timed out");
    assert!(!backups::start(&away, &Resolver::default(), backup.id).await?);
    let error = world.latest().await?.error.unwrap_or_default();
    assert!(error.contains("Could not connect to"), "{error}");
    assert!(!json!(AuditLog::query().get().await?).to_string().contains("planted"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_unknown_after_a_disconnect_keeps_its_upload_until_the_deadline(
    app: Application,
) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    runner.on_key("job.start", FakeResponse::exit(255));
    runner.on_key("job.status", unknown());
    assert!(world.start_on(&runner, &backup).await?);
    let running = world.latest().await?;
    assert_eq!(running.status, BackupStatus::Running);
    assert_eq!(running.job_id.unwrap().to_string(), sent_request(&runner).id);
    assert!(running.upload_open && !world.s3.is_empty());
    assert!(!world.start_on(&runner, &backup).await?);
    assert_eq!(runner.keys().iter().filter(|key| *key == "job.start").count(), 1);

    world.app.travel(2.minutes());
    let (waiting, more) = world.follow(&running, unknown()).await?;
    assert!(more && waiting.upload_open && waiting.job_id == running.job_id);
    world.app.travel(2.minutes());
    let (failed, more) = world.follow(&running, unknown()).await?;
    assert!(!more && failed.status == BackupStatus::Failed);
    assert!(
        failed
            .error
            .unwrap()
            .contains("does not know this backup. It never started there.")
    );
    assert!(!failed.upload_open && world.s3.is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_can_arrive_and_finish_after_the_start_times_out(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    runner.on_key("job.start", FakeResponse::exit(124));
    runner.on_key("job.status", unknown());
    assert!(world.start_on(&runner, &backup).await?);
    let sent = world.latest().await?;
    let (running, more) = world.follow(&sent, job(&sent, "running", 5, "null")).await?;
    assert!(more && running.upload_open && running.status == BackupStatus::Running);
    let file = work(&upload(&runner), &dump());
    let (done, more) = world
        .follow(&running, job(&running, "succeeded", file.len(), "null"))
        .await?;
    assert!(!more && done.status == BackupStatus::Succeeded && !done.upload_open);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_lost_answer_does_not_lose_the_job(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    runner.on_key("job.start", FakeResponse::exit(255));
    runner.on_key("job.status", FakeResponse::exit(255));
    assert!(world.start_on(&runner, &backup).await?);
    let running = world.latest().await?;
    assert_eq!(running.status, BackupStatus::Running);
    assert_eq!(running.job_id.unwrap().to_string(), sent_request(&runner).id);

    // It may still be on its way.
    let (still, more) = world.follow(&running, unknown()).await?;
    assert!(more && still.status == BackupStatus::Running);
    // An unreachable server is a note, not the end.
    let (noted, more) = world.follow(&running, FakeResponse::exit(255)).await?;
    assert!(more && noted.error.unwrap().contains("keeps asking"));
    let (well, _) = world.follow(&running, job(&running, "running", 5, "null")).await?;
    assert_eq!(well.error, None);

    world.app.travel(4.minutes());
    let (gone, more) = world.follow(&running, unknown()).await?;
    assert!(!more && gone.status == BackupStatus::Failed);
    assert!(gone.error.unwrap().contains("never started"));
    assert!(world.s3.is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_answer_of_a_newer_agent_does_not_end_a_backup(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    runner.on_key("job.start", from_the_future());
    runner.on_key("job.status", unknown());
    assert!(world.start_on(&runner, &backup).await?);
    let running = world.latest().await?;
    assert_eq!((running.status, running.error.clone()), (BackupStatus::Running, None));

    // The limit of the server is over long before.
    for hours in [0, 30] {
        world.app.travel(hours.hours());
        let (noted, more) = world.follow(&running, from_the_future()).await?;
        assert!(more && noted.status == BackupStatus::Running);
        let note = noted.error.unwrap();
        assert!(
            note.contains("is newer than this Sokmo") && note.contains("Update Sokmo"),
            "{note}"
        );
        assert!(!note.contains("cannot reach"), "{note}");
    }
    // The updated panel understands it.
    let (well, _) = world.follow(&running, job(&running, "running", 5, "null")).await?;
    assert_eq!((well.status, well.error), (BackupStatus::Running, None));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_only_asks_an_agent_with_a_newer_protocol_for_its_version(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = FakeRunner::new();
    support::speaks(&runner, 2);
    assert!(!world.start_on(&runner, &backup).await?);
    assert_eq!(runner.keys(), ["agent.version"]);
    let failed = world.latest().await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    let error = failed.error.unwrap_or_default();
    assert!(error.contains("is newer than this Sokmo. Update Sokmo"), "{error}");
    assert!(world.s3.is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_a_whole_file_becomes_a_backup(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;

    // One part is missing.
    let (backup, file) = world.sent().await?;
    world.s3.contents().uploads.values_mut().next().unwrap().1.remove(&2);
    let (failed, _) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert!(failed.error.unwrap().contains("every part"));
    assert!(world.s3.is_empty());

    // The server says it sent more than storage has.
    let (backup, file) = world.sent().await?;
    let (failed, _) = world
        .follow(&backup, job(&backup, "succeeded", file.len() + 1, "null"))
        .await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert!(world.s3.is_empty());

    // pg_dump failed after some parts.
    let (backup, _) = world.sent().await?;
    let (failed, _) = world
        .follow(&backup, job(&backup, "failed", 5, "\"table_locked\""))
        .await?;
    assert!(failed.error.unwrap().contains("stayed locked"));
    assert!(world.s3.is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn trouble_in_storage_is_tried_again(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    let done = || job(&backup, "succeeded", file.len(), "null");
    for mode in [Mode::Refuses("GET", 503, "SlowDown"), Mode::FailsLate] {
        world.s3.behave(mode);
        let (waiting, more) = world.follow(&backup, done()).await?;
        assert!(more && waiting.status == BackupStatus::Running);
        assert!(waiting.error.unwrap().contains("Try again in a few minutes"));
    }
    // Storage completes it, but the panel does not hear that. The next look finds the file.
    world.s3.behave(Mode::CompletesInSilence);
    assert!(world.follow(&backup, done()).await?.1);
    world.s3.behave(Mode::Works);
    let (saved, _) = world.follow(&backup, done()).await?;
    assert_eq!((saved.status, saved.error), (BackupStatus::Succeeded, None));

    // A day later there is no hope left.
    let (backup, file) = world.sent().await?;
    world.s3.behave(Mode::Refuses("GET", 503, "SlowDown"));
    world.app.travel(25.hours());
    let (failed, more) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert!(!more && failed.status == BackupStatus::Failed);
    Ok(())
}

/// A second site on the same server, with a backup in line.
async fn neighbour(world: &World) -> laravel::Result<Backup> {
    let mut other = support::backups::site(&world.team).await?;
    update!(other {
        server_id: world.site.server_id
    })
    .await?;
    backups::request(&world.owner, &other, world.connection.public_id).await
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_waits_for_storage_holds_up_nobody(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    let other = neighbour(&world).await?;
    assert!(!world.start(&other).await?.1, "the server still works on the first one");

    world.s3.behave(Mode::RefusesParts(503, "SlowDown"));
    let done = job(&backup, "succeeded", file.len(), "null");
    let (waiting, more) = world.follow(&backup, done).await?;
    assert!(more && waiting.status == BackupStatus::Running);
    world.queue.assert_pushed_times::<StartBackup>(2);
    // Until then, the queue takes the same job only once.
    world.app.travel(32.minutes());
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<StartBackup>(3);
    assert!(world.start(&other).await?.1);

    // A deploy has nothing to stop there any more.
    let nobody = FakeRunner::new();
    backups::give_way(&remote(&nobody), &Resolver::default(), &world.site).await?;
    // Nobody has to ask the server again either.
    world.app.travel(20.hours());
    assert!(backups::follow(&remote(&nobody), &Resolver::default(), backup.id).await?);
    world.s3.behave(Mode::Works);
    assert!(!backups::follow(&remote(&nobody), &Resolver::default(), backup.id).await?);
    assert!(nobody.keys().is_empty());
    let saved = Backup::find_or_fail(backup.id).await?;
    assert_eq!((saved.status, saved.error), (BackupStatus::Succeeded, None));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_key_that_may_not_finish_a_backup_ends_it_within_minutes(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    let done = || job(&backup, "succeeded", file.len(), "null");
    let refuses = Mode::RefusesParts(403, "AccessDenied");
    world.s3.behave(refuses);
    assert!(world.follow(&backup, done()).await?.1, "one refusal can be a mistake");
    // Other trouble in between, and the count starts again.
    world.app.travel(4.minutes());
    world.s3.behave(Mode::RefusesParts(503, "SlowDown"));
    assert!(world.follow(&backup, done()).await?.1);
    world.s3.behave(refuses);
    for _ in 0..5 {
        world.app.travel(1.minute());
        assert!(world.follow(&backup, done()).await?.1);
    }
    world.app.travel(1.minute());
    let (failed, more) = world.follow(&backup, done()).await?;
    assert!(!more && failed.status == BackupStatus::Failed);
    let reason = failed.error.unwrap();
    assert!(reason.contains("That needs ListMultipartUploadParts"), "{reason}");
    assert!(world.s3.is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn stop_ends_a_backup_that_only_waits_for_storage(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    for known in [true, false] {
        let (backup, file) = world.sent().await?;
        world.s3.behave(Mode::RefusesParts(503, "SlowDown"));
        let done = || job(&backup, "succeeded", file.len(), "null");
        if known {
            assert!(world.follow(&backup, done()).await?.1);
        }
        let mut remote = FakeRemote::new();
        remote.runner.on_key("job.stop", done());
        if known {
            // Nothing there has to be stopped.
            remote.refuse = Some("away".to_owned());
        }
        remote.install(&world.app);
        world
            .app
            .delete(format!("/backups/{}/run", backup.public_id))
            .acting_as(&world.owner)
            .await
            .assert_redirect();
        let stopped = Backup::find_or_fail(backup.id).await?;
        assert_eq!(stopped.status, BackupStatus::Stopped);
        assert!(stopped.error.unwrap().contains("stopped it"));
        assert!(world.s3.is_empty(), "its parts cost money");
        assert_eq!(world.latest().await?.id, backup.id, "it does not run again");
    }

    // A site that is removed keeps its last backup.
    let (backup, file) = world.sent().await?;
    world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    let nobody = FakeRunner::new();
    backups::stop_for_removal(&remote(&nobody), &Resolver::default(), &world.site).await?;
    world.s3.behave(Mode::Works);
    assert!(!backups::follow(&remote(&nobody), &Resolver::default(), backup.id).await?);
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Succeeded);
    Ok(())
}

/// Its end would put the next backup of the site in line.
#[laravel::test(app = local_storage)]
async fn a_backup_of_a_site_of_a_newer_version_is_not_stopped(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (sent, _) = world.sent().await?;
    let id = world.site.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let runner = FakeRemote::new().install(&world.app);
    world
        .app
        .delete(format!("/backups/{}/run", sent.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("backup", app::models::Runtime::UNKNOWN)]);
    assert!(runner.keys().is_empty());
    let same = Backup::find_or_fail(sent.id).await?;
    assert!(same.status.active() && same.stopping.is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn stop_says_when_the_backup_was_done_before_it(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    FakeRemote::new().install(&world.app);
    let (done, _) = world.finished().await?;
    let (sent, _) = world.sent().await?;
    let (failed, _) = world.follow(&sent, job(&sent, "failed", 5, "\"dump_failed\"")).await?;
    let domain = &world.site.domain;
    for (backup, says) in [
        (
            done,
            format!("The backup of {domain} was done before Sokmo could stop it."),
        ),
        (failed, format!("The backup of {domain} had ended already.")),
    ] {
        let response = world
            .app
            .delete(format!("/backups/{}/run", backup.public_id))
            .acting_as(&world.owner)
            .from("/backups")
            .await;
        response.assert_redirect_to("/backups");
        world
            .app
            .get("/backups")
            .acting_as(&world.owner)
            .with_cookies_from(&response)
            .await
            .assert_inertia()
            .flash("error", says);
        assert_eq!(Backup::find_or_fail(backup.id).await?.status, backup.status);
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_server_page_shows_the_age_of_the_data(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (good, _) = world.finished().await?;
    let (late, _) = world.finished().await?;
    let began = good.started_at.unwrap();
    // It began before the other one, and storage had it later.
    update!(Backup::query().filter(Backup::id.eq(late.id)) {
        started_at: Some(began.minus(6.hours())),
        finished_at: Some(began.plus(6.hours())),
    })
    .await?;
    let mut server = Server::find_or_fail(world.site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    let page = world
        .app
        .get(format!("/servers/{}", server.public_id))
        .acting_as(&world.owner)
        .await;
    page.assert_inertia().equals("contents.last_backup_at", json!(began));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn what_a_failed_backup_leaves_is_removed_later(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.sent().await?;
    world.s3.behave(Mode::Refuses("DELETE", 503, "SlowDown"));
    let (failed, _) = world
        .follow(&backup, job(&backup, "failed", 5, "\"dump_failed\""))
        .await?;
    assert!(failed.upload_open && failed.clean_up_at.is_some());

    world.queue.assert_pushed_times::<FollowBackup>(0);
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<FollowBackup>(0);
    world.app.travel(2.minutes());
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<FollowBackup>(1);
    world.s3.behave(Mode::Works);
    backups::clean_up(&Resolver::default(), backup.id).await?;
    assert!(world.s3.is_empty() && !world.latest().await?.upload_open);

    // The panel stopped before it saved the upload's ID: the exact name finds it.
    let (mut lost, _) = world.sent().await?;
    let near = format!("/acme-files/{}2", lost.object_key.clone().unwrap());
    world
        .s3
        .contents()
        .uploads
        .insert("someone else's".into(), (near, Default::default()));
    update!(lost {
        upload_id: None::<String>,
        status: BackupStatus::Failed,
    })
    .await?;
    backups::clean_up(&Resolver::default(), lost.id).await?;
    let left: Vec<_> = world.s3.contents().uploads.keys().cloned().collect();
    assert_eq!(left, ["someone else's"]);
    Ok(())
}

/// Waits until the row says so, while something else is at work.
async fn until(id: u64, says: impl Fn(&Backup) -> bool) -> laravel::Result<Backup> {
    for _ in 0..500 {
        let backup = Backup::find_or_fail(id).await?;
        if says(&backup) {
            return Ok(backup);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never said so");
}

#[laravel::test(app = local_storage)]
async fn storage_that_does_not_answer_keeps_few_workers(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut waiting = Vec::new();
    for _ in 0..3 {
        let (mut backup, file) = world.sent().await?;
        update!(backup {
            job_ended_at: Some(laravel::now().timestamp()),
            bytes: Some(i64::try_from(file.len())?),
        })
        .await?;
        // One site has one running backup, so the others belong to no site.
        update!(backup { site_id: None::<u64> }).await?;
        waiting.push(backup);
    }
    let nobody = FakeRunner::new();
    let (remote, resolver) = (remote(&nobody), Resolver::default());
    let follow = |backup: &Backup| backups::follow(&remote, &resolver, backup.id);
    world.s3.behave(Mode::Holds("POST"));
    // The database keeps microseconds, and the clock of Linux has nanoseconds.
    world.app.freeze_second();
    let now = laravel::now().timestamp();
    let last = async {
        for backup in &waiting[..2] {
            // The next try is known before this one ends, so one that is cut off waits too.
            let backup = until(backup.id, |backup| backup.store_after.is_some()).await?;
            assert!(backup.store_after >= Some(now.plus(1.minute())));
        }
        // A third one of the same team does not ask at all.
        let asked = world.s3.seen().len();
        assert!(follow(&waiting[2]).await?);
        assert!(Backup::find_or_fail(waiting[2].id).await?.store_after.is_none());
        backups::move_along(&resolver).await?;
        world.queue.assert_pushed_times::<FollowBackup>(1);
        assert!(world.s3.seen().len() <= asked + 4);
        world.s3.behave(Mode::Works);
        Ok::<_, laravel::Error>(())
    };
    let (first, second, last) = tokio::join!(follow(&waiting[0]), follow(&waiting[1]), last);
    last?;
    assert!(!first? && !second?);
    assert!(!follow(&waiting[2]).await?, "their places are free again");
    for backup in waiting {
        assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Succeeded);
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_list_of_parts_is_read_while_it_goes_on(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    let (key, upload) = (backup.object_key.clone().unwrap(), backup.upload_id.clone().unwrap());
    world.s3.contents().uploads.get_mut(&upload).unwrap().1 = (1..=500).map(|number| (number, vec![b'a'])).collect();
    let bucket = Bucket::open(&world.connection, &Resolver::default(), true).await?;
    // Two on a page, so these are 250 pages.
    assert_eq!(bucket.parts(&key, &upload).await?.len(), 500);

    // A list that begins again and again ends.
    world.s3.behave(Mode::RepeatsParts);
    let asked = world.s3.seen().len();
    let (backup, more) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert!(more && backup.error.unwrap().contains("in a way Sokmo cannot read"));
    assert_eq!(world.s3.seen().len() - asked, 2);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn storage_that_takes_too_long_is_asked_later(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    world.s3.behave(Mode::Hangs);
    let (backup, more) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert!(more && backup.error.unwrap().contains("took too long to answer"));
    assert!(backup.store_after > Some(laravel::now().timestamp()));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn few_clean_ups_wait_for_storage_at_once(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut left = Vec::new();
    for _ in 0..3 {
        let (mut backup, _) = world.sent().await?;
        update!(backup {
            site_id: None::<u64>,
            status: BackupStatus::Failed,
            clean_up_at: Some(laravel::now().timestamp()),
        })
        .await?;
        left.push(backup);
    }
    let resolver = Resolver::default();
    let clean = |backup: &Backup| backups::clean_up(&resolver, backup.id);
    world.s3.behave(Mode::Holds("DELETE"));
    let last = async {
        let now = laravel::now().timestamp();
        for backup in &left[..2] {
            until(backup.id, |backup| backup.clean_up_at > Some(now)).await?;
        }
        let asked = world.s3.seen().len();
        tokio::time::timeout(Duration::from_secs(5), clean(&left[2])).await??;
        assert!(world.s3.seen().len() <= asked + 2);
        // The next minute tries it again.
        let third = Backup::find_or_fail(left[2].id).await?;
        assert!(third.upload_open && third.clean_up_at <= Some(laravel::now().timestamp()));
        Ok::<_, laravel::Error>(())
    };
    let last = async {
        let last = last.await;
        world.s3.behave(Mode::Works);
        last
    };
    let (first, second, last) = tokio::join!(clean(&left[0]), clean(&left[1]), last);
    first?;
    second?;
    last?;
    clean(&left[2]).await?;
    assert!(world.s3.is_empty(), "their places are free again");
    Ok(())
}

/// The panel stopped while it started this backup: its upload is open, and no job has it.
async fn cut_off(world: &World) -> laravel::Result<Backup> {
    let (mut backup, _) = world.sent().await?;
    update!(backup {
        status: BackupStatus::Queued,
        job_id: None::<Uuid>,
        started_at: None::<Timestamp>,
        claimed_at: None::<Timestamp>,
    })
    .await?;
    Ok(backup)
}

#[laravel::test(app = local_storage)]
async fn a_start_that_was_cut_off_waits_for_its_turn_at_storage(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut left = Vec::new();
    for _ in 0..2 {
        let (mut backup, _) = world.sent().await?;
        update!(backup {
            site_id: None::<u64>,
            status: BackupStatus::Failed,
        })
        .await?;
        left.push(backup);
    }
    let again = cut_off(&world).await?;
    let old = again.upload_id.clone().unwrap();
    let resolver = Resolver::default();
    let clean = |backup: &Backup| backups::clean_up(&resolver, backup.id);
    world.s3.behave(Mode::Holds("DELETE"));
    let last = async {
        let now = laravel::now().timestamp();
        for backup in &left {
            until(backup.id, |backup| backup.clean_up_at > Some(now)).await?;
        }
        let start = tokio::time::timeout(Duration::from_secs(5), world.start(&again)).await;
        world.s3.behave(Mode::Works);
        start.expect("it does not wait for storage")
    };
    let (first, second, last) = tokio::join!(clean(&left[0]), clean(&left[1]), last);
    first?;
    second?;
    let (runner, started) = last?;
    assert!(!started && runner.keys().iter().all(|key| key != "job.start"));
    let waiting = Backup::find_or_fail(again.id).await?;
    assert_eq!((waiting.status, waiting.claimed_at), (BackupStatus::Queued, None));
    assert!(waiting.upload_open && world.s3.contents().uploads.contains_key(&old));

    // The next minute starts it.
    assert!(world.start(&again).await?.1);
    let contents = world.s3.contents();
    assert!(contents.uploads.len() == 1 && !contents.uploads.contains_key(&old));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn trouble_with_an_old_upload_is_asked_about_once(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let again = cut_off(&world).await?;
    world.s3.behave(Mode::Refuses("DELETE", 503, "SlowDown"));
    let asked = world.s3.seen().len();
    assert!(!world.start(&again).await?.1);
    let failed = Backup::find_or_fail(again.id).await?;
    assert!(failed.status == BackupStatus::Failed && failed.error.is_some() && failed.upload_open);
    assert_eq!(world.s3.seen().len() - asked, 1);

    // The same when a job sees the end of a backup.
    let (backup, _) = world.sent().await?;
    let runner = FakeRemote::new().install(&world.app);
    runner.on_key("job.status", job(&backup, "failed", 5, "\"dump_failed\""));
    let asked = world.s3.seen().len();
    let backup_id = backup.id;
    world.app.job(FollowBackup { backup_id }).await.assert_succeeded();
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Failed);
    assert_eq!(world.s3.seen().len() - asked, 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_running_backup_keeps_no_worker_between_two_looks(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (mut backup, _) = world.sent().await?;
    let runner = FakeRemote::new().install(&world.app);
    runner.on_key("job.status", job(&backup, "running", 5, "null"));
    let backup_id = backup.id;
    let look = |number| world.app.job(FollowBackup { backup_id }).attempt(number).into_future();
    for number in [1, 8] {
        look(number).await.assert_released_after(4.seconds());
    }
    // The next minute goes on.
    look(9).await.assert_succeeded();

    // Nobody waits for one of the schedule.
    update!(backup {
        trigger: BackupTrigger::Schedule
    })
    .await?;
    look(1).await.assert_released_after(4.seconds());
    look(2).await.assert_succeeded();
    assert_eq!(Backup::find_or_fail(backup_id).await?.status, BackupStatus::Running);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_try_that_is_cut_off_keeps_the_end_of_a_refusal(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (mut backup, file) = world.sent().await?;
    let now = laravel::now();
    let refused = now.minus(1.minute()).timestamp();
    update!(backup {
        started_at: Some(now.minus(3.hours()).timestamp()),
        job_ended_at: Some(now.minus(2.hours()).timestamp()),
        bytes: Some(i64::try_from(file.len())?),
        refused_since: Some(refused),
    })
    .await?;
    world.s3.behave(Mode::Holds("GET"));
    let (nobody, resolver) = (FakeRunner::new(), Resolver::default());
    let remote = remote(&nobody);
    // The panel stops while storage has not answered.
    let row = tokio::select! {
        _ = backups::follow(&remote, &resolver, backup.id) => panic!("storage does not answer"),
        row = until(backup.id, |backup| backup.store_after.is_some()) => row?,
    };
    world.s3.behave(Mode::Works);
    let next = row.store_after.unwrap();
    assert!(next > now.timestamp() && next <= refused.plus(5.minutes()), "{next}");
    Ok(())
}

/// A job that waited long for a worker, and the one of the next minute.
#[laravel::test(app = local_storage)]
async fn two_jobs_never_look_at_the_same_backup_together(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let world = World::ready(app).await?;
    let (mut backup, file) = world.sent().await?;
    let long_ago = laravel::now().minus(1.hour()).timestamp();
    update!(backup {
        started_at: Some(long_ago),
        job_ended_at: Some(long_ago),
        bytes: Some(i64::try_from(file.len())?),
    })
    .await?;
    world.s3.behave(Mode::Holds("GET"));
    FakeRemote::new().install(&world.app);
    let id = backup.id;
    let look = || world.app.job(FollowBackup { backup_id: id }).into_future();
    let second = async {
        let mut row = until(id, |backup| backup.store_after.is_some()).await?;
        update!(row {
            store_after: Some(long_ago)
        })
        .await?;
        let second = tokio::time::timeout(Duration::from_secs(5), look()).await;
        second.expect("it does not wait for storage").assert_succeeded();
        laravel::Result::Ok(())
    };
    let result: laravel::Result<()> = tokio::select! {
        _ = look() => panic!("storage does not answer"),
        result = second => result,
    };
    result?;
    assert_eq!(Backup::find_or_fail(id).await?.store_after, Some(long_ago));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_upload_is_gone_only_when_storage_says_so(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (mut backup, _) = world.sent().await?;
    let object = format!("/acme-files/{}", backup.object_key.clone().unwrap());
    update!(backup {
        upload_id: None::<String>,
        status: BackupStatus::Failed,
    })
    .await?;
    let resolver = Resolver::default();
    // Sokmo cannot name this one.
    let upload = (object.clone(), Default::default());
    world.s3.contents().uploads.insert("x".repeat(1025), upload.clone());
    backups::clean_up(&resolver, backup.id).await?;
    assert!(Backup::find_or_fail(backup.id).await?.upload_open);

    // A list can stop before its end.
    world.s3.contents().uploads = [("one".to_owned(), upload.clone()), ("two".to_owned(), upload)].into();
    world.s3.behave(Mode::ShortLists);
    for left in [1, 0] {
        assert!(Backup::find_or_fail(backup.id).await?.upload_open);
        world.app.travel(5.minutes());
        backups::clean_up(&resolver, backup.id).await?;
        assert_eq!(world.s3.contents().uploads.len(), left);
    }
    assert!(!Backup::find_or_fail(backup.id).await?.upload_open);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_clean_up_does_a_little_at_a_time(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (mut backup, _) = world.sent().await?;
    let object = format!("/acme-files/{}", backup.object_key.clone().unwrap());
    for number in 0..11 {
        let upload = (object.clone(), Default::default());
        world.s3.contents().uploads.insert(format!("left-{number}"), upload);
    }
    update!(backup {
        upload_id: None::<String>,
        status: BackupStatus::Failed,
        clean_up_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let resolver = Resolver::default();
    // The next time is saved before the work begins.
    world.s3.behave(Mode::Holds("DELETE"));
    let now = laravel::now().timestamp();
    let (done, waits) = tokio::join!(backups::clean_up(&resolver, backup.id), async {
        let row = until(backup.id, |backup| backup.clean_up_at > Some(now)).await;
        world.s3.behave(Mode::Works);
        row
    });
    done?;
    assert!(waits?.upload_open);
    assert_eq!(world.s3.contents().uploads.len(), 2);
    assert!(Backup::find_or_fail(backup.id).await?.upload_open);
    world.app.travel(5.minutes());
    backups::clean_up(&resolver, backup.id).await?;
    assert!(world.s3.is_empty() && !Backup::find_or_fail(backup.id).await?.upload_open);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_deploy_stops_a_running_backup(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", job(&backup, "stopped", 5, "null"));
    backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(runner.keys(), ["job.stop"]);
    let stopped = Backup::find_or_fail(backup.id).await?;
    assert_eq!(stopped.status, BackupStatus::Stopped);
    assert!(stopped.error.unwrap().contains("deploy"));
    assert!(world.s3.is_empty());
    let (late, _) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(late.status, BackupStatus::Stopped);

    // It waits for its next chance, for the same person. That person can still call it off.
    let again = world.latest().await?;
    assert_eq!((again.status, again.deploy_stops), (BackupStatus::Queued, 1));
    assert_eq!((&again.actor, again.start_after), (&backup.actor, None));
    world
        .app
        .delete(format!("/backups/{}/run", again.public_id))
        .acting_as(&world.owner)
        .await
        .assert_redirect();
    assert_eq!(world.latest().await?.status, BackupStatus::Stopped);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_deploy_leaves_a_backup_that_has_ended_or_not_begun(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    // One that has ended well on its server is still finished.
    let (backup, file) = world.sent().await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", job(&backup, "succeeded", file.len(), "null"));
    backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(world.latest().await?.status, BackupStatus::Running);
    let (saved, _) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(saved.status, BackupStatus::Succeeded);

    // One that has not started waits, and a deploy leaves it alone.
    let waiting = world.request().await?;
    let runner = FakeRunner::new();
    backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert!(runner.history().is_empty());
    assert_eq!(world.latest().await?.status, BackupStatus::Queued);

    // A removal stops that one too.
    backups::stop_for_removal(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(Backup::find_or_fail(waiting.id).await?.status, BackupStatus::Stopped);
    Ok(())
}

/// Stops the backup while the panel is sending it, as a deploy in another worker does.
struct StopsMeanwhile {
    inner: FakeRemote,
    backup: u64,
}

#[async_trait::async_trait]
impl Remote for StopsMeanwhile {
    async fn scan_host_key(&self, server: &Server) -> Option<String> {
        self.inner.scan_host_key(server).await
    }

    async fn connect_with_timeout(
        &self,
        server: &Server,
        timeout: Option<Duration>,
    ) -> laravel::Result<app::services::remote::Connection> {
        update!(Backup::query().filter(Backup::id.eq(self.backup)) {
            status: BackupStatus::Stopped
        })
        .await?;
        self.inner.connect_with_timeout(server, timeout).await
    }

    fn health(&self) -> std::sync::Arc<dyn sokmo_engine::HealthChecker> {
        self.inner.health()
    }

    async fn panel_online(&self) -> bool {
        true
    }

    async fn answers_outside(&self, _: std::net::IpAddr) -> Option<bool> {
        None
    }

    async fn reaches(&self, _: std::net::SocketAddr) -> bool {
        true
    }
}

#[laravel::test(app = local_storage)]
async fn a_backup_stopped_while_it_starts_never_reaches_the_server(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    let remote = StopsMeanwhile {
        inner: remote(&runner),
        backup: backup.id,
    };
    backups::start(&remote, &Resolver::default(), backup.id).await?;
    assert!(!runner.keys().contains(&"job.start".to_owned()));
    assert_eq!(world.latest().await?.status, BackupStatus::Stopped);
    assert!(world.s3.is_empty() && !world.latest().await?.upload_open);
    Ok(())
}

/// A deploy reads the backup, then a worker sends its job, and then the deploy stops what it read.
#[laravel::test(app = local_storage)]
async fn a_deploy_stops_the_job_that_was_sent_after_it_looked(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let seen = world.request().await?;
    assert_eq!(seen.job_id, None);
    let (_, started) = world.start(&seen).await?;
    assert!(started);
    let runner = FakeRunner::new();
    runner.on_key(
        "job.stop",
        job(&Backup::find_or_fail(seen.id).await?, "stopped", 5, "null"),
    );
    let reason = "A deploy stopped it.";
    backups::stop(&remote(&runner), &Resolver::default(), &seen, StopCause::Deploy, reason).await?;
    assert_eq!(runner.keys(), ["job.stop"]);
    assert_eq!(Backup::find_or_fail(seen.id).await?.status, BackupStatus::Stopped);
    Ok(())
}

/// The deploy was first, and its worker ended before it could save that the backup is over.
#[laravel::test(app = local_storage)]
async fn a_backup_that_a_deploy_wants_to_stop_is_never_sent(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut backup = world.request().await?;
    update!(backup {
        stopping: Some(StopCause::Deploy)
    })
    .await?;
    let (runner, _) = world.start(&backup).await?;
    assert_eq!(sent_job(&runner), None);
    assert!(world.s3.is_empty());
    let ended = Backup::find_or_fail(backup.id).await?;
    assert_eq!((ended.status, ended.upload_open), (BackupStatus::Stopped, false));
    // The deploy only put it off.
    let again = world.latest().await?;
    assert_eq!((again.status, again.stopping), (BackupStatus::Queued, None));
    Ok(())
}

/// The stop can reach the server before the job does.
#[laravel::test(app = local_storage)]
async fn no_deploy_begins_while_a_backup_is_on_its_way_to_the_server(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    world.start(&backup).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", unknown());
    let server = Server::find_or_fail(world.site.server_id).await?;
    let still = backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(still, Some(server.name));
    assert_eq!(world.latest().await?.status, BackupStatus::Running);

    // Long after that, it never came.
    world.app.travel(4.minutes());
    let still = backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(still, None);
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Stopped);
    Ok(())
}

/// A deploy gave up on the backup while its job was on its way. The worker that sent it ends it there.
#[laravel::test(app = local_storage)]
async fn the_worker_stops_a_job_that_nobody_wants_once_it_arrived(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    let runner = server("0.12.0");
    let (sent, id) = (job(&backup, "running", 0, "null"), backup.id);
    runner.on_key("job.start", sent);
    runner.on_key("job.stop", job(&backup, "stopped", 0, "null"));
    laravel::db::default_connection()?
        .query(
            "CREATE FUNCTION stop_it() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                NEW.stopping = 'deploy'; RETURN NEW;
             END $$",
        )
        .statement()
        .await?;
    laravel::db::default_connection()?
        .query(
            "CREATE TRIGGER stop_it BEFORE UPDATE ON backups FOR EACH ROW
             WHEN (OLD.status = 'queued' AND NEW.status = 'running') EXECUTE FUNCTION stop_it()",
        )
        .statement()
        .await?;
    assert!(world.start_on(&runner, &backup).await?);
    assert!(runner.keys().contains(&"job.stop".to_owned()));
    let (ended, _) = world.follow(&backup, job(&backup, "stopped", 0, "null")).await?;
    assert_eq!((ended.id, ended.status), (id, BackupStatus::Stopped));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn deleting_removes_exactly_one_file(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (first, _) = world.finished().await?;
    world.app.travel(1.minute());
    let (second, _) = world.finished().await?;
    let delete = async |backup: &Backup, body: serde_json::Value| {
        world
            .app
            .delete(format!("/backups/{}", backup.public_id))
            .acting_as(&world.owner)
            .with_session(confirmed())
            .json(body)
            .await
    };

    world
        .app
        .delete(format!("/backups/{}", first.public_id))
        .acting_as(&world.owner)
        .await
        .assert_status(423);

    world.s3.behave(Mode::Refuses("DELETE", 403, "AccessDenied"));
    let refused = delete(&first, json!({})).await;
    refused.assert_status(422).assert_invalid(&["backup"]);
    assert_eq!(Backup::query().count().await?, 2);

    world.s3.behave(Mode::Works);
    delete(&first, json!({})).await.assert_redirect();
    let left: Vec<_> = world.s3.contents().objects.keys().cloned().collect();
    assert_eq!(left, [format!("/acme-files/{}", second.object_key.clone().unwrap())]);

    // The bucket is gone for good: the panel forgets the backup and touches nothing.
    delete(&second, json!({ "keep_file": true })).await.assert_redirect();
    assert_eq!(world.s3.contents().objects.len(), 1);
    world.app.assert_database_empty("backups").await;
    Ok(())
}

async fn delete(world: &World, backup: &Backup) -> laravel::testing::TestResponse {
    world
        .app
        .delete(format!("/backups/{}", backup.public_id))
        .acting_as(&world.owner)
        .with_session(confirmed())
        .json(json!({}))
        .await
}

#[laravel::test(app = local_storage)]
async fn a_backup_whose_file_is_gone_is_never_a_good_one_again(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    world.s3.behave(Mode::DeletesInSilence);
    delete(&world, &backup)
        .await
        .assert_redirect()
        .assert_valid(&["backup"]);
    assert!(world.s3.contents().objects.is_empty());
    world.app.assert_database_empty("backups").await;
    let told = AuditLog::query()
        .filter(AuditLog::action.eq("backup.delete"))
        .first_or_fail()
        .await?;
    assert_eq!(
        (told.actor_name, told.result),
        (world.owner.name, "succeeded".to_owned())
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_storage_does_not_delete_is_a_good_one_again(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    world.s3.behave(Mode::RefusesAll);
    delete(&world, &backup).await.assert_status(422);
    let after = Backup::find_or_fail(backup.id).await?;
    assert_eq!((after.status, after.clean_up_at), (BackupStatus::Succeeded, None));
    Ok(())
}

/// Storage can still be deleting the file when it says that it has it.
#[laravel::test(app = local_storage)]
async fn a_file_that_is_there_after_a_lost_answer_can_still_go(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    world.s3.behave(Mode::Ignores(&["DELETE"]));
    delete(&world, &backup)
        .await
        .assert_redirect()
        .assert_valid(&["backup"]);
    let after = Backup::find_or_fail(backup.id).await?;
    assert_eq!(after.status, BackupStatus::Expired);
    assert!(after.clean_up_at.is_some());

    world.s3.contents().objects.clear();
    world.s3.behave(Mode::Works);
    backup_retention::delete_from(&Resolver::default(), world.connection.id).await?;
    world.app.assert_database_empty("backups").await;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_stays_deleting_until_storage_answers(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    world.s3.behave(Mode::Ignores(&["DELETE", "HEAD"]));
    delete(&world, &backup)
        .await
        .assert_redirect()
        .assert_valid(&["backup"]);
    let after = Backup::find_or_fail(backup.id).await?;
    assert_eq!(after.status, BackupStatus::Expired);
    assert!(after.error.unwrap().contains("did not say"));
    let told = AuditLog::query()
        .filter(AuditLog::action.eq("backup.delete"))
        .first_or_fail()
        .await?;
    assert_eq!((told.actor_name, told.result), (world.owner.name, "started".to_owned()));
    assert_eq!(world.s3.contents().objects.len(), 1);

    world.s3.behave(Mode::Works);
    backup_retention::delete_from(&Resolver::default(), world.connection.id).await?;
    assert!(world.s3.contents().objects.is_empty());
    world.app.assert_database_empty("backups").await;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn trouble_in_the_panel_does_not_throw_a_backup_away(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let backup = world.request().await?;
    next_read_fails("backups").await?;
    let (_, started) = world.start(&backup).await?;
    assert!(reads_work_again("backups").await?);
    let backup = Backup::find_or_fail(backup.id).await?;
    assert!(started && backup.job_id.is_some());
    assert_eq!((backup.status, backup.error), (BackupStatus::Running, None));
    assert!(backup.upload_open);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn no_restore_begins_from_a_backup_that_is_being_deleted(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    let path = format!("/backups/{}", backup.public_id);
    let delete = async |body: serde_json::Value| {
        world
            .app
            .delete(&path)
            .acting_as(&world.owner)
            .with_session(confirmed())
            .json(body)
            .await
    };
    let restore = async || {
        world
            .app
            .post(format!("{path}/restore"))
            .acting_as(&world.owner)
            .json(json!({}))
            .await
    };

    // Storage did not delete it, so it is a good one again.
    world.s3.behave(Mode::Refuses("DELETE", 403, "AccessDenied"));
    delete(json!({})).await.assert_status(422).assert_invalid(&["backup"]);
    let after = Backup::find_or_fail(backup.id).await?;
    assert_eq!((after.status, after.clean_up_at), (BackupStatus::Succeeded, None));

    world.s3.behave(Mode::Holds("DELETE"));
    let before = world.s3.seen().len();
    let (deleted, ()) = tokio::join!(delete(json!({})), async {
        while world.s3.seen().len() == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let asked = restore().await;
        let half = Backup::find_or_fail(backup.id).await.unwrap();
        world.s3.behave(Mode::Works);
        asked.assert_status(422).assert_invalid(&["restore"]);
        // If the panel stopped now, the hourly clean-up would finish the work.
        assert_eq!(half.status, BackupStatus::Expired);
        assert!(half.clean_up_at.unwrap() > laravel::now().timestamp());
    });
    deleted.assert_redirect();
    world.app.assert_database_empty("backup_restores").await;
    world.app.assert_database_empty("backups").await;
    assert!(world.s3.contents().objects.is_empty());

    // Neither way takes a backup from a restore that reads it.
    world.app.travel(1.minute());
    let (backup, _) = world.finished().await?;
    let path = format!("/backups/{}", backup.public_id);
    world
        .app
        .post(format!("{path}/restore"))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_redirect();
    for keep_file in [true, false] {
        world
            .app
            .delete(&path)
            .acting_as(&world.owner)
            .with_session(confirmed())
            .json(json!({ "keep_file": keep_file }))
            .await
            .assert_status(422)
            .assert_invalid(&["backup"]);
    }
    assert_eq!(Backup::find_or_fail(backup.id).await?.status, BackupStatus::Succeeded);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_connection_that_holds_backups_stays_where_it_is(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    let path = format!("/storage/{}", world.connection.public_id);
    let change = async |endpoint: &str, bucket: &str, prefix: &str| {
        world.app.travel(1.minute());
        world
            .app
            .put(&path)
            .acting_as(&world.owner)
            .json(json!({
                "name": "Renamed", "endpoint": endpoint, "region": "eu-west-1", "bucket": bucket, "prefix": prefix,
            }))
            .await
    };
    let remove = async || world.app.delete(&path).acting_as(&world.owner).json(json!({})).await;

    change(&world.s3.endpoint, "other-files", "shop")
        .await
        .assert_status(422)
        .assert_invalid(&["bucket"]);
    change("http://127.0.0.1:9", "acme-files", "shop")
        .await
        .assert_status(422)
        .assert_invalid(&["bucket"]);
    change(&world.s3.endpoint, "acme-files", "elsewhere")
        .await
        .assert_redirect();
    remove().await.assert_status(422).assert_invalid(&["storage"]);
    world
        .app
        .get("/storage")
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("connections.0.backups", 1);

    // The folder changed, and the backup is still found: its whole name is saved.
    let link = world
        .app
        .post(format!("/backups/{}/download", backup.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await;
    assert_eq!(send("GET", link.json()["url"].as_str().unwrap(), b"").0, 200);

    let mut failed = backup.clone();
    update!(failed {
        status: BackupStatus::Failed
    })
    .await?;
    remove().await.assert_redirect();
    assert_eq!(world.latest().await?.storage_connection_id, None);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn backups_outlive_their_site(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    Site::find_or_fail(world.site.id).await?.delete().await?;
    let kept = world.latest().await?;
    assert_eq!((kept.site_id, kept.status), (None, BackupStatus::Succeeded));
    world
        .app
        .get("/backups?view=history")
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .component("Backups/Index")
        .first("backups", |row| {
            row.equals("domain", world.site.domain.clone())
                .equals("site_id", serde_json::Value::Null)
                .equals("bucket", "acme-files")
                .equals("object_key", backup.object_key.clone().unwrap())
                .etc()
        });

    // One that was waiting ends by itself.
    let mut orphan = kept;
    update!(orphan {
        status: BackupStatus::Queued
    })
    .await?;
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(world.latest().await?.status, BackupStatus::Stopped);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn each_role_can_do_its_part_and_other_teams_see_nothing(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    let (stranger, _) = support::owner().await?;
    let attempts = async |user: &User| -> Vec<u16> {
        world.app.travel(1.minute());
        let path = format!("/backups/{}", backup.public_id);
        let confirmed = |request: laravel::testing::TestRequest| request.acting_as(user).with_session(confirmed());
        vec![
            confirmed(world.app.post(format!("/sites/{}/backups", world.site.public_id)))
                .json(json!({ "storage": world.connection.public_id }))
                .await
                .status()
                .as_u16(),
            confirmed(world.app.delete(format!("{path}/run")))
                .await
                .status()
                .as_u16(),
            confirmed(world.app.post(format!("{path}/download")))
                .await
                .status()
                .as_u16(),
            confirmed(world.app.delete(&path))
                .json(json!({}))
                .await
                .status()
                .as_u16(),
        ]
    };
    assert_eq!(attempts(&stranger).await, [404; 4]);
    world
        .app
        .get("/backups?view=history")
        .acting_as(&stranger)
        .await
        .assert_inertia()
        .has_count("backups", 0);

    let member = async |role| User::factory().recycle(&world.team).with_role(role).create().await;
    let viewer = member(TeamRole::Viewer).await?;
    assert_eq!(attempts(&viewer).await, [403; 4]);
    world
        .app
        .get("/backups?view=history")
        .acting_as(&viewer)
        .await
        .assert_inertia()
        .has_count("backups", 1)
        .equals("can_stop", false)
        .equals("can_manage", false)
        .equals("can_download_key", false);
    assert_eq!(attempts(&member(TeamRole::Deployer).await?).await, [302, 302, 403, 403]);

    let foreign =
        support::s3::connection(&Team::find_or_fail(stranger.current_team_id).await?, &world.s3.endpoint).await?;
    world
        .app
        .post(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .json(json!({ "storage": foreign.public_id }))
        .await
        .assert_status(422)
        .assert_invalid(&["storage"]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_site_in_mariadb_gets_the_same_backups_and_postgresql_is_never_asked(
    app: Application,
) -> laravel::Result<()> {
    use app::actions::{backup_plans, database_people, restores};
    use app::models::{BackupEvery, LoginAccess};
    let world = Box::pin(World::ready(app)).await?;
    in_program(&world, "mariadb", "12.3").await?;

    // An agent that knows MySQL has no word for MariaDB. Nothing is sent to it.
    let backup = world.request().await?;
    assert_eq!(backup.database_kind, "mariadb");
    let runner = server("0.16.0");
    assert!(!world.start_on(&runner, &backup).await?);
    assert!(!runner.keys().iter().any(|key| key == "job.start"));
    let error = world.latest().await?.error.unwrap();
    assert!(error.contains("need sokmo-agent 0.17.0"), "{error}");

    let backup = world.request().await?;
    let runner = server("0.17.0");
    runner.on_key("job.start", job(&backup, "running", 0, "null"));
    assert!(world.start_on(&runner, &backup).await?);
    assert!(matches!(
        sent_request(&runner).work,
        JobWork::BackUp { database, .. } if database.kind == DatabaseKind::Mariadb
    ));
    let file = work(&upload(&runner), &dump());
    let backup = Backup::find_or_fail(backup.id).await?;
    let end = program_job(&backup, "mariadb", file.len(), "12.3.2", "[]");
    let (done, _) = world.follow(&backup, end).await?;
    assert_eq!(done.status, BackupStatus::Succeeded, "{:?}", done.error);
    assert_eq!(done.database_release.as_deref(), Some("12.3.2"));
    let page = world
        .app
        .get(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .await;
    let shown = page.assert_inertia().prop("backups").cloned().expect("the backups");
    let row = &shown["rows"][0];
    assert_eq!(
        (&row["program"], &row["release"]),
        (&json!("mariadb"), &json!("12.3.2"))
    );
    assert!(row["restore_off"].as_str().unwrap().contains("MariaDB"), "{row}");

    // The schedule takes it along.
    let choice = backup_plans::Choice {
        every: BackupEvery::Daily,
        keep_days: 14,
        storage: Some(world.connection.public_id),
        new_sites: Some(true),
    };
    let sites = vec![world.site.public_id];
    Box::pin(backup_plans::configure(&world.owner, sites, &choice, "UTC", &|| Ok(()))).await?;
    world.app.travel(2.days());
    backup_plans::start_due().await?;
    let next = world.latest().await?;
    assert_eq!(
        (next.trigger, next.database_kind.as_str()),
        (BackupTrigger::Schedule, "mariadb")
    );

    // Restores and logins for people come later, and no server is asked for them.
    let runner = support::FakeRemote::new().runner;
    let remote = remote(&runner);
    let site = Site::find_or_fail(world.site.id).await?;
    let restore = restores::request(&world.owner, &done).await.err();
    let login = Box::pin(database_people::add(
        &world.owner,
        &remote,
        &site,
        "Reports",
        LoginAccess::Read,
    ))
    .await
    .err();
    for (what, error) in [("restores", restore), ("logins for people", login)] {
        let error = format!("{:?}", error.expect("a refusal"));
        let words = format!("Sokmo cannot make {what} for MariaDB yet.");
        assert!(error.contains(&words), "{error}");
    }
    assert!(!database_people::possible(&site));
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_site_in_mysql_gets_the_same_backups(app: Application) -> laravel::Result<()> {
    use app::actions::{backup_plans, database_people, restores};
    use app::models::{BackupEvery, BackupPlan};
    let world = Box::pin(World::ready(app)).await?;
    in_mysql(&world, "9.7").await?;

    // An agent from before MySQL would ask PostgreSQL. Nothing is sent to it.
    let backup = world.request().await?;
    assert_eq!(backup.database_kind, "mysql");
    let (old, started) = world.start(&backup).await?;
    assert!(!started && !old.keys().iter().any(|key| key == "job.start"));
    let error = world.latest().await?.error.unwrap();
    assert!(error.contains("need sokmo-agent 0.15.0"), "{error}");

    let backup = world.request().await?;
    let runner = server("0.15.0");
    runner.on_key("job.start", job(&backup, "running", 0, "null"));
    assert!(world.start_on(&runner, &backup).await?);
    let request = sent_request(&runner);
    assert!(matches!(
        &request.work,
        JobWork::BackUp { database, .. } if database.kind == DatabaseKind::Mysql
    ));
    let file = work(&upload(&runner), &dump());
    let backup = Backup::find_or_fail(backup.id).await?;
    let (done, _) = world
        .follow(&backup, mysql_job(&backup, file.len(), "9.7.4", r#"["searches"]"#))
        .await?;
    assert_eq!(done.status, BackupStatus::Succeeded, "{:?}", done.error);
    assert_eq!(done.database_release.as_deref(), Some("9.7.4"));
    assert_eq!(done.postgres_version, None);
    assert!(done.object_key.as_deref().unwrap().ends_with(".sql.gz.age"));
    assert!(done.file_name().ends_with(".sql.gz.age"));

    let page = world
        .app
        .get(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .await;
    page.assert_ok();
    let shown = page.assert_inertia().prop("backups").cloned().expect("the backups");
    let row = &shown["rows"][0];
    assert_eq!((&row["program"], &row["release"]), (&json!("mysql"), &json!("9.7.4")));
    assert_eq!(row["unsteady"], json!(["searches"]));
    assert!(row["restore_off"].as_str().unwrap().contains("restore it by hand"));
    assert!(shown["tests"]["refused"].is_null());
    let team = world.app.get("/backups").acting_as(&world.owner).await;
    assert!(
        json!(team.assert_inertia().page().props)
            .to_string()
            .contains(&world.site.public_id.to_string())
    );

    // The file is there to take. Restoring it here comes later, and so do logins for people.
    world
        .app
        .post(format!("/backups/{}/download", done.public_id))
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_ok();
    let refused = format!("{:?}", restores::request(&world.owner, &done).await.err().unwrap());
    assert!(
        refused.contains("Sokmo cannot make restores for MySQL yet."),
        "{refused}"
    );
    assert!(!database_people::possible(&Site::find_or_fail(world.site.id).await?));

    // The schedule and the plan of new sites take it along.
    let choice = backup_plans::Choice {
        every: BackupEvery::Daily,
        keep_days: 14,
        storage: Some(world.connection.public_id),
        new_sites: Some(true),
    };
    Box::pin(backup_plans::configure(
        &world.owner,
        vec![world.site.public_id],
        &choice,
        "UTC",
        &|| Ok(()),
    ))
    .await?;
    world.app.travel(2.days());
    backup_plans::start_due().await?;
    let next = world.latest().await?;
    assert_eq!(
        (next.trigger, next.database_kind.as_str()),
        (BackupTrigger::Schedule, "mysql")
    );
    let mut new = support::backups::site(&world.team).await?;
    update!(new { database_kind: "mysql" }).await?;
    backup_plans::start_due().await?;
    assert!(
        BackupPlan::query()
            .filter(BackupPlan::site_id.eq(new.id))
            .exists()
            .await?
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn what_a_server_says_about_mysql_is_read_with_care(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    in_mysql(&world, "9.7").await?;
    let backup = world.request().await?;
    let runner = server("0.15.0");
    runner.on_key("job.start", job(&backup, "running", 0, "null"));
    world.start_on(&runner, &backup).await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    let names: Vec<_> = (0..90).map(|n| format!("t{n}\u{1b}[31m")).collect();
    let answer = |state: &str, release: &str, problem: &str| {
        let id = backup.job_id.unwrap();
        FakeResponse::ok().stdout(
            json!({
                "answer": "job", "id": id, "kind": "back_up", "state": state, "step": "dumping", "started_at": 1,
                "updated_at": 9, "finished_at": null, "bytes": 5, "database": "mysql", "release": release,
                "unsteady": names, "problem": (!problem.is_empty()).then_some(problem),
            })
            .to_string(),
        )
    };
    let (running, _) = world.follow(&backup, answer("running", "9.7.4; <script>", "")).await?;
    assert_eq!(running.database_release, None);
    assert_eq!(running.unsteady_tables.0.len(), 20);
    assert!(!running.unsteady_tables.0.concat().contains('\u{1b}'));

    let (failed, _) = world.follow(&backup, answer("failed", "9.7.4", "dump_failed")).await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("mysqldump stopped with an error. Check that MySQL is running.")
    );
    assert_eq!(
        app::models::BackupPart::reached(&failed),
        Some(app::models::BackupPart::Database)
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_cannot_go_on_does_not_hold_up_the_next(app: Application) -> laravel::Result<()> {
    let mut world = World::ready(app).await?;
    let broken = world.request().await?;
    world.site = site(&world.team).await?;
    let next = world.request().await?;
    assert_ne!(broken.id, next.id);
    refuses_changes("backups", "id", broken.id).await?;

    // Both waited for more than a day.
    world.app.travel(25.hours());
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(Backup::find_or_fail(broken.id).await?.status, BackupStatus::Queued);
    assert_eq!(Backup::find_or_fail(next.id).await?.status, BackupStatus::Failed);
    Ok(())
}
