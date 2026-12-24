//! Restores: a backup becomes a second database, a person switches, and one press goes back.

use crate::support;

use crate::support::backups::*;
use crate::support::s3::{Mode, local_storage, send};
use age::secrecy::ExposeSecret;
use app::actions::restores;
use app::jobs::{MoveRestore, RemoveSite};
use app::models::{
    AuditLog, Backup, BackupKey, BackupRestore, BackupStatus, Deployment, DeploymentStatus, LineTone, Release,
    RestoreStatus, Server, Site, TeamRole, Trigger, User,
};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::restore::{Download, is_copy_name};
use sokmo_engine::{FakeResponse, FakeRunner};

const AGENT: &str = "0.15.0";

/// What the server says about the job of a restore.
fn answer(state: &str, step: &str, more: &str) -> FakeResponse {
    let id = laravel::str::uuid7();
    let finished = if state == "running" { "null" } else { "9" };
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"{id}","kind":"restore_database","state":"{state}","step":"{step}","started_at":1,"updated_at":9,"finished_at":{finished},"bytes":4096,"postgres":18{more}}}"#
    ))
}

const RESTORED: &str = r#","problem":null,"restored":{"tables":12,"rows":3400,"bytes":9000000}"#;

struct Restores {
    world: World,
    backup: Backup,
    file: Vec<u8>,
}

impl Restores {
    async fn new(app: Application) -> laravel::Result<Self> {
        let world = Box::pin(World::ready(app)).await?;
        let (backup, file) = Box::pin(world.finished()).await?;
        Ok(Self { world, backup, file })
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

    async fn requested(&self) -> laravel::Result<BackupRestore> {
        self.ask(&self.world.owner).await.assert_redirect();
        self.latest().await
    }

    async fn latest(&self) -> laravel::Result<BackupRestore> {
        BackupRestore::query()
            .order_by(BackupRestore::id.desc())
            .first_or_fail()
            .await
    }

    async fn advance(&self, runner: &FakeRunner) -> laravel::Result<(BackupRestore, bool)> {
        let restore = self.latest().await?;
        remote(runner).install(&self.world.app);
        let more = Box::pin(restores::advance(&remote(runner), &Resolver::default(), restore.id)).await?;
        Ok((self.latest().await?, more))
    }

    /// Sends the current step to a server that takes it.
    async fn sent(&self) -> laravel::Result<JobRequest> {
        let runner = server(AGENT);
        runner.on_key("job.start", answer("running", "preparing", r#","problem":null"#));
        let (restore, more) = Box::pin(self.advance(&runner)).await?;
        assert!(more && restore.job_id.is_some(), "{:?}", restore.error);
        Ok(sent_request(&runner))
    }

    async fn told(&self, answer: FakeResponse) -> laravel::Result<(BackupRestore, bool)> {
        let runner = FakeRunner::new();
        runner.on_key("job.status", answer);
        Box::pin(self.advance(&runner)).await
    }

    async fn ready(&self) -> laravel::Result<BackupRestore> {
        Box::pin(self.requested()).await?;
        Box::pin(self.sent()).await?;
        let (restore, _) = self.told(answer("succeeded", "counting_rows", RESTORED)).await?;
        assert_eq!(restore.status, RestoreStatus::Ready);
        Ok(restore)
    }

    async fn live(&self) -> laravel::Result<BackupRestore> {
        let restore = Box::pin(self.ready()).await?;
        self.switch(&restore, &self.world.site.name).await.assert_redirect();
        let restore = self.switched().await?;
        assert_eq!(restore.status, RestoreStatus::Live);
        Ok(restore)
    }

    async fn switch(&self, restore: &BackupRestore, name: &str) -> laravel::testing::TestResponse {
        let request = self
            .world
            .app
            .post(format!("/restores/{}/switch", restore.public_id))
            .acting_as(&self.world.owner)
            .with_session(confirmed())
            .json(json!({ "confirmation": name }));
        Box::pin(request.into_future()).await
    }

    async fn delete(&self, restore: &BackupRestore, what: &str) -> laravel::testing::TestResponse {
        self.delete_with(&format!("/restores/{}{what}", restore.public_id), json!({}))
            .await
    }

    /// Removes the copy with this name, as a page asks for it.
    async fn remove(&self, restore: &BackupRestore, database: &str) -> laravel::testing::TestResponse {
        self.delete_with(
            &format!("/restores/{}", restore.public_id),
            json!({ "database": database }),
        )
        .await
    }

    async fn delete_with(&self, path: &str, body: serde_json::Value) -> laravel::testing::TestResponse {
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

    // Nothing was switched: that needs the site's name.
    Box::pin(it.switch(&ready, "another"))
        .await
        .assert_status(422)
        .assert_invalid(&["confirmation"]);
    assert_eq!(it.latest().await?.status, RestoreStatus::Ready);
    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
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
    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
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

    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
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
    remote(&server(AGENT)).install(&it.world.app);
    let job = RemoveSite {
        site_id: site.id,
        removal_id: site.removal_id.unwrap(),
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
    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let failed = || answer("failed", "switching_database", r#","problem":"switch_failed""#);
    let (restore, _) = Box::pin(it.told(failed())).await?;
    assert_eq!((restore.status, &restore.kept_name), (RestoreStatus::Ready, &None));
    assert!(restore.error.is_some());

    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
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
    let (restore, _) = Box::pin(it.told(answer("running", "building_indexes", r#","problem":null"#))).await?;
    assert_eq!(restore.error, None);

    // A job that just left may still be on its way. Later it never came.
    assert!(Box::pin(it.told(unknown())).await?.1);
    it.world.app.travel(4.minutes());
    let (restore, more) = Box::pin(it.told(unknown())).await?;
    assert!(!more && restore.status == RestoreStatus::Failed);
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
    Box::pin(it.switch(&ready, &it.world.site.name))
        .await
        .assert_invalid(&["restore"]);
    update!(Deployment::query().filter(Deployment::id.eq(deploy.id)) {
        status: DeploymentStatus::Succeeded,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    assert_eq!(restores::deploys_since(&ready).await?.len(), 1);
    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();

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
    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();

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
    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    for (said, words) in [
        ("Connection timed out", "Sokmo cannot reach "),
        (
            "Error: PostgreSQL has not said yet whether the switch happened",
            "so Sokmo does not know yet which database the site uses.",
        ),
    ] {
        let (waits, more) = Box::pin(it.told(FakeResponse::exit(1).stderr(said))).await?;
        assert!(more && waits.status == RestoreStatus::Switching);
        assert!(waits.error.as_ref().unwrap().contains(words), "{:?}", waits.error);
    }
    let done = answer("succeeded", "switching_database", r#","problem":null"#);
    let (live, _) = Box::pin(it.told(done)).await?;
    assert_eq!((live.status, live.error), (RestoreStatus::Live, None));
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

    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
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
        (
            FakeResponse::ok().stdout(r#"{"answer":"busy","running":"other"}"#),
            "is still busy",
        ),
    ] {
        Box::pin(it.switch(&back, &it.world.site.name)).await.assert_redirect();
        let runner = server(AGENT);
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
        Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
        let restore = called_off(10, by_the_worker).await?;
        assert_eq!((restore.status, restore.kept_name), (RestoreStatus::Ready, None));
    }

    Box::pin(it.switch(&ready, &it.world.site.name)).await.assert_redirect();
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

    // What finished before the stop arrived is kept.
    let restore = Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("succeeded", "counting_rows", RESTORED));
    let restore = BackupRestore::find_or_fail(restore.id).await?;
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &restore)).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Restoring);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_removed_site_takes_its_restore_along(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let live = Box::pin(it.live()).await?;
    Site::query().filter(Site::id.eq(it.world.site.id)).delete().await?;
    restores::move_along().await?;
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
