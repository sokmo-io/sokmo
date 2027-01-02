//! Restores: a backup becomes a second database, a person switches, and one press goes back.

use crate::support;

use std::sync::Mutex;

use crate::support::backups::*;
use crate::support::s3::{Mode, local_storage, send};
use age::secrecy::ExposeSecret;
use app::actions::deployments::{self, Actor, SiteBusy};
use app::actions::{kept_databases, restores};
use app::jobs::{MoveRestore, RemoveSite};
use app::models::{
    AuditLog, Backup, BackupKey, BackupRestore, BackupStatus, Deployment, DeploymentStatus, LineTone, Release,
    RestoreStatus, Server, ServerTuning, ServerTuningSite, Site, StepStatus, TeamRole, Trigger, TunedState,
    TuningDirection, User,
};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::restore::{Download, is_copy_name};
use sokmo_engine::{FakeResponse, FakeRunner};

const AGENT: &str = "0.15.0";
/// The first one that says which job made a copy, and compares the copies before a removal.
const COMPARES: &str = "0.17.0";

/// What the server says about the job of a restore.
pub fn answer(state: &str, step: &str, more: &str) -> FakeResponse {
    let finished = if state == "running" { "null" } else { "9" };
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"JOB","kind":"restore_database","state":"{state}","step":"{step}","started_at":1,"updated_at":9,"finished_at":{finished},"bytes":4096,"postgres":18{more}}}"#
    ))
}

const RESTORED: &str = r#","problem":null,"restored":{"tables":12,"rows":3400,"bytes":9000000}"#;

pub struct Restores {
    pub world: World,
    /// The number of the job that the server was sent last.
    job: Mutex<String>,
    backup: Backup,
    file: Vec<u8>,
}

impl Restores {
    pub async fn new(app: Application) -> laravel::Result<Self> {
        let world = Box::pin(World::ready(app)).await?;
        let (backup, file) = Box::pin(world.finished()).await?;
        Ok(Self {
            world,
            job: Mutex::default(),
            backup,
            file,
        })
    }

    async fn ask(&self, user: &User) -> laravel::testing::TestResponse {
        self.world.app.travel(1.minute());
        let request = self
            .world
            .app
            .post(format!("/backups/{}/restore", self.backup.public_id))
            .acting_as(user)
            .json(json!({}));
        Box::pin(request.into_future()).await
    }

    pub async fn requested(&self) -> laravel::Result<BackupRestore> {
        self.ask(&self.world.owner).await.assert_redirect();
        self.latest().await
    }

    pub async fn latest(&self) -> laravel::Result<BackupRestore> {
        BackupRestore::query()
            .order_by(BackupRestore::id.desc())
            .first_or_fail()
            .await
    }

    pub async fn advance(&self, runner: &FakeRunner) -> laravel::Result<(BackupRestore, bool)> {
        let restore = self.latest().await?;
        remote(runner).install(&self.world.app);
        let more = Box::pin(restores::advance(&remote(runner), &Resolver::default(), restore.id)).await?;
        if let Some(job) = sent_job(runner) {
            *self.job.lock().unwrap() = job;
        }
        Ok((self.latest().await?, more))
    }

    /// Sends the current step to a server that takes it.
    pub async fn sent(&self) -> laravel::Result<JobRequest> {
        Box::pin(self.sent_to(AGENT)).await
    }

    async fn sent_to(&self, agent: &str) -> laravel::Result<JobRequest> {
        let runner = server(agent);
        runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
        runner.on_key("job.start", answer("running", "preparing", r#","problem":null"#));
        let (restore, more) = Box::pin(self.advance(&runner)).await?;
        assert!(more && restore.job_id.is_some(), "{:?}", restore.error);
        Ok(sent_request(&runner))
    }

    async fn told(&self, answer: FakeResponse) -> laravel::Result<(BackupRestore, bool)> {
        let runner = FakeRunner::new();
        let job = self.job.lock().unwrap().clone();
        knows_only(&runner, &job, answer);
        Box::pin(self.advance(&runner)).await
    }

    pub async fn ready(&self) -> laravel::Result<BackupRestore> {
        Box::pin(self.ready_on(AGENT)).await
    }

    pub async fn ready_on(&self, agent: &str) -> laravel::Result<BackupRestore> {
        Box::pin(self.requested()).await?;
        Box::pin(self.sent_to(agent)).await?;
        let (restore, _) = self.told(answer("succeeded", "counting_rows", RESTORED)).await?;
        assert_eq!(restore.status, RestoreStatus::Ready);
        Ok(restore)
    }

    async fn live(&self) -> laravel::Result<BackupRestore> {
        let restore = Box::pin(self.ready()).await?;
        self.switch(&restore).await.assert_redirect();
        let restore = self.switched().await?;
        assert_eq!(restore.status, RestoreStatus::Live);
        Ok(restore)
    }

    pub async fn switch(&self, restore: &BackupRestore) -> laravel::testing::TestResponse {
        let request = self
            .world
            .app
            .post(format!("/restores/{}/switch", restore.public_id))
            .acting_as(&self.world.owner)
            .with_session(confirmed());
        Box::pin(request.into_future()).await
    }

    pub async fn delete(&self, restore: &BackupRestore, what: &str) -> laravel::testing::TestResponse {
        self.delete_with(&format!("/restores/{}{what}", restore.public_id), json!({}))
            .await
    }

    /// Removes the copy with this name, as a page asks for it.
    pub async fn remove(&self, restore: &BackupRestore, database: &str) -> laravel::testing::TestResponse {
        self.delete_with(
            &format!("/restores/{}", restore.public_id),
            json!({ "database": database }),
        )
        .await
    }

    pub async fn delete_with(&self, path: &str, body: serde_json::Value) -> laravel::testing::TestResponse {
        // Only so many a minute.
        self.world.app.travel(1.minute());
        let request = self
            .world
            .app
            .delete(path)
            .acting_as(&self.world.owner)
            .with_session(confirmed())
            .json(body);
        Box::pin(request.into_future()).await
    }

    async fn remove_site(&self, drop_database: bool) -> laravel::testing::TestResponse {
        let site = &self.world.site;
        let body = json!({ "confirmation": site.name, "drop_database": drop_database, "forget": false });
        self.delete_with(&format!("/sites/{}", site.public_id), body).await
    }

    /// Runs the removal of the site that is on its way. Returns the site when it is still there.
    pub async fn removal_job(&self, runner: &FakeRunner) -> laravel::Result<Option<Site>> {
        // For a test that says nothing else about it.
        runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
        remote(runner).install(&self.world.app);
        let site = Site::find_or_fail(self.world.site.id).await?;
        // As a worker reads it from the queue.
        let pushed = self.world.queue.pushed::<RemoveSite>().pop();
        let instead = pushed.and_then(|job| serde_json::to_value(&job.instead).ok());
        let job = RemoveSite {
            site_id: site.id,
            removal_id: site.removal_id.expect("a removal is on its way"),
            instead: serde_json::from_value(instead.unwrap_or_default())?,
        };
        Box::pin(self.world.app.job(job).into_future()).await.assert_succeeded();
        Site::query().find(site.id).await
    }

    /// Sends the switch or the way back that a person asked for, and it works.
    async fn switched(&self) -> laravel::Result<BackupRestore> {
        Box::pin(self.sent()).await?;
        let done = answer("succeeded", "switching_database", r#","problem":null"#);
        Ok(self.told(done).await?.0)
    }
}

fn download(request: &JobRequest) -> (&Download, &str) {
    match &request.work {
        JobWork::RestoreDatabase {
            download,
            keep_as: Some(name),
            ..
        } => (download, name),
        _ => panic!("not a restore for the panel"),
    }
}

#[laravel::test(app = local_storage)]
async fn a_running_restore_keeps_no_worker_between_two_looks(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore_id = Box::pin(it.requested()).await?.id;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    let job = it.job.lock().unwrap().clone();
    knows_only(&runner, &job, answer("running", "preparing", r#","problem":null"#));
    remote(&runner).install(&it.world.app);
    let look = |number| {
        it.world
            .app
            .job(MoveRestore { restore_id })
            .attempt(number)
            .into_future()
    };
    for number in [1, 18] {
        look(number).await.assert_released_after(2.seconds());
    }
    // The next minute goes on.
    look(19).await.assert_succeeded();
    assert_eq!(it.latest().await?.job_id.map(|id| id.to_string()), Some(job));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_new_upload_replans_its_parts_and_restores_as_one_file(app: Application) -> laravel::Result<()> {
    let world = Box::pin(World::ready(app)).await?;
    let mut backup = world.request().await?;
    // An earlier worker opened the upload and stopped before it sent the job.
    super::backup_parts::measure(&world, 1);
    assert!(world.start(&backup).await?.1);
    backup = world.latest().await?;
    let first = backup.upload_id.clone();
    assert_eq!(backup.part_mib, Some(16));
    update!(backup {
        status: BackupStatus::Queued,
        job_id: None::<laravel::str::Uuid>,
        started_at: None::<laravel::time::Timestamp>,
        claimed_at: None::<laravel::time::Timestamp>,
    })
    .await?;

    super::backup_parts::measure(&world, 10);
    let (runner, started) = world.start(&backup).await?;
    assert!(started);
    let upload = upload(&runner);
    assert_eq!(upload.part_mib, 32);
    let file = work(&upload, &dump());
    let running = world.latest().await?;
    assert_ne!(running.upload_id, first);
    assert_eq!(running.part_mib, Some(32));
    let (backup, _) = world
        .follow(&running, job(&running, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(backup.status, BackupStatus::Succeeded);

    let it = Restores {
        world,
        job: Mutex::default(),
        backup,
        file,
    };
    Box::pin(it.requested()).await?;
    let request = Box::pin(it.sent()).await?;
    let (from, _) = download(&request);
    assert_eq!(from.bytes, it.file.len() as u64);
    assert_eq!(send("GET", &from.url, b""), (200, it.file));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_makes_a_second_database_and_a_person_switches(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    assert_eq!(restore.status, RestoreStatus::Queued);
    it.world.queue.assert_pushed_times::<MoveRestore>(1);

    let request = Box::pin(it.sent()).await?;
    let (from, name) = download(&request);
    let database = it.world.site.database_name();
    assert!(is_copy_name(name, &database) && name != database);
    assert_eq!(from.bytes, it.file.len() as u64);
    // The server gets one link to read one file, and the key of that file only.
    assert_eq!(send("GET", &from.url, b""), (200, it.file.clone()));
    assert_ne!(send("DELETE", &from.url, b"").0, 204);
    let key = BackupKey::first_where(BackupKey::team_id.eq(it.world.team.id))
        .await?
        .unwrap();
    assert!(!serde_json::to_string(&request)?.contains(&**key.private_key));

    let (running, more) = Box::pin(it.told(answer("running", "restoring_data", r#","problem":null"#))).await?;
    assert!(more && running.status == RestoreStatus::Restoring && running.bytes == Some(4096));
    // The same answer again is not a second line.
    let (running, _) = Box::pin(it.told(answer("running", "restoring_data", r#","problem":null"#))).await?;
    assert_eq!(running.log.0.len(), 1);

    let (ready, more) = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert!(!more && ready.status == RestoreStatus::Ready);
    assert_eq!(
        (ready.tables, ready.rows, ready.live_tables),
        (Some(12), Some(3400), Some(2))
    );
    let last = ready.log.0.last().unwrap();
    assert!(last.tone == LineTone::Good && last.text.contains(": 12 tables and 3,400 rows."));
    assert!(Backup::find_or_fail(it.backup.id).await?.restore_tested_at.is_some());

    // Nothing was switched: a person asks for that.
    assert_eq!(it.latest().await?.status, RestoreStatus::Ready);
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let kept = it.latest().await?.kept_name.unwrap();
    assert!(is_copy_name(&kept, &database));
    let request = Box::pin(it.sent()).await?;
    assert!(matches!(&request.work, JobWork::SwitchDatabase { copy, keep_as, .. }
        if *copy == ready.restored_name && *keep_as == kept));
    let done = || answer("succeeded", "switching_database", r#","problem":null"#);
    let (live, _) = Box::pin(it.told(done())).await?;
    assert!(live.status == RestoreStatus::Live && live.switched_at.is_some());

    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    let request = Box::pin(it.sent()).await?;
    assert!(matches!(&request.work, JobWork::SwitchDatabase { copy, keep_as, .. }
        if *copy == kept && *keep_as == ready.restored_name));
    let (back, _) = Box::pin(it.told(done())).await?;
    assert_eq!((back.status, &back.kept_name), (RestoreStatus::Ready, &None));

    Box::pin(it.remove(&back, &ready.restored_name)).await.assert_redirect();
    let request = Box::pin(it.sent()).await?;
    assert!(matches!(&request.work, JobWork::RemoveCopy { copy, .. } if *copy == ready.restored_name));
    let (gone, _) = Box::pin(it.told(answer("succeeded", "removing_database", r#","problem":null"#))).await?;
    assert!(gone.status == RestoreStatus::Removed && gone.finished_at.is_some());
    let entries = diary().await?;
    assert_eq!(
        entries[entries.len() - 7..],
        [
            "restore.start succeeded",
            "restore.finish succeeded",
            "restore.switch succeeded",
            "restore.switched succeeded",
            "restore.back succeeded",
            "restore.returned succeeded",
            "restore.remove succeeded",
        ]
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_old_page_removes_only_what_it_showed(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let restored = ready.copy().to_owned();
    // Somebody else switches while the page still offers to remove the restored copy.
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let live = Box::pin(it.switched()).await?;
    let own = live.copy().to_owned();
    let refused = async |name: &str, stays: RestoreStatus| -> laravel::Result<()> {
        Box::pin(it.remove(&live, name))
            .await
            .assert_status(422)
            .assert_invalid(&["restore"]);
        let runner = server(AGENT);
        let (restore, more) = Box::pin(it.advance(&runner)).await?;
        assert!(!more && restore.status == stays && runner.history().is_empty());
        Ok(())
    };
    refused(&restored, RestoreStatus::Live).await?;
    Box::pin(it.delete(&live, ""))
        .await
        .assert_status(422)
        .assert_invalid(&["database"]);
    assert_eq!(it.latest().await?.status, RestoreStatus::Live);

    // The other way round, after going back.
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    Box::pin(it.switched()).await?;
    refused(&own, RestoreStatus::Ready).await?;
    Box::pin(it.remove(&live, &restored)).await.assert_redirect();
    assert_eq!(it.latest().await?.status, RestoreStatus::Removing);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_site_takes_no_second_database_along_that_nobody_saw(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let path = format!("/sites/{}", it.world.site.public_id);
    let delete = async |copy: Option<&str>| {
        let mut body = json!({ "confirmation": it.world.site.name, "drop_database": true, "forget": false });
        if let Some(copy) = copy {
            body["database_copy"] = copy.into();
        }
        Box::pin(it.delete_with(&path, body)).await
    };
    let stays = async || Site::find_or_fail(it.world.site.id).await.map(|site| !site.removing());
    let ready = Box::pin(it.ready()).await?;
    delete(None).await.assert_status(422).assert_invalid(&["drop_database"]);
    assert!(stays().await?);

    Box::pin(it.switch(&ready)).await.assert_redirect();
    let live = Box::pin(it.switched()).await?;
    let kept = live.kept_name.clone().unwrap();
    for seen in [None, Some(ready.restored_name.as_str())] {
        delete(seen).await.assert_status(422).assert_invalid(&["drop_database"]);
        assert!(stays().await?);
    }

    let page = it
        .world
        .app
        .get(format!("{path}/settings"))
        .acting_as(&it.world.owner)
        .await;
    page.assert_inertia()
        .equals("database_copy.name", &kept)
        .equals("database_copy.bytes", live.live_bytes);

    delete(Some(&kept)).await.assert_redirect();
    let site = Site::find_or_fail(it.world.site.id).await?;
    assert!(site.removing());
    let runner = server(COMPARES);
    runner.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":true,"copies":[]}"#));
    let gone = json!({ "databases": [live.database_name, kept] });
    runner.on_key("site.remove", FakeResponse::ok().stdout(gone.to_string()));
    remote(&runner).install(&it.world.app);
    let job = RemoveSite {
        site_id: site.id,
        removal_id: site.removal_id.unwrap(),
        instead: None,
    };
    Box::pin(it.world.app.job(job).into_future()).await.assert_succeeded();
    let entry = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!((&*entry.action, &*entry.result), ("site.delete", "succeeded"));
    assert_eq!(entry.meta.unwrap()["names"], json!([live.database_name, kept]));
    Ok(())
}

#[expect(deprecated)]
#[laravel::test(app = local_storage)]
async fn a_file_that_cannot_be_restored_never_reaches_the_server(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let object = it.world.s3.contents().objects.keys().next().unwrap().clone();
    let put = |file: Option<Vec<u8>>| {
        let mut contents = it.world.s3.contents();
        match file {
            Some(file) => contents.objects.insert(object.clone(), file),
            None => contents.objects.remove(&object),
        };
    };
    let refused = async |says: &str| -> laravel::Result<()> {
        Box::pin(it.requested()).await?;
        let runner = server(AGENT);
        let (restore, more) = Box::pin(it.advance(&runner)).await?;
        let error = restore.error.unwrap_or_default();
        assert!(!more && error.contains(says), "{says}: {error}");
        assert_eq!(restore.status, RestoreStatus::Failed);
        assert!(!runner.history().iter().any(|command| command.key == "job.start"));
        Ok(())
    };

    put(Some(it.file[..it.file.len() - 1].to_vec()));
    refused("damaged or cut off").await?;
    let mut damaged = it.file.clone();
    damaged[..10].fill(b'x');
    put(Some(damaged));
    refused("damaged or cut off").await?;
    put(None);
    refused("no longer in").await?;
    put(Some(it.file.clone()));

    it.world.s3.behave(Mode::Refuses("HEAD", 403, "AccessDenied"));
    refused("").await?;
    it.world.s3.behave(Mode::Works);

    let mut key = BackupKey::first_where(BackupKey::team_id.eq(it.world.team.id))
        .await?
        .unwrap();
    let other = age::x25519::Identity::generate().to_string();
    update!(key {
        private_key: other.expose_secret().to_owned()
    })
    .await?;
    refused("key").await?;

    update!(Backup::query().filter(Backup::id.eq(it.backup.id)) { postgres_version: Some(19) }).await?;
    refused("PostgreSQL").await
}

#[laravel::test(app = local_storage)]
async fn what_goes_wrong_on_the_server_is_told_in_a_sentence(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    for (problem, says) in [
        (r#""backup_damaged""#, "damaged or cut off"),
        (
            r#""disk_space","space":{"needed":5000000000,"free":1230000000}"#,
            "It needs about 5.0 GB free and has 1.3 GB.",
        ),
        (
            r#""missing_database_extensions","missing":["postgis"]"#,
            "Missing: postgis.",
        ),
        (r#""interrupted""#, "restart"),
    ] {
        Box::pin(it.requested()).await?;
        Box::pin(it.sent()).await?;
        let (restore, more) =
            Box::pin(it.told(answer("failed", "restoring_data", &format!(r#","problem":{problem}"#)))).await?;
        let error = restore.error.unwrap();
        assert!(!more && error.contains(says), "{error}");
        assert_eq!(restore.status, RestoreStatus::Failed);
        assert_eq!(restore.log.0.last().unwrap().tone, LineTone::Bad);
    }

    // A switch that fails leaves the choice as it was, and so does a way back.
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let failed = || answer("failed", "switching_database", r#","problem":"switch_failed""#);
    let (restore, _) = Box::pin(it.told(failed())).await?;
    assert_eq!((restore.status, &restore.kept_name), (RestoreStatus::Ready, &None));
    assert!(restore.error.is_some());

    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    Box::pin(it.told(answer("succeeded", "switching_database", r#","problem":null"#))).await?;
    Box::pin(it.delete(&ready, "/switch")).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let (restore, _) = Box::pin(it.told(failed())).await?;
    assert!(restore.status == RestoreStatus::Live && restore.kept_name.is_some());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_server_that_is_away_does_not_end_a_restore(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let silent = FakeResponse::exit(255);
    let (restore, more) = Box::pin(it.told(silent)).await?;
    assert!(more && restore.status == RestoreStatus::Restoring && restore.error.is_some());
    assert!(
        !it.page_is_unsure().await,
        "one lost look says nothing about the restore"
    );
    let (restore, _) = Box::pin(it.told(answer("running", "building_indexes", r#","problem":null"#))).await?;
    assert_eq!(restore.error, None);

    // It said how far the job was, so the job was there, also when the server knows nothing of it now.
    assert!(Box::pin(it.told(unknown())).await?.1);
    it.world.app.travel(4.minutes());
    let (restore, more) = Box::pin(it.told_names(&forgetful(), &[])).await?;
    assert!(!more && restore.status == RestoreStatus::Restoring);
    let error = restore.error.unwrap();
    assert!(error.contains("has lost its record of this job"), "{error}");
    it.world.app.travel(1.hour());
    let (restore, _) = Box::pin(it.told_names(&forgetful(), &[])).await?;
    assert_eq!(restore.status, RestoreStatus::Failed);
    let error = restore.error.unwrap();
    assert!(error.contains("did not get to its end"), "{error}");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_that_never_came_to_the_server_says_so(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    // A job that just left may still be on its way. Later it never came, once the names say so too.
    assert!(Box::pin(it.told(unknown())).await?.1);
    it.world.app.travel(4.minutes());
    let (restore, _) = Box::pin(it.told(unknown())).await?;
    assert_eq!(restore.status, RestoreStatus::Restoring);
    assert!(restore.error.unwrap().contains("does not know this job"));
    let (restore, more) = Box::pin(it.told_names(&forgetful(), &[])).await?;
    assert!(!more && restore.status == RestoreStatus::Failed);
    assert!(restore.error.unwrap().contains("never started"));

    // What the server told about an earlier job says nothing about the one of now.
    let ready = Box::pin(it.ready()).await?;
    it.world.app.travel(1.minute());
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(4.minutes());
    let (restore, _) = Box::pin(it.told_names(&forgetful(), &[&ready.restored_name])).await?;
    assert_eq!(restore.status, RestoreStatus::Ready);
    assert!(restore.error.unwrap().contains("never started"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_that_a_person_asked_for_is_followed_until_the_server_answers(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    it.world.app.travel(25.hours());
    let (restore, more) = Box::pin(it.told(FakeResponse::exit(255))).await?;
    assert!(more && restore.status == RestoreStatus::Restoring && restore.finished_at.is_none());
    Box::pin(it.ask(&it.world.owner)).await.assert_invalid(&["restore"]);

    let (restore, _) = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert!(restore.status == RestoreStatus::Ready && restore.tables == Some(12));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_stop_from_an_old_page_reaches_the_job_that_was_sent_since(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let seen = Box::pin(it.requested()).await?;
    assert_eq!((seen.status, seen.job_id), (RestoreStatus::Queued, None));
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("stopped", "restoring_data", r#","problem":null"#));
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &seen)).await?;
    assert_eq!(runner.keys(), ["job.stop"]);
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);
    Ok(())
}

/// The stop can reach the server before the job does, and the server then knows nothing to stop.
#[laravel::test(app = local_storage)]
async fn a_restore_on_its_way_to_the_server_is_not_called_stopped(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", unknown());
    remote(&runner).install(&it.world.app);
    let restore = it.latest().await?;
    Box::pin(it.delete(&restore, "/run")).await.assert_invalid(&["restore"]);
    assert_eq!(it.latest().await?.status, RestoreStatus::Restoring);

    // It never came, and there is no database of it.
    it.world.app.travel(4.minutes());
    let own = FakeResponse::ok().stdout(it.world.site.database_name());
    runner.on_key("site.database.names", own);
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_deploy_waits_until_the_databases_have_changed_places(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let release = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let deploy = async || {
        let site = Site::find_or_fail(it.world.site.id).await?;
        Box::pin(deployments::deploy(
            &site,
            &release,
            Trigger::Manual,
            Actor::User(&it.world.owner),
        ))
        .await
    };
    let refused = async || {
        let error = deploy().await.expect_err("a deploy during a switch");
        assert!(error.is::<SiteBusy>(), "{error}");
        assert!(error.to_string().contains("database"), "{error}");
    };
    Box::pin(it.switch(&ready)).await.assert_redirect();
    refused().await;
    let live = Box::pin(it.switched()).await?;
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    refused().await;
    let back = Box::pin(it.switched()).await?;
    assert_eq!(back.status, RestoreStatus::Ready);
    deploy().await?;
    Ok(())
}

/// A rollback runs no migrations, and a site that is broken cannot wait.
#[laravel::test(app = local_storage)]
async fn a_rollback_may_start_while_the_databases_change_places(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let older = Release::factory()
        .for_(Release::site, &it.world.site)
        .create()
        .kept_position(1)
        .await?;
    went_live(&it, &older, true).await?;
    let live = Release::factory()
        .for_(Release::site, &it.world.site)
        .create()
        .kept_position(0)
        .await?;
    went_live(&it, &live, true).await?;
    let rolls_back = async || {
        let site = Site::find_or_fail(it.world.site.id).await?;
        let mut rollback = Box::pin(deployments::rollback(&site, &older, Actor::User(&it.world.owner))).await?;
        update!(rollback {
            status: DeploymentStatus::Succeeded
        })
        .await
    };

    Box::pin(it.switch(&ready)).await.assert_redirect();
    let switching = BackupRestore::find_or_fail(ready.id).await?;
    assert_eq!(switching.status, RestoreStatus::Switching);
    rolls_back().await?;
    let live = Box::pin(it.switched()).await?;
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    let returning = BackupRestore::find_or_fail(ready.id).await?;
    assert_eq!(returning.status, RestoreStatus::Returning);
    rolls_back().await?;
    Ok(())
}

/// A deploy that ran its migrations, or a rollback, which runs none.
async fn went_live(it: &Restores, release: &Release, migrated: bool) -> laravel::Result<()> {
    ended_as(it, release, migrated, DeploymentStatus::Succeeded).await
}

async fn ended_as(it: &Restores, release: &Release, migrated: bool, status: DeploymentStatus) -> laravel::Result<()> {
    it.world.app.travel(1.minute());
    let deploy = create!(Deployment {
        team: &it.world.team,
        site: &it.world.site,
        release,
        status,
        trigger: Trigger::Manual,
        actor: "Mei Tan",
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let steps: &[&str] = if migrated {
        &["download", "migrate"]
    } else {
        &["switch"]
    };
    for (key, position) in steps.iter().zip(1i16..) {
        create!(deploy.steps() {
            position,
            key: *key,
            label: "A step",
            command: "",
            status: StepStatus::Ok,
        })
        .await?;
    }
    update!(Site::query().filter(Site::id.eq(it.world.site.id)) { current_release_id: Some(release.id) }).await?;
    it.world.app.travel(1.minute());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn after_going_back_the_page_asks_for_the_deploy_that_the_old_data_misses(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut releases = Vec::new();
    for _ in 0..5 {
        releases.push(Release::factory().for_(Release::site, &it.world.site).create().await?);
    }
    let asks = async || -> laravel::Result<bool> {
        let page = it.world.app.get(format!("/sites/{}/backups", it.world.site.public_id));
        let page = Box::pin(page.acting_as(&it.world.owner).into_future()).await;
        Ok(page.assert_ok().assert_inertia().page().props["backups"]["restore"]["deploy_again"] == json!(true))
    };
    let go_back = async || -> laravel::Result<()> {
        let live = it.latest().await?;
        Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
        assert_eq!(Box::pin(it.switched()).await?.status, RestoreStatus::Ready);
        Ok(())
    };
    let switch = async || -> laravel::Result<()> {
        let ready = it.latest().await?;
        Box::pin(it.switch(&ready)).await.assert_redirect();
        assert_eq!(Box::pin(it.switched()).await?.status, RestoreStatus::Live);
        Ok(())
    };

    // Without a deploy in between, the old data has every migration.
    went_live(&it, &releases[0], true).await?;
    Box::pin(it.ready()).await?;
    switch().await?;
    go_back().await?;
    assert!(!asks().await?);

    switch().await?;
    went_live(&it, &releases[1], true).await?;
    went_live(&it, &releases[2], true).await?;
    assert!(!asks().await?);
    go_back().await?;
    assert!(asks().await?);
    // Back and forth without a deploy changes nothing about it.
    switch().await?;
    go_back().await?;
    assert!(asks().await?);
    // Nor does a rollback to the release before, which also went live since the switch.
    went_live(&it, &releases[1], false).await?;
    assert!(asks().await?);
    // The one from before the switch needs nothing.
    went_live(&it, &releases[0], false).await?;
    assert!(!asks().await?);
    went_live(&it, &releases[2], false).await?;
    assert!(asks().await?);
    // A second time away, with a deploy of its own: the old data misses the first ones too.
    switch().await?;
    went_live(&it, &releases[3], true).await?;
    go_back().await?;
    assert!(asks().await?);
    went_live(&it, &releases[1], false).await?;
    assert!(asks().await?);
    went_live(&it, &releases[4], true).await?;
    assert!(!asks().await?);
    // That deploy gave it all, so only what comes after the next switch counts.
    switch().await?;
    went_live(&it, &releases[1], false).await?;
    go_back().await?;
    assert!(!asks().await?);
    Ok(())
}

/// The server had a problem after the switch, so the deploy failed and its release stayed.
#[laravel::test(app = local_storage)]
async fn a_failed_deploy_whose_release_is_live_counts_too(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let first = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let second = Release::factory().for_(Release::site, &it.world.site).create().await?;
    went_live(&it, &first, true).await?;
    Box::pin(it.live()).await?;
    let before = restores::deploys_since(&it.latest().await?).await?.len();
    ended_as(&it, &second, true, DeploymentStatus::Failed).await?;
    let live = it.latest().await?;
    assert_eq!(restores::deploys_since(&live).await?.len(), before + 1);
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    let ready = Box::pin(it.switched()).await?;
    assert!(restores::deploy_again(&ready).await?);

    // One that failed and left the old release live says nothing about it.
    update!(Site::query().filter(Site::id.eq(it.world.site.id)) { current_release_id: Some(first.id) }).await?;
    assert_eq!(restores::deploys_since(&ready).await?.len(), before);
    assert!(!restores::deploy_again(&ready).await?);
    Ok(())
}

/// Its migrations ran, and they are not those of the release that is live.
#[laravel::test(app = local_storage)]
async fn a_failed_deploy_of_another_release_gives_the_old_data_nothing(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let first = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let second = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let failed_while_second_stays = async || -> laravel::Result<()> {
        ended_as(&it, &first, true, DeploymentStatus::Failed).await?;
        update!(Site::query().filter(Site::id.eq(it.world.site.id)) { current_release_id: Some(second.id) }).await?;
        Ok(())
    };
    let go_back = async || -> laravel::Result<BackupRestore> {
        let live = it.latest().await?;
        Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
        Box::pin(it.switched()).await
    };
    went_live(&it, &first, true).await?;
    Box::pin(it.live()).await?;
    went_live(&it, &second, true).await?;
    let ready = go_back().await?;
    assert!(restores::deploy_again(&ready).await?);
    failed_while_second_stays().await?;
    assert!(restores::deploy_again(&ready).await?);

    // Nor does the next switch and the way back.
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.switched()).await?;
    let ready = go_back().await?;
    assert!(restores::deploy_again(&ready).await?);

    // One that failed after its release went live did run them.
    ended_as(&it, &second, true, DeploymentStatus::Failed).await?;
    assert!(!restores::deploy_again(&ready).await?);
    Ok(())
}

/// The copy was removed for its disk space. The site's own database still misses the migrations.
#[laravel::test(app = local_storage)]
async fn the_page_asks_for_that_deploy_also_without_the_copy(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let first = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let second = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let asks = async || -> laravel::Result<serde_json::Value> {
        let page = it.world.app.get(format!("/sites/{}/backups", it.world.site.public_id));
        let page = Box::pin(page.acting_as(&it.world.owner).into_future()).await;
        Ok(page.assert_ok().assert_inertia().page().props["backups"]["deploy_again"].clone())
    };
    let go_back_and_remove = async || -> laravel::Result<()> {
        let live = it.latest().await?;
        Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
        let ready = Box::pin(it.switched()).await?;
        Box::pin(it.remove(&ready, &ready.restored_name))
            .await
            .assert_redirect();
        assert_eq!(Box::pin(it.switched()).await?.status, RestoreStatus::Removed);
        Ok(())
    };
    went_live(&it, &first, true).await?;
    Box::pin(it.live()).await?;
    assert_eq!(asks().await?, json!(false));
    went_live(&it, &second, true).await?;
    go_back_and_remove().await?;
    assert_eq!(asks().await?, json!(true));

    // A new restore changes nothing about it, until the site uses that one.
    let ready = Box::pin(it.ready()).await?;
    assert_eq!(asks().await?, json!(true));
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let live = Box::pin(it.switched()).await?;
    assert_eq!(asks().await?, json!(false));
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    Box::pin(it.switched()).await?;
    assert_eq!(asks().await?, json!(true));
    went_live(&it, &second, true).await?;
    assert_eq!(asks().await?, json!(false));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_switch_counts_from_when_it_was_sent(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let sent = it.latest().await?.sent_at.unwrap();
    it.world.app.travel(5.hours());
    let done = answer("succeeded", "switching_database", r#","problem":null"#);
    let (live, _) = Box::pin(it.told(done)).await?;
    assert_eq!((live.status, live.switched_at), (RestoreStatus::Live, Some(sent)));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_server_does_one_thing_at_a_time(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let backup = Box::pin(it.world.request()).await?;
    Box::pin(it.world.start(&backup)).await?;
    Box::pin(it.requested()).await?;
    let (restore, more) = Box::pin(it.advance(&server(AGENT))).await?;
    assert!(!more && restore.status == RestoreStatus::Queued && restore.job_id.is_none());

    Box::pin(it.world.follow(&backup, job(&backup, "failed", 0, r#""dump_failed""#))).await?;
    Box::pin(it.sent()).await?;
    // And a backup waits for the restore.
    let next = Box::pin(it.world.request()).await?;
    let runner = server(AGENT);
    assert!(!Box::pin(it.world.start_on(&runner, &next)).await?);
    assert_eq!(Backup::find_or_fail(next.id).await?.status, BackupStatus::Queued);
    it.world
        .app
        .delete(format!("/backups/{}/run", next.public_id))
        .acting_as(&it.world.owner)
        .await
        .assert_redirect();

    // The file stays while the server reads it.
    it.world
        .app
        .delete(format!("/backups/{}", it.backup.public_id))
        .acting_as(&it.world.owner)
        .with_session(confirmed())
        .json(json!({}))
        .await
        .assert_invalid(&["backup"]);
    // One second database at a time.
    Box::pin(it.ask(&it.world.owner)).await.assert_invalid(&["restore"]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_switch_waits_for_nothing(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let release = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let deploy = create!(Deployment {
        team: &it.world.team,
        site: &it.world.site,
        release: &release,
        status: DeploymentStatus::Running,
        trigger: Trigger::Manual,
        actor: "Mei Tan",
    })
    .await?;
    Box::pin(it.switch(&ready)).await.assert_invalid(&["restore"]);
    update!(Deployment::query().filter(Deployment::id.eq(deploy.id)) {
        status: DeploymentStatus::Succeeded,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    assert_eq!(restores::deploys_since(&ready).await?.len(), 1);
    Box::pin(it.switch(&ready)).await.assert_redirect();

    // Nor while the environment changes, for example with a new password for the database.
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site {
        environment_pending_at: Some(laravel::now().timestamp())
    })
    .await?;
    let (restore, _) = Box::pin(it.advance(&server(AGENT))).await?;
    assert!(restore.status == RestoreStatus::Ready && restore.error.is_some());
    update!(site {
        environment_pending_at: None
    })
    .await?;
    // Nor while its app may have an address that did not work.
    let run = create!(ServerTuning {
        server_id: site.server_id,
        direction: TuningDirection::Use,
        actor: "Mei Tan",
    })
    .await?;
    let mut row = create!(ServerTuningSite {
        tuning_id: run.id,
        site_id: Some(site.id),
        name: &site.name,
        state: TunedState::Undoing,
    })
    .await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let (restore, _) = Box::pin(it.advance(&server(AGENT))).await?;
    assert!(restore.status == RestoreStatus::Ready && restore.error.is_some());
    update!(row {
        finished_at: laravel::now()
    })
    .await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();

    // A switch that finds something in the way does not come later as a surprise.
    let mut server_row = Server::find_or_fail(it.world.site.server_id).await?;
    update!(server_row { switching_agent: true }).await?;
    let (restore, _) = Box::pin(it.advance(&server(AGENT))).await?;
    assert!(restore.status == RestoreStatus::Ready && restore.error.is_some());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_server_that_waits_for_its_postgresql_is_not_called_unreachable(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    for (said, words) in [
        ("Connection timed out", "Sokmo cannot reach "),
        (
            "Error: PostgreSQL has not said yet whether the switch happened",
            "so Sokmo does not know yet which database the site uses.",
        ),
    ] {
        assert!(!it.page_is_unsure().await);
        let (waits, more) = Box::pin(it.told(FakeResponse::exit(1).stderr(said))).await?;
        assert!(more && waits.status == RestoreStatus::Switching);
        assert!(waits.error.as_ref().unwrap().contains(words), "{:?}", waits.error);
        // The page marks no database as the one in use until the server answers.
        assert!(it.page_is_unsure().await);
        let running = answer("running", "switching_database", r#","problem":null"#);
        assert_eq!(Box::pin(it.told(running)).await?.0.error, None);
    }
    let done = answer("succeeded", "switching_database", r#","problem":null"#);
    let (live, _) = Box::pin(it.told(done)).await?;
    assert_eq!((live.status, live.error), (RestoreStatus::Live, None));
    assert!(!it.page_is_unsure().await);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_answer_of_a_newer_agent_does_not_end_a_restore(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    for hours in [0, 30] {
        it.world.app.travel(hours.hours());
        let (waits, more) = Box::pin(it.told(from_the_future())).await?;
        assert!(more && waits.status == RestoreStatus::Restoring);
        let note = waits.error.unwrap();
        assert!(
            note.contains("is newer than this Sokmo") && note.contains("Update Sokmo"),
            "{note}"
        );
    }
    let (ready, _) = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!((ready.status, ready.error), (RestoreStatus::Ready, None));
    Ok(())
}

/// The server has a record of the job, and nobody can read it. systemd knows whether the job still works.
pub fn unreadable(unit: &str) -> FakeRunner {
    unreadable_on(AGENT, unit)
}

fn unreadable_on(agent: &str, unit: &str) -> FakeRunner {
    let runner = server(agent);
    let damaged = "Error: Damaged job status\n\nCaused by:\n    EOF while parsing a value at line 1 column 0";
    runner.on_key("job.status", FakeResponse::exit(1).stderr(damaged));
    runner.on_key("job.unit", FakeResponse::ok().stdout(unit));
    runner
}

/// A server that removed its record, as it does after seven days.
pub fn forgetful() -> FakeRunner {
    let runner = server(AGENT);
    runner.on_key("job.status", unknown());
    runner
}

impl Restores {
    /// Asks a server on which PostgreSQL has the site's database and these ones, which the last job named.
    async fn told_names(&self, runner: &FakeRunner, names: &[&str]) -> laravel::Result<(BackupRestore, bool)> {
        let site = &self.world.site;
        let own = FakeResponse::ok().stdout(format!("{}|", site.database_name()));
        let job = self.latest().await?.job_id.unwrap();
        let answer = names.iter().fold(own, |answer, name| {
            answer.stdout(format!("{name}|sokmo:{}:{job}", site.public_id))
        });
        runner.on_key("site.database.names", answer);
        Box::pin(self.advance(runner)).await
    }

    /// Whether the Backups tab says that nobody knows which database the site uses.
    async fn page_is_unsure(&self) -> bool {
        let path = format!("/sites/{}/backups", self.world.site.public_id);
        let page = self.world.app.get(path).acting_as(&self.world.owner);
        let page = Box::pin(page.into_future()).await;
        page.assert_ok().assert_inertia().page().props["backups"]["restore"]["unsure"] == json!(true)
    }
}

#[laravel::test(app = local_storage)]
async fn an_unreadable_record_does_not_hold_the_server(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    let (restore, more) = Box::pin(it.advance(&unreadable("active"))).await?;
    assert!(more && restore.status == RestoreStatus::Restoring);

    // The job ended, and nobody can say how. The second database may be there, so the page names it, and
    // the restore stays until that is known.
    let (restore, more) = Box::pin(it.advance(&unreadable("failed"))).await?;
    assert!(!more && restore.status == RestoreStatus::Restoring);
    let error = restore.error.unwrap();
    assert!(error.contains("does not know how it ended"), "{error}");
    assert!(error.contains(&restore.restored_name), "{error}");
    let backup = Box::pin(it.world.request()).await?;
    assert!(Box::pin(it.world.start(&backup)).await?.1);
    Box::pin(it.world.follow(&backup, job(&backup, "failed", 0, r#""dump_failed""#))).await?;

    // PostgreSQL answers again.
    let (ready, _) = Box::pin(it.told_names(&unreadable("failed"), &[&restore.restored_name])).await?;
    assert_eq!((ready.status, &ready.error), (RestoreStatus::Ready, &None));
    Box::pin(it.remove(&ready, &ready.restored_name))
        .await
        .assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    let (restore, _) = Box::pin(it.advance(&unreadable("inactive"))).await?;
    assert_eq!(restore.status, RestoreStatus::Ready);
    assert!(restore.error.unwrap().contains("whether the copy was removed"));
    Ok(())
}

/// The record can be gone early too, and a database server elsewhere never says the names.
#[laravel::test(app = local_storage)]
async fn a_switch_that_nobody_can_explain_keeps_both_names(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let kept = it.latest().await?.kept_name.unwrap();
    for passed in [10.minutes(), 2.hours()] {
        it.world.app.travel(passed);
        let (unsure, more) = Box::pin(it.advance(&forgetful())).await?;
        assert!(!more && unsure.status == RestoreStatus::Switching);
        assert_eq!(unsure.kept_name.as_ref(), Some(&kept));
        let error = unsure.error.unwrap();
        assert!(error.contains("Sokmo does not know"), "{error}");
        assert!(!error.contains("never started"), "{error}");
        // From the first moment on, and not only when the job is surely over.
        assert!(it.page_is_unsure().await);
    }
    // The server is free for other work.
    let backup = Box::pin(it.world.request()).await?;
    assert!(Box::pin(it.world.start(&backup)).await?.1);
    Box::pin(it.world.follow(&backup, job(&backup, "failed", 0, r#""dump_failed""#))).await?;

    // Whoever deletes the site sees both names that the other database can have.
    let path = format!("/sites/{}", it.world.site.public_id);
    let both = format!("{} or {kept}", ready.restored_name);
    let page = it.world.app.get(format!("{path}/settings"));
    let page = Box::pin(page.acting_as(&it.world.owner).into_future()).await;
    page.assert_inertia().equals("database_copy.name", &both);
    let delete = async |copy: &str| {
        let site = &it.world.site.name;
        let body = json!({ "confirmation": site, "drop_database": true, "forget": false, "database_copy": copy });
        Box::pin(it.delete_with(&path, body)).await
    };
    delete(&ready.restored_name)
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"]);
    delete(&both).await.assert_redirect();
    let runner = server(COMPARES);
    let gone = json!([ready.database_name, kept]);
    runner.on_key(
        "site.remove",
        FakeResponse::ok().stdout(json!({ "databases": gone }).to_string()),
    );
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    // The server knows which of the two it was.
    let entry = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(entry.meta.unwrap()["names"], gone);
    Ok(())
}

/// The databases stay on the server, so a new site must not get one of their names.
#[laravel::test(app = local_storage)]
async fn a_site_that_goes_leaves_both_names_of_an_unexplained_switch(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site { database: "local" }).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let kept = it.latest().await?.kept_name.unwrap();
    it.world.app.travel(2.hours());
    Box::pin(it.advance(&forgetful())).await?;
    Box::pin(it.remove_site(false)).await.assert_redirect();
    assert!(Box::pin(it.removal_job(&server(COMPARES))).await?.is_none());
    let mut names = kept_databases::names_on(site.server_id).await?;
    names.sort();
    assert_eq!(names, [site.database_name(), kept, ready.restored_name]);
    Ok(())
}

/// A person kept the databases, so what a restore may have left stays too, and its name stays taken.
#[laravel::test(app = local_storage)]
async fn a_site_that_goes_keeps_a_copy_that_nobody_can_explain(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site { database: "local" }).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let lost = || {
        let runner = unreadable_on(COMPARES, "failed");
        runner.on_key("db.copies", FakeResponse::exit(1));
        let damaged = "Error: Damaged job status\n\nCaused by:\n    EOF while parsing a value at line 1 column 0";
        runner.on_key("job.stop", FakeResponse::exit(1).stderr(damaged));
        runner
    };

    // PostgreSQL can still be at it, so the site waits, and nothing is removed behind its back.
    it.world.app.travel(10.minutes());
    Box::pin(it.advance(&lost())).await?;
    Box::pin(it.remove_site(false)).await.assert_redirect();
    let waits = Box::pin(it.removal_job(&lost()))
        .await?
        .expect("the site is still there");
    assert!(waits.removal_error.unwrap().contains("how the restore"));
    let restore = it.latest().await?;
    assert_eq!(restore.status, RestoreStatus::Restoring);
    assert!(restore.job_id.is_some());

    // Later nothing works on it any more, and the site goes without it.
    it.world.app.travel(2.hours());
    Box::pin(it.advance(&lost())).await?;
    Box::pin(it.remove_site(false)).await.assert_redirect();
    let runner = lost();
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    assert!(
        !runner.keys().iter().any(|key| key == "job.start"),
        "{:?}",
        runner.keys()
    );
    let mut names = kept_databases::names_on(site.server_id).await?;
    names.sort();
    assert_eq!(names, [site.database_name(), restore.restored_name]);
    Box::pin(restores::move_along()).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Removed);
    Ok(())
}

/// Somebody deletes the site and keeps its databases, and somebody else presses Stop on an open page.
#[laravel::test(app = local_storage)]
async fn stop_removes_no_copy_of_a_site_that_is_leaving(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    let (unsure, _) = Box::pin(it.advance(&unreadable("failed"))).await?;
    Box::pin(it.remove_site(false)).await.assert_redirect();
    let runner = unreadable("failed");
    let damaged = "Error: Damaged job status\n\nCaused by:\n    EOF while parsing a value at line 1 column 0";
    runner.on_key("job.stop", FakeResponse::exit(1).stderr(damaged));
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &unsure)).await?;
    let now = it.latest().await?;
    assert_eq!((now.status, now.job_id), (RestoreStatus::Restoring, unsure.job_id));
    Ok(())
}

/// The job is over and may have left a database, so Sokmo removes what is there before it forgets the name.
#[laravel::test(app = local_storage)]
async fn a_stopped_restore_that_nobody_can_explain_is_cleaned_up(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    let (unsure, _) = Box::pin(it.advance(&unreadable("failed"))).await?;
    let removed = Box::pin(it.remove_site(true)).await;
    removed.assert_status(422).assert_invalid(&["drop_database"]);

    let runner = unreadable("failed");
    let damaged = "Error: Damaged job status\n\nCaused by:\n    EOF while parsing a value at line 1 column 0";
    runner.on_key("job.stop", FakeResponse::exit(1).stderr(damaged));
    remote(&runner).install(&it.world.app);
    Box::pin(it.delete(&unsure, "/run")).await.assert_redirect();
    let removing = it.latest().await?;
    assert_eq!((removing.status, removing.job_id), (RestoreStatus::Removing, None));
    match Box::pin(it.sent_to(COMPARES)).await?.work {
        JobWork::RemoveCopy { copy, .. } => assert_eq!(copy, unsure.restored_name),
        _ => panic!("not the removal of the copy"),
    }

    // The server loses that one too. Nobody may switch to a database that may be half of one.
    it.world.app.travel(2.hours());
    let (left, _) = Box::pin(it.advance(&unreadable("failed"))).await?;
    assert_eq!(left.status, RestoreStatus::Ready);
    Box::pin(it.switch(&left)).await.assert_invalid(&["restore"]);
    let without_a_name = Box::pin(it.remove_site(true)).await;
    without_a_name.assert_status(422).assert_invalid(&["drop_database"]);
    Box::pin(it.remove(&left, &left.restored_name)).await.assert_redirect();
    Box::pin(it.sent_to(COMPARES)).await?;
    let done = answer("succeeded", "removing_database", r#","problem":null"#);
    assert_eq!(Box::pin(it.told(done)).await?.0.status, RestoreStatus::Removed);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_switch_that_times_out_keeps_both_names_until_the_server_answers(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    it.world.app.travel(1.minute());
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let runner = forgetful();
    runner.on_key("job.start", FakeResponse::exit(124));
    let (sent, more) = Box::pin(it.advance(&runner)).await?;
    assert!(more && sent.status == RestoreStatus::Switching && sent.error.is_none());
    assert_eq!(sent.job_id.unwrap().to_string(), sent_request(&runner).id);
    assert!(sent.kept_name.is_some() && restores::switching(&it.world.site).await?);
    Box::pin(it.switch(&ready)).await.assert_invalid(&["restore"]);
    let (waiting, _) = Box::pin(it.advance(&runner)).await?;
    assert_eq!((waiting.job_id, waiting.kept_name), (sent.job_id, sent.kept_name));
    assert_eq!(runner.keys().iter().filter(|key| *key == "job.start").count(), 1);

    it.world.app.travel(4.minutes());
    let (back, more) = Box::pin(it.told_names(&forgetful(), &[&ready.restored_name])).await?;
    assert!(!more && back.status == RestoreStatus::Ready && back.kept_name.is_none());
    assert!(
        back.error
            .unwrap()
            .contains("does not know this job. It never started there.")
    );
    Ok(())
}

/// The connection broke while the job was on its way, and the server does not know it yet.
#[laravel::test(app = local_storage)]
async fn a_switch_that_can_still_arrive_is_not_called_refused(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let runner = forgetful();
    runner.on_key("job.start", FakeResponse::exit(255));
    let (restore, more) = Box::pin(it.advance(&runner)).await?;
    assert!(more && restore.job_id.is_some(), "{:?}", restore.error);
    assert_eq!(restore.status, RestoreStatus::Switching);
    assert!(restore.kept_name.is_some());
    let done = answer("succeeded", "switching_database", r#","problem":null"#);
    assert_eq!(Box::pin(it.told(done)).await?.0.status, RestoreStatus::Live);
    Ok(())
}

/// A deployment that was already in flight may still report its migrations.
#[laravel::test(app = local_storage)]
async fn a_deploy_before_the_way_back_was_confirmed_is_not_missed(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let release = Release::factory().for_(Release::site, &it.world.site).create().await?;
    let live = Box::pin(it.live()).await?;
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(90.minutes());
    assert!(restores::switching(&it.world.site).await?);
    assert!(!restores::wait_for_switch(&it.world.site).await?);
    assert!(it.page_is_unsure().await);
    went_live(&it, &release, true).await?;
    let (back, _) = Box::pin(it.told_names(&unreadable("failed"), &[&live.restored_name])).await?;
    assert_eq!(back.status, RestoreStatus::Ready);
    assert!(!restores::deploy_again(&back).await?);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn without_a_record_the_names_say_which_database_the_site_uses(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let restored = ready.restored_name.as_str();

    // The panel was away for longer than the server keeps the end of a job.
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let kept = it.latest().await?.kept_name.unwrap();
    it.world.app.travel(8.days());
    let (live, _) = Box::pin(it.told_names(&forgetful(), &[&kept])).await?;
    assert_eq!(
        (live.status, live.kept_name.as_ref(), live.error),
        (RestoreStatus::Live, Some(&kept), None)
    );
    assert!(live.switched_at.is_some());

    // The way back did not happen: the restored database still has the site's name.
    Box::pin(it.delete(&ready, "/switch")).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(8.days());
    let (live, _) = Box::pin(it.told_names(&forgetful(), &[&kept])).await?;
    assert_eq!(
        (live.status, live.kept_name.as_ref()),
        (RestoreStatus::Live, Some(&kept))
    );
    assert!(live.error.unwrap().contains("kept their names"));

    // Nobody can say it, so Sokmo does not. It keeps both names, and other work goes on.
    Box::pin(it.delete(&ready, "/switch")).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(8.days());
    let silent = Box::pin(it.advance(&forgetful())).await?;
    let both = Box::pin(it.told_names(&forgetful(), &[&kept, restored])).await?;
    for (unsure, more) in [silent, both] {
        assert!(!more && unsure.status == RestoreStatus::Returning);
        assert_eq!(unsure.kept_name.as_ref(), Some(&kept));
        let error = unsure.error.unwrap();
        assert!(error.contains("does not know which database the site uses"), "{error}");
    }
    assert!(restores::switching(&it.world.site).await?);
    assert!(!restores::wait_for_switch(&it.world.site).await?);
    let backup = Box::pin(it.world.request()).await?;
    assert!(Box::pin(it.world.start(&backup)).await?.1);

    let (back, _) = Box::pin(it.told_names(&forgetful(), &[restored])).await?;
    assert_eq!((back.status, back.kept_name), (RestoreStatus::Ready, None));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn without_a_record_the_names_say_whether_a_copy_is_there(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restored = Box::pin(it.requested()).await?.restored_name;
    Box::pin(it.sent()).await?;
    it.world.app.travel(8.days());
    // It has its name only when all of it is there.
    let (ready, _) = Box::pin(it.told_names(&forgetful(), &[&restored])).await?;
    assert_eq!((ready.status, ready.tables), (RestoreStatus::Ready, None));

    for (left, status) in [
        (vec![restored.as_str()], RestoreStatus::Ready),
        (vec![], RestoreStatus::Removed),
    ] {
        Box::pin(it.remove(&ready, &restored)).await.assert_redirect();
        Box::pin(it.sent()).await?;
        it.world.app.travel(8.days());
        let (after, _) = Box::pin(it.told_names(&forgetful(), &left)).await?;
        assert_eq!(after.status, status);
    }
    Ok(())
}

/// PostgreSQL can still be busy with the names after the job is gone, so a "no" counts only later.
#[laravel::test(app = local_storage)]
async fn an_unreadable_switch_is_not_called_undone_too_early(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let restored = ready.restored_name.as_str();
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let (restore, _) = Box::pin(it.told_names(&unreadable("failed"), &[restored])).await?;
    assert_eq!(restore.status, RestoreStatus::Switching);
    it.world.app.travel(61.minutes());
    let (restore, _) = Box::pin(it.told_names(&unreadable("failed"), &[restored])).await?;
    assert_eq!((restore.status, restore.kept_name), (RestoreStatus::Ready, None));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_switch_waits_for_a_login_that_is_being_made(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let mut fake = remote(&server(AGENT));
    let pause = fake.pause("database.login.add");
    fake.install(&it.world.app);
    let making = it
        .world
        .app
        .post(format!("/sites/{}/database/logins", it.world.site.public_id))
        .acting_as(&it.world.owner)
        .with_session(confirmed())
        .json(json!({ "label": "Jo", "access": "read" }));
    let switching = async {
        pause.started.notified().await;
        let answer = Box::pin(it.switch(&ready)).await;
        pause.resume.notify_one();
        answer
    };
    let (made, refused) = tokio::join!(making.into_future(), switching);
    refused.assert_invalid(&["restore"]);
    made.assert_ok();
    assert_eq!(it.latest().await?.status, RestoreStatus::Ready);
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn trouble_in_the_panel_does_not_end_what_the_server_does(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let done = || answer("succeeded", "switching_database", r#","problem":null"#);
    // The server has the job, and only the panel's next look at its own row fails.
    let sent = async || -> laravel::Result<BackupRestore> {
        next_read_fails("backup_restores").await?;
        Box::pin(it.sent()).await?;
        assert!(reads_work_again("backup_restores").await?);
        it.latest().await
    };

    Box::pin(it.switch(&ready)).await.assert_redirect();
    let switching = sent().await?;
    assert_eq!((switching.status, switching.error), (RestoreStatus::Switching, None));
    let (live, _) = Box::pin(it.told(done())).await?;
    assert_eq!(live.status, RestoreStatus::Live);
    assert!(live.kept_name.is_some() && live.kept_name == switching.kept_name);

    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    let returning = sent().await?;
    assert_eq!(
        (returning.status, returning.kept_name),
        (RestoreStatus::Returning, live.kept_name)
    );
    let (back, _) = Box::pin(it.told(done())).await?;
    assert_eq!((back.status, &back.kept_name), (RestoreStatus::Ready, &None));

    // A server that says no is still heard.
    for (said, words) in [
        (unknown(), "did not accept the job"),
        (FakeResponse::exit(1).stderr("No room."), "did not accept the job"),
        (
            FakeResponse::ok().stdout(r#"{"answer":"busy","running":"other"}"#),
            "is still busy",
        ),
    ] {
        Box::pin(it.switch(&back)).await.assert_redirect();
        let runner = forgetful();
        runner.on_key("job.start", said);
        let (restore, more) = Box::pin(it.advance(&runner)).await?;
        assert!(!more && restore.status == RestoreStatus::Ready && restore.job_id.is_none());
        assert!(restore.error.as_ref().unwrap().contains(words), "{:?}", restore.error);
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_switch_that_nobody_sent_in_time_is_called_off(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let called_off = async |hours: i64, by_the_worker: bool| -> laravel::Result<BackupRestore> {
        it.world.app.travel(hours.hours());
        let runner = server(AGENT);
        if by_the_worker {
            assert!(!Box::pin(it.advance(&runner)).await?.1);
        } else {
            // Only the queue stands still.
            Box::pin(restores::move_along()).await?;
        }
        assert!(runner.history().is_empty());
        let restore = it.latest().await?;
        assert!(restore.error.as_ref().unwrap().contains("could not start this in time"));
        Ok(restore)
    };
    for by_the_worker in [true, false] {
        Box::pin(it.switch(&ready)).await.assert_redirect();
        let restore = called_off(10, by_the_worker).await?;
        assert_eq!((restore.status, restore.kept_name), (RestoreStatus::Ready, None));
    }

    Box::pin(it.switch(&ready)).await.assert_redirect();
    let live = Box::pin(it.switched()).await?;
    for by_the_worker in [true, false] {
        Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
        let restore = called_off(10, by_the_worker).await?;
        assert_eq!(
            (restore.status, restore.kept_name),
            (RestoreStatus::Live, live.kept_name.clone())
        );
    }

    // What the server has is followed to its end, however long that takes.
    Box::pin(it.delete(&live, "/switch")).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(10.hours());
    Box::pin(restores::move_along()).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Returning);
    let done = answer("succeeded", "switching_database", r#","problem":null"#);
    let (back, _) = Box::pin(it.told(done)).await?;
    assert_eq!(back.status, RestoreStatus::Ready);

    // Removing a copy changes nothing for the site, so it may wait.
    Box::pin(it.remove(&back, &ready.restored_name)).await.assert_redirect();
    it.world.app.travel(10.hours());
    Box::pin(restores::move_along()).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Removing);
    Box::pin(it.sent()).await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_that_failed_before_the_stop_keeps_its_reason(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key(
        "job.stop",
        answer("failed", "starting", r#","problem":"database_missing""#),
    );
    let restore = it.latest().await?;
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &restore)).await?;
    let ended = it.latest().await?;
    assert_eq!(ended.status, RestoreStatus::Missing);
    assert!(ended.error.as_ref().unwrap().contains("Update sokmo-agent"));
    assert!(ended.help().is_some());
    assert_eq!(ended.log.last().unwrap().text, ended.error.unwrap());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_person_can_stop_it_and_an_old_agent_says_so(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    let stopped = it.latest().await?;
    assert_eq!(stopped.status, RestoreStatus::Stopped);
    assert!(!Box::pin(it.advance(&server(AGENT))).await?.1);

    Box::pin(it.requested()).await?;
    let (restore, _) = Box::pin(it.advance(&server("0.14.0"))).await?;
    assert_eq!(restore.status, RestoreStatus::Failed);
    assert!(restore.error.unwrap().contains("0.15.0"));

    // What finished before the stop arrived is kept, and the panel knows it at once.
    let restore = Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("succeeded", "counting_rows", RESTORED));
    let restore = BackupRestore::find_or_fail(restore.id).await?;
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &restore)).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Ready);
    Ok(())
}

/// Nobody had asked the server since the restore was done there.
#[laravel::test(app = local_storage)]
async fn a_removed_site_leaves_the_name_of_a_copy_that_was_just_done(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("succeeded", "counting_rows", RESTORED));
    let site = Site::find_or_fail(it.world.site.id).await?;
    Box::pin(restores::stop_for_removal(&remote(&runner), &site)).await?;
    laravel::db::transaction(async |_| {
        let server = kept_databases::lock_server(&site).await?;
        kept_databases::remember(server, &site).await
    })
    .await?;
    let mut kept = kept_databases::names_on(site.server_id).await?;
    kept.sort();
    assert_eq!(kept, [site.database_name(), restore.restored_name]);
    Ok(())
}

/// The server may be done with it, and then there is a copy that the dialog did not name.
#[laravel::test(app = local_storage)]
async fn a_database_is_not_deleted_while_a_restore_of_it_runs(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let removed = Box::pin(it.remove_site(true)).await;
    removed.assert_status(422).assert_invalid(&["drop_database"]);
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    assert!(!site.removing());

    // A removal that was on its way already asks once more, before the server deletes anything.
    update!(site {
        removing_at: laravel::now(),
        removal_id: Some(laravel::str::uuid()),
        drop_database: true,
    })
    .await?;
    let runner = server(COMPARES);
    runner.on_key("job.stop", answer("succeeded", "counting_rows", RESTORED));
    let site = Box::pin(it.removal_job(&runner))
        .await?
        .expect("the site is still there");
    let error = site.removal_error.unwrap_or_default();
    assert!(error.contains("being restored"), "{error}");
    assert!(
        !runner.keys().iter().any(|key| key == "site.remove"),
        "{:?}",
        runner.keys()
    );

    // Once the restore is stopped, nothing stands in the way.
    runner_that_stops(&it, &restore).await?;
    Box::pin(it.remove_site(true)).await.assert_redirect();
    assert!(Box::pin(it.removal_job(&server(COMPARES))).await?.is_none());
    Ok(())
}

async fn runner_that_stops(it: &Restores, restore: &BackupRestore) -> laravel::Result<()> {
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("stopped", "restoring_data", r#","problem":null"#));
    let restore = BackupRestore::find_or_fail(restore.id).await?;
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &restore)).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_site_stays_until_it_is_known_how_its_restore_ended(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    let server_id = site.server_id;
    let name = site.database_name();
    update!(site { database: "local" }).await?;

    // The restore is done there, and the question how it ended gets no answer.
    Box::pin(it.remove_site(false)).await.assert_redirect();
    let runner = server(COMPARES);
    runner.on_key("job.stop", FakeResponse::exit(255));
    let site = Box::pin(it.removal_job(&runner))
        .await?
        .expect("the site is still there");
    let error = site.removal_error.unwrap_or_default();
    assert!(error.contains("how the restore"), "{error}");
    assert!(
        !runner.keys().iter().any(|key| key == "site.remove"),
        "{:?}",
        runner.keys()
    );
    assert_eq!(it.latest().await?.status, RestoreStatus::Restoring);

    // Nor does it go while the two databases change their names.
    let done = answer("succeeded", "counting_rows", RESTORED);
    let (ready, _) = Box::pin(it.told(done)).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let removed = Box::pin(it.remove_site(false)).await;
    removed.assert_status(422).assert_invalid(&["confirmation"]);
    let done = answer("succeeded", "switching_database", r#","problem":null"#);
    let (live, _) = Box::pin(it.told(done)).await?;

    Box::pin(it.remove_site(false)).await.assert_redirect();
    assert!(Box::pin(it.removal_job(&server(COMPARES))).await?.is_none());
    let mut kept = kept_databases::names_on(server_id).await?;
    kept.sort();
    assert_eq!(kept, [name, live.kept_name.unwrap()]);
    assert_eq!(live.id, restore.id);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_removed_site_takes_its_restore_along(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let live = Box::pin(it.live()).await?;
    Site::query().filter(Site::id.eq(it.world.site.id)).delete().await?;
    Box::pin(restores::move_along()).await?;
    let gone = BackupRestore::find_or_fail(live.id).await?;
    assert!(gone.status == RestoreStatus::Removed && gone.site_id.is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_owners_and_admins_restore_and_the_page_says_where_it_stands(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let app = &it.world.app;
    let member = async |role| User::factory().recycle(&it.world.team).with_role(role).create().await;
    let deployer = member(TeamRole::Deployer).await?;
    let (stranger, _) = support::owner().await?;
    Box::pin(it.ask(&deployer)).await.assert_forbidden();
    Box::pin(it.ask(&stranger)).await.assert_not_found();

    let live = Box::pin(it.live()).await?;
    for (user, status) in [(&deployer, 403), (&stranger, 404)] {
        let path = format!("/restores/{}", live.public_id);
        let as_user = |request: laravel::testing::TestRequest| {
            request
                .acting_as(user)
                .with_session(confirmed())
                .json(json!({ "confirmation": it.world.site.name }))
        };
        as_user(app.post(format!("{path}/switch"))).await.assert_status(status);
        for end in ["", "/run", "/switch"] {
            as_user(app.delete(format!("{path}{end}"))).await.assert_status(status);
        }
    }
    assert_eq!(it.latest().await?.status, RestoreStatus::Live);

    app.get(format!("/sites/{}/backups", it.world.site.public_id))
        .acting_as(&deployer)
        .await
        .assert_inertia()
        .equals("backups.restore.status", "live")
        .equals("backups.restore.kept_name", json!(live.kept_name))
        .equals("backups.can_manage", false)
        .equals("backups.total", 1);

    // An admin confirms who they are before a switch or a removal.
    app.delete(format!("/restores/{}", live.public_id))
        .acting_as(&member(TeamRole::Admin).await?)
        .json(json!({}))
        .await
        .assert_status(423);
    Ok(())
}

/// A worker takes the switch after four minutes and is lost. That gives the switch no more time.
#[laravel::test(app = local_storage)]
async fn taking_a_switch_does_not_move_its_deadline(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    it.world.app.travel(4.minutes());
    let mut taken = it.latest().await?;
    update!(taken {
        claimed_at: Some(laravel::now().timestamp())
    })
    .await?;
    it.world.app.travel(2.minutes());

    Box::pin(restores::move_along()).await?;
    let restore = it.latest().await?;
    assert_eq!((restore.status, restore.switch_asked_at), (RestoreStatus::Ready, None));
    assert!(restore.error.unwrap().contains("could not start this in time"));
    Ok(())
}

/// The five minutes end while the worker prepares the server.
#[laravel::test(app = local_storage)]
async fn a_switch_that_is_prepared_for_too_long_is_not_sent(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let restore = it.latest().await?;

    let runner = server(AGENT);
    let mut slow = remote(&runner);
    let pause = slow.pause("agent.version");
    let resolver = Resolver::default();
    let late = async {
        pause.started.notified().await;
        it.world.app.travel(6.minutes());
        pause.resume.notify_one();
    };
    let (more, ()) = tokio::join!(Box::pin(restores::advance(&slow, &resolver, restore.id)), late);
    assert!(!more?);
    let restore = it.latest().await?;
    assert_eq!((restore.status, restore.job_id), (RestoreStatus::Switching, None));
    assert!(sent_job(&runner).is_none(), "nothing was sent");
    Box::pin(restores::move_along()).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Ready);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_that_cannot_go_on_does_not_hold_up_the_next(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    // The sites of both are gone.
    let gone = async || {
        update!(BackupRestore::query() {
            site_id: None::<u64>
        })
        .await
    };
    let broken = Box::pin(it.ready()).await?;
    gone().await?;
    let next = Box::pin(it.requested()).await?;
    gone().await?;
    assert_ne!(broken.id, next.id);
    refuses_changes("backup_restores", "id", broken.id).await?;

    Box::pin(restores::move_along()).await?;
    assert_eq!(
        BackupRestore::find_or_fail(broken.id).await?.status,
        RestoreStatus::Ready
    );
    assert_eq!(
        BackupRestore::find_or_fail(next.id).await?.status,
        RestoreStatus::Removed
    );
    Ok(())
}

/// The first worker is still preparing when its switch is called off, and a person asks again.
#[laravel::test(app = local_storage)]
async fn an_old_worker_does_not_send_a_later_switch(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    let connection = laravel::db::default_connection()?;
    connection
        .query(
            "CREATE FUNCTION asked_again() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                UPDATE backup_restores SET switch_asked_at = switch_asked_at + interval '1 second', kept_name = 'later'
                WHERE id = NEW.id; RETURN NULL;
             END $$",
        )
        .statement()
        .await?;
    connection
        .query(
            "CREATE TRIGGER asked_again AFTER UPDATE ON backup_restores FOR EACH ROW
             WHEN (OLD.claimed_at IS NULL AND NEW.claimed_at IS NOT NULL) EXECUTE FUNCTION asked_again()",
        )
        .statement()
        .await?;

    let runner = server(AGENT);
    let (restore, more) = Box::pin(it.advance(&runner)).await?;
    assert_eq!((more, restore.job_id), (false, None));
    assert_eq!(restore.status, RestoreStatus::Switching);
    assert_eq!(restore.kept_name.as_deref(), Some("later"));
    assert!(sent_job(&runner).is_none(), "nothing was sent");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_restore_page_names_the_program_that_could_not_clean_up(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let reason = sokmo_engine::job::JobProblem::RestoreCleanup.message();
    let reply = FakeResponse::exit(1).stderr(format!("planted private detail: {reason}"));
    let (waiting, more) = Box::pin(it.told(reply)).await?;
    assert!(more && waiting.finished_at.is_none());
    let path = format!("/sites/{}/backups", it.world.site.public_id);
    let page = it.world.app.get(path).acting_as(&it.world.owner);
    let page = Box::pin(page.into_future()).await;
    let response = page.assert_ok().assert_inertia();
    let note = response.page().props["backups"]["restore"]["error"].as_str().unwrap();
    assert!(
        note.contains("clean up") && note.contains("Check that PostgreSQL") && note.contains("keeps asking"),
        "{note}"
    );
    assert!(!note.contains("planted") && !note.contains("cannot reach"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_keeps_the_database_problem_and_can_run_again(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let host = Server::find_or_fail(it.world.site.server_id).await?;
    for (problem, message, help) in [
        (
            "database_unavailable",
            format!(
                "PostgreSQL did not answer on {}. Check the server page, then try again.",
                host.name
            ),
            json!({"server": host.public_id}),
        ),
        (
            "database_missing",
            "The database is missing. Restore the backup into a new database.".to_owned(),
            json!(null),
        ),
    ] {
        Box::pin(it.requested()).await?;
        let runner = server("0.22.0");
        let refusal = || answer("failed", "starting", &format!(r#","problem":"{problem}""#));
        runner.on_key("job.start", refusal());
        Box::pin(it.advance(&runner)).await?;
        let (restore, more) = Box::pin(it.told(refusal())).await?;
        assert!(!more);
        let missing = problem == "database_missing";
        assert_eq!(json!(restore.status), if missing { "missing" } else { "failed" });
        assert_eq!(restore.error.as_ref(), Some(&message));
        assert_eq!(restore.log.last().unwrap().text, message);
        let page = Box::pin(
            it.world
                .app
                .get(format!("/sites/{}/backups", it.world.site.public_id))
                .acting_as(&it.world.owner)
                .into_future(),
        )
        .await;
        let response = page.assert_inertia();
        let state = &response.prop("backups").unwrap()["restore"];
        assert_eq!(state["help"], help);
        assert_eq!(state["can_recover"], missing);
        assert!(Backup::find_or_fail(it.backup.id).await?.restore_tested_at.is_none());
    }
    Box::pin(it.ready()).await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_old_agents_refusal_needs_proof_that_the_database_is_missing(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    for present in [true, false] {
        Box::pin(it.requested()).await?;
        let runner = server("0.21.0");
        runner.on_key(
            "job.start",
            FakeResponse::exit(1).stderr(sokmo_engine::copies::NO_SUCH_DATABASE),
        );
        runner.on_key("job.status", FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#));
        runner.on_key("database.exists", FakeResponse::ok().stdout(present.to_string()));
        let (restore, more) = Box::pin(it.advance(&runner)).await?;
        assert!(!more);
        assert_eq!(restore.status.phase(), RestoreStatus::Failed);
        assert!(json!(sent_request(&runner))["work"].get("allow_missing").is_none());
        let error = restore.error.as_deref().unwrap();
        assert_eq!(error.contains("Update sokmo-agent"), !present);
        assert_eq!(error.contains("0.22.0"), !present);
        assert_eq!(restore.help().is_some(), !present);
        let page = it
            .world
            .app
            .get(format!("/sites/{}/backups", it.world.site.public_id))
            .acting_as(&it.world.owner)
            .await;
        let response = page.assert_inertia();
        let state = &response.prop("backups").unwrap()["restore"];
        assert_eq!(state["can_recover"], false);
        assert_eq!(state["update_agent"].is_object(), !present);
    }
    Ok(())
}

mod missing;
