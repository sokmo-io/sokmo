//! Backups: from the click, over a server that has only signed URLs, to a file the owner can open.

mod support;

use std::io::{Read, Write};
use std::time::Duration;

use app::actions::backups;
use app::jobs::{FollowBackup, StartBackup};
use app::models::{
    AuditLog, Backup, BackupKey, BackupStatus, Deployment, DeploymentStatus, Release, Server, SetupStatus, Site,
    SiteDatabase, StorageConnection, Team, TeamRole, Trigger, User,
};
use app::services::public_http::Resolver;
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use sokmo_engine::job::{JobRequest, JobWork, Upload};
use sokmo_engine::{FakeResponse, FakeRunner};
use support::FakeRemote;
use support::s3::{ACCESS_KEY, FakeS3, Mode, SECRET_KEY, local_storage, send};

const MIB: usize = 1024 * 1024;

struct World {
    app: Application,
    s3: FakeS3,
    queue: QueueFake,
    owner: User,
    team: Team,
    site: Site,
    connection: StorageConnection,
}

impl World {
    async fn new(app: Application) -> laravel::Result<Self> {
        let queue = queue::fake();
        let s3 = FakeS3::start();
        let (owner, team) = support::owner().await?;
        let site = site(&team).await?;
        let connection = support::s3::connection(&team, &s3.endpoint).await?;
        Ok(Self {
            app,
            s3,
            queue,
            owner,
            team,
            site,
            connection,
        })
    }

    /// A world where the owner has the key.
    async fn ready(app: Application) -> laravel::Result<Self> {
        let world = Self::new(app).await?;
        world.save_key().await?;
        Ok(world)
    }

    async fn save_key(&self) -> laravel::Result<String> {
        let response = self
            .app
            .post("/backups/key")
            .acting_as(&self.owner)
            .with_session(confirmed())
            .json(json!({}))
            .await;
        response.assert_ok().assert_header("cache-control", "no-store");
        let body = response.json();
        assert_eq!(body["name"], "sokmo-backup-key.txt");
        Ok(body["content"].as_str().unwrap().to_owned())
    }

    async fn request(&self) -> laravel::Result<Backup> {
        self.app
            .post(format!("/sites/{}/backups", self.site.public_id))
            .acting_as(&self.owner)
            .json(json!({ "storage": self.connection.public_id }))
            .await
            .assert_redirect();
        self.app.travel(1.minute());
        self.latest().await
    }

    async fn latest(&self) -> laravel::Result<Backup> {
        Backup::query().order_by(Backup::id.desc()).first_or_fail().await
    }

    /// Lets the panel start the backup on a server that takes every job.
    async fn start(&self, backup: &Backup) -> laravel::Result<(FakeRunner, bool)> {
        let runner = server("0.12.0");
        runner.on_key("job.start", job(backup, "running", 0, "null"));
        let started = self.start_on(&runner, backup).await?;
        Ok((runner, started))
    }

    async fn start_on(&self, runner: &FakeRunner, backup: &Backup) -> laravel::Result<bool> {
        let remote = remote(runner);
        backups::start(&remote, &Resolver::default(), backup.id).await
    }

    async fn follow(&self, backup: &Backup, answer: FakeResponse) -> laravel::Result<(Backup, bool)> {
        let runner = FakeRunner::new();
        runner.on_key("job.status", answer);
        let running = backups::follow(&remote(&runner), &Resolver::default(), backup.id).await?;
        Ok((Backup::find_or_fail(backup.id).await?, running))
    }

    /// A backup whose server has sent every part.
    async fn sent(&self) -> laravel::Result<(Backup, Vec<u8>)> {
        let backup = self.request().await?;
        let (runner, _) = self.start(&backup).await?;
        let file = work(&upload(&runner), &dump());
        Ok((Backup::find_or_fail(backup.id).await?, file))
    }

    async fn finished(&self) -> laravel::Result<(Backup, Vec<u8>)> {
        let (backup, file) = self.sent().await?;
        let (backup, _) = self
            .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
            .await?;
        assert_eq!(backup.status, BackupStatus::Succeeded, "{:?}", backup.error);
        Ok((backup, file))
    }
}

/// The session of someone who just confirmed who they are.
fn confirmed() -> serde_json::Value {
    json!({ "security.confirmed_at": laravel::now().timestamp().as_second() })
}

async fn site(team: &Team) -> laravel::Result<Site> {
    let mut site = Site::factory().recycle(team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "the fake never reads it"
    })
    .await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let name = site.database_name();
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    Ok(site)
}

/// Remote's test double needs a key it can read; the fake never uses it.
fn remote(runner: &FakeRunner) -> FakeRemote {
    let mut remote = FakeRemote::new();
    remote.runner = runner.clone();
    remote
}

fn server(version: &str) -> FakeRunner {
    let runner = FakeRunner::new();
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
    );
    runner.on_key(
        "site.database.status",
        FakeResponse::ok().stdout(r#"{"version":18,"bytes":2048,"connections":1,"tables":2,"largest":[]}"#),
    );
    runner
}

fn job(backup: &Backup, state: &str, bytes: usize, problem: &str) -> FakeResponse {
    let id = backup.job_id.unwrap_or_else(laravel::str::uuid7);
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"{id}","kind":"back_up","state":"{state}","step":"dumping","started_at":1,"updated_at":9,"finished_at":null,"bytes":{bytes},"postgres":18,"problem":{problem}}}"#
    ))
}

fn unknown() -> FakeResponse {
    FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#)
}

fn sent_request(runner: &FakeRunner) -> JobRequest {
    let history = runner.history();
    let start = history.iter().find(|command| command.key == "job.start").unwrap();
    serde_json::from_slice(start.stdin.as_deref().unwrap()).unwrap()
}

fn upload(runner: &FakeRunner) -> Upload {
    match sent_request(runner).work {
        JobWork::BackUp { upload, .. } => upload,
        _ => panic!("not a backup"),
    }
}

/// Three parts, so the list of parts has two pages.
fn dump() -> Vec<u8> {
    (0..33 * MIB).map(|n| (n % 251) as u8).collect()
}

/// What the agent does, with nothing but the request: encrypt, cut into parts, send.
fn work(upload: &Upload, dump: &[u8]) -> Vec<u8> {
    #[expect(deprecated)]
    let recipient: age::x25519::Recipient = upload.recipient.parse().unwrap();
    let mut file = Vec::new();
    let mut writer = age::Encryptor::with_recipients(std::iter::once(&recipient as _))
        .unwrap()
        .wrap_output(&mut file)
        .unwrap();
    writer.write_all(dump).unwrap();
    writer.finish().unwrap();
    for (part, number) in file.chunks(upload.part_mib as usize * MIB).zip(1..) {
        assert_eq!(send("PUT", &upload.part_url(number).unwrap(), part).0, 200);
    }
    file
}

fn open(key: &str, file: &[u8]) -> Vec<u8> {
    let identity = age::IdentityFile::from_buffer(key.as_bytes()).unwrap();
    let identities = identity.into_identities().unwrap();
    let mut data = Vec::new();
    age::Decryptor::new(file)
        .unwrap()
        .decrypt(identities.iter().map(|identity| identity.as_ref() as _))
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    data
}

async fn diary() -> laravel::Result<Vec<String>> {
    let entries = AuditLog::query().order_by(AuditLog::id).get().await?;
    let text = json!(entries).to_string();
    for secret in [ACCESS_KEY, SECRET_KEY, "AGE-SECRET-KEY", "X-Amz"] {
        assert!(!text.contains(secret), "a secret reached the Diary");
    }
    Ok(entries
        .into_iter()
        .map(|entry| format!("{} {}", entry.action, entry.result))
        .collect())
}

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
    for page in ["/backups", site_page.as_str()] {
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

#[laravel::test(app = local_storage)]
async fn a_deploy_stops_a_running_backup(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, file) = world.sent().await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", job(&backup, "stopped", 5, "null"));
    backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    assert_eq!(runner.keys(), ["job.stop"]);
    let stopped = world.latest().await?;
    assert_eq!(stopped.status, BackupStatus::Stopped);
    assert!(stopped.error.unwrap().contains("deploy"));
    assert!(world.s3.is_empty());
    let (late, _) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(late.status, BackupStatus::Stopped);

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
        .get("/backups")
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
        .get("/backups")
        .acting_as(&stranger)
        .await
        .assert_inertia()
        .has_count("backups", 0);

    let member = async |role| User::factory().recycle(&world.team).with_role(role).create().await;
    let viewer = member(TeamRole::Viewer).await?;
    assert_eq!(attempts(&viewer).await, [403; 4]);
    world
        .app
        .get("/backups")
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
