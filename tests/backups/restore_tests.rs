//! The weekly restore test: when it runs, what goes before it, what its end says about the backup, and
//! who hears of a bad one.

use crate::support;

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::support::backups::*;
use crate::support::s3::{Mode, local_storage};
use app::actions::{database_programs, php_versions, restore_tests, restores, retention};
use app::console::move_restores_along;
use app::jobs::MoveRestore;
use app::models::{
    Backup, BackupPlan, BackupRestore, BuildState, Deployment, DeploymentStatus, PhpChangeState, ProgramState, Release,
    RestorePurpose, RestoreStatus, Runtime, Server, ServerDatabase, SetupStatus, Site, SiteBuild, SitePhpChange, Team,
    TeamRole, Trigger, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use app::services::public_http::Resolver;
use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::{FakeResponse, FakeRunner};

const AGENT: &str = "0.15.0";
const RUNNING: &str = r#","problem":null"#;
const RESTORED: &str = r#","problem":null,"restored":{"tables":12,"rows":3400,"bytes":9000000}"#;

fn at(moment: &str) -> Timestamp {
    moment.parse().expect("a timestamp")
}

/// What the server says about the job. It worked for 48 seconds.
fn answer(state: &str, step: &str, more: &str) -> FakeResponse {
    let finished = if state == "running" { "null" } else { "148" };
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"JOB","kind":"restore_database","state":"{state}","step":"{step}","started_at":100,"updated_at":148,"finished_at":{finished},"bytes":4096,"postgres":18{more}}}"#
    ))
}

fn failed(step: &str, problem: &str) -> FakeResponse {
    answer("failed", step, &format!(r#","problem":"{problem}""#))
}

/// A site with a daily schedule and one good backup.
struct Tests {
    world: World,
    /// The number of the job that the server was sent last.
    job: Mutex<String>,
    backup: Backup,
}

impl Tests {
    async fn new(app: Application) -> laravel::Result<Self> {
        app.travel_to(at("2026-12-22T12:00:00Z"));
        let world = Box::pin(World::ready(app)).await?;
        let (backup, _) = Box::pin(world.finished()).await?;
        let it = Self {
            world,
            job: Mutex::default(),
            backup,
        };
        it.schedule("daily").await.assert_redirect();
        it.only_weekly().await?;
        Ok(it)
    }

    /// These tests are about the weekly one. The test of a first copy has its own file: `first_copies`.
    async fn only_weekly(&self) -> laravel::Result<()> {
        BackupRestore::query().delete().await?;
        update!(Backup::query() { first: false }).await?;
        let mut plan = self.plan().await?;
        let next = BackupPlan::next_test(&plan.time_zone, self.world.site.public_id, laravel::now().timestamp())?;
        update!(plan {
            next_test_at: Some(next)
        })
        .await
    }

    async fn schedule(&self, every: &str) -> laravel::testing::TestResponse {
        let request = self
            .world
            .app
            .put("/backup-plans")
            .acting_as(&self.world.owner)
            .header("cookie", "sokmo_timezone=Asia%2FKuala_Lumpur")
            .json(json!({
                "sites": [self.world.site.public_id], "every": every, "keep_days": 14,
                "storage": self.world.connection.public_id,
            }));
        Box::pin(request.into_future()).await
    }

    async fn plan(&self) -> laravel::Result<BackupPlan> {
        BackupPlan::query()
            .filter(BackupPlan::site_id.eq(self.world.site.id))
            .first_or_fail()
            .await
    }

    /// Travels to just after the next planned test and lets the scheduler look.
    async fn due(&self) -> laravel::Result<BackupRestore> {
        let next = self.plan().await?.next_test_at.expect("a next test");
        self.world.app.travel_to(next.plus(30.seconds()));
        Box::pin(move_restores_along()).await?;
        self.latest().await
    }

    async fn latest(&self) -> laravel::Result<BackupRestore> {
        BackupRestore::query()
            .order_by(BackupRestore::id.desc())
            .first_or_fail()
            .await
    }

    async fn count(&self) -> laravel::Result<u64> {
        BackupRestore::query().count().await
    }

    async fn advance(&self, runner: &FakeRunner) -> laravel::Result<BackupRestore> {
        let id = self.latest().await?.id;
        remote(runner).install(&self.world.app);
        Box::pin(restores::advance(&remote(runner), &Resolver::default(), id)).await?;
        if let Some(job) = sent_job(runner) {
            *self.job.lock().unwrap() = job;
        }
        BackupRestore::find_or_fail(id).await
    }

    async fn sent(&self) -> laravel::Result<JobRequest> {
        self.world.app.travel(1.minute());
        let runner = server(AGENT);
        runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
        let test = Box::pin(self.advance(&runner)).await?;
        assert_eq!(test.status, RestoreStatus::Restoring, "{:?}", test.error);
        Ok(sent_request(&runner))
    }

    async fn told(&self, answer: FakeResponse) -> laravel::Result<BackupRestore> {
        let runner = FakeRunner::new();
        let job = self.job.lock().unwrap().clone();
        knows_only(&runner, &job, answer);
        Box::pin(self.advance(&runner)).await
    }

    /// The next planned test, to its end.
    async fn ends(&self, end: FakeResponse) -> laravel::Result<BackupRestore> {
        let test = Box::pin(self.due()).await?;
        assert_eq!(test.status, RestoreStatus::Queued);
        Box::pin(self.sent()).await?;
        Box::pin(self.told(end)).await
    }

    async fn now(&self, user: &User) -> laravel::testing::TestResponse {
        let request = self
            .world
            .app
            .post(format!("/sites/{}/restore-tests", self.world.site.public_id))
            .acting_as(user)
            .json(json!({}));
        Box::pin(request.into_future()).await
    }

    async fn channel(&self) -> laravel::Result<Channel> {
        let secrets = ChannelSecrets::Slack {
            url: "https://hooks.slack.com/services/T0/B0/pager".into(),
        };
        create!(Channel {
            team_id: self.world.team.id,
            kind: ChannelKind::Slack,
            name: "ops",
            target: "hooks.slack.com/…",
            secrets,
            events: vec![EventType::RestoreTestFailed],
        })
        .await
    }

    async fn page(&self) -> serde_json::Value {
        let request = self
            .world
            .app
            .get(format!("/sites/{}/backups", self.world.site.public_id))
            .acting_as(&self.world.owner);
        let page = Box::pin(request.into_future()).await;
        page.assert_ok();
        page.assert_inertia()
            .prop("backups")
            .cloned()
            .expect("the tab has its backups")
    }
}

async fn messages() -> laravel::Result<Vec<String>> {
    Delivery::query().order_by(Delivery::id).pluck(Delivery::title).await
}

#[test]
fn tests_are_spread_over_the_week_and_the_night() {
    let start = at("2026-12-21T00:00:00Z");
    let zone = TimeZone::UTC;
    let mut days = HashSet::new();
    let mut minutes = HashSet::new();
    for _ in 0..400 {
        let site = laravel::str::uuid7();
        let test = BackupPlan::next_test("UTC", site, start).unwrap();
        let local = test.to_zoned_datetime(zone.clone());
        assert!((1..5).contains(&local.hour()), "{test}");
        // Two hours from the minute of its backup, so they do not meet.
        let backup = BackupPlan::next_run(app::models::BackupEvery::Daily, "UTC", site, start)
            .unwrap()
            .unwrap()
            .to_zoned_datetime(zone.clone());
        let minute = |hour: i8, minute: i8| i32::from(hour) * 60 + i32::from(minute);
        let apart = minute(local.hour(), local.minute()) - minute(backup.hour(), backup.minute());
        assert_eq!(apart.abs(), 120);
        assert_eq!(
            BackupPlan::next_test("UTC", site, test).unwrap(),
            test.plus((7 * 24).hours()),
            "one week later"
        );
        assert_eq!(
            BackupPlan::next_test_night("UTC", site, test).unwrap(),
            test.plus(24.hours()),
            "the next night"
        );
        days.insert(local.date());
        minutes.insert(local.time());
    }
    assert_eq!(days.len(), 7);
    assert!(minutes.len() > 150, "{} different minutes for 400 sites", minutes.len());
}

#[laravel::test(app = local_storage)]
async fn once_a_week_the_newest_backup_is_restored_and_removed_again(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let first = it.plan().await?.next_test_at.unwrap();
    assert!(first <= at("2026-12-30T00:00:00Z"));
    Box::pin(move_restores_along()).await?;
    assert_eq!(it.count().await?, 0, "it is not due yet");

    // An old and a new version of the panel can look at the same time during an update.
    it.world.app.travel_to(first.plus(30.seconds()));
    let (one, two) = tokio::join!(
        Box::pin(restore_tests::start_due()),
        Box::pin(restore_tests::start_due())
    );
    one.and(two)?;
    Box::pin(move_restores_along()).await?;
    let test = it.latest().await?;
    assert_eq!(it.count().await?, 1, "two schedulers start one test");
    assert_eq!(
        (test.purpose, test.status, test.backup_id),
        (RestorePurpose::WeeklyTest, RestoreStatus::Queued, Some(it.backup.id))
    );
    it.world.queue.assert_pushed::<MoveRestore>();
    let again = it.plan().await?.next_test_at.unwrap();
    assert!(again > first.plus((6 * 24).hours()) && again < first.plus((8 * 24).hours()));

    let request = Box::pin(it.sent()).await?;
    assert!(matches!(&request.work, JobWork::RestoreDatabase { keep_as: None, .. }));
    assert_eq!(request.limits.seconds, 3 * 60 * 60);
    // The site has no restore: a person can start one, and the page shows none.
    assert!(restores::current(&it.world.site).await?.is_none());
    let page = it.page().await;
    assert!(page["restore"].is_null());
    assert_eq!(page["tests"]["running"]["waiting"], false);

    let test = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!(
        (test.status, test.tables, test.rows, test.seconds),
        (RestoreStatus::Passed, Some(12), Some(3400), Some(48))
    );
    assert!(test.log.0.is_empty() && test.finished_at.is_some());
    assert!(Backup::find_or_fail(it.backup.id).await?.restore_tested_at.is_some());
    let page = it.page().await;
    let tests = &page["tests"];
    assert_eq!(tests["passed"]["seconds"], 48);
    assert_eq!(tests["passed"]["tables"], 12);
    assert!(tests["last"].is_null() && tests["running"].is_null());
    assert_eq!(tests["weeks"].as_array().unwrap().len(), 1);
    assert_eq!(tests["weeks"][0]["state"], "passed");
    assert_eq!(page["rows"][0]["tested_tables"], 12);
    // Good news of every week would hide what people did.
    assert!(!diary().await?.iter().any(|entry| entry.starts_with("restore.")));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_an_answer_about_the_backup_is_a_failure(app: Application) -> laravel::Result<()> {
    use RestoreStatus::{Failed, NotRun, Skipped};
    let it = Box::pin(Tests::new(app)).await?;
    it.channel().await?;
    for (step, problem, status) in [
        ("reading_backup", "disk_space", Skipped),
        ("restoring_data", "download_failed", NotRun),
        ("restoring_data", "interrupted", NotRun),
        ("restoring_data", "time_limit", NotRun),
        ("restoring_data", "memory_limit", NotRun),
        // PostgreSQL did not answer: the backup was not even given to it.
        ("reading_backup", "restore_failed", NotRun),
        ("restoring_data", "something_new", NotRun),
    ] {
        let test = Box::pin(it.ends(failed(step, problem))).await?;
        assert_eq!(test.status, status, "{problem}");
        let plan = it.plan().await?;
        assert_eq!(plan.test_failing_since, None);
        let wait = plan.next_test_at.unwrap().duration_since(laravel::now().timestamp());
        let next_night = wait.as_hours() < 25;
        assert_eq!(next_night, status == NotRun, "{problem}");
        // The backup itself stays a good one, and nobody is woken.
        assert!(Backup::find_or_fail(it.backup.id).await?.restore_tested_at.is_none());
        restore_tests::tell().await?;
        assert!(messages().await?.is_empty(), "{problem}");
    }
    for problem in [
        "backup_damaged",
        "backup_key",
        "missing_database_extensions",
        "extensions_not_allowed",
        "older_postgres",
        "restore_incomplete",
    ] {
        let mut plan = it.plan().await?;
        update!(plan {
            test_failing_since: None::<Timestamp>
        })
        .await?;
        let test = Box::pin(it.ends(failed("restoring_data", problem))).await?;
        assert_eq!(test.status, Failed, "{problem}");
        assert!(it.plan().await?.test_failing_since.is_some());
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_postgres_refuses_is_tried_twice(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let refused = || failed("restoring_data", "restore_failed");
    let test = Box::pin(it.ends(refused())).await?;
    assert_eq!((test.status, test.attempt), (RestoreStatus::Queued, 2));
    assert!(test.job_id.is_none() && test.finished_at.is_none());
    Box::pin(it.sent()).await?;
    let test = Box::pin(it.told(refused())).await?;
    assert_eq!(test.status, RestoreStatus::Failed);

    // A restart of PostgreSQL in the middle looks the same, and the second try passes.
    let test = Box::pin(it.ends(refused())).await?;
    assert_eq!(test.status, RestoreStatus::Queued);
    Box::pin(it.sent()).await?;
    let test = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!(test.status, RestoreStatus::Passed);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn what_the_panel_sees_before_it_sends_counts_too(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let ends = async |runner: &FakeRunner| -> laravel::Result<BackupRestore> {
        Box::pin(it.due()).await?;
        let test = Box::pin(it.advance(runner)).await?;
        assert!(!runner.history().iter().any(|command| command.key == "job.start"));
        Ok(test)
    };

    // The server does not answer, has no PostgreSQL that does, or an agent that cannot be updated.
    let away = FakeRunner::new();
    away.on_key("agent.version", FakeResponse::exit(255));
    let test = ends(&away).await?;
    assert_eq!(test.status, RestoreStatus::NotRun, "{:?}", test.error);
    let silent = FakeRunner::new();
    silent.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {AGENT} protocol 1 configured")),
    );
    silent.on_key("site.database.status", FakeResponse::exit(1));
    let test = ends(&silent).await?;
    assert_eq!(test.status, RestoreStatus::NotRun, "{:?}", test.error);

    // Storage that refuses says nothing about the file.
    it.world.s3.behave(Mode::Refuses("HEAD", 403, "AccessDenied"));
    let test = ends(&server(AGENT)).await?;
    assert_eq!(test.status, RestoreStatus::NotRun, "{:?}", test.error);
    it.world.s3.behave(Mode::Works);

    // A file that is gone does.
    it.world.s3.contents().objects.clear();
    let test = ends(&server(AGENT)).await?;
    assert_eq!(test.status, RestoreStatus::Failed);
    assert!(test.error.unwrap().contains("no longer in"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_bad_backup_is_told_once_and_so_is_the_end_of_it(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    it.channel().await?;
    let bad = || failed("restoring_data", "backup_damaged");
    Box::pin(it.ends(bad())).await?;
    let (one, two) = tokio::join!(Box::pin(restore_tests::tell()), Box::pin(restore_tests::tell()));
    one.and(two)?;
    let title = format!("Restore test of {} failed", it.world.site.name);
    assert_eq!(messages().await?, std::slice::from_ref(&title));
    let message = serde_json::to_value(&Delivery::query().first_or_fail().await?.message)?;
    let text = message["text"].as_str().unwrap();
    assert!(text.starts_with("The backup from 22 Dec 2026, "), "{text}");
    assert!(text.contains("damaged or cut off"), "{text}");
    assert!(message["url"].as_str().unwrap().ends_with("/backups"));
    assert!(diary().await?.contains(&"restore.tested failed".to_owned()));

    // It looks again the next night, and then weekly. That it still fails is not news.
    let test = Box::pin(it.ends(bad())).await?;
    let wait = it
        .plan()
        .await?
        .next_test_at
        .unwrap()
        .duration_since(laravel::now().timestamp());
    assert!(wait.as_hours() > 5 * 24, "{wait}");
    restore_tests::tell().await?;
    assert_eq!(messages().await?.len(), 1);
    let page = it.page().await;
    assert_eq!(page["tests"]["last"]["status"], "failed");
    assert_eq!(page["tests"]["passed"], json!(null));
    let team = it.world.app.get("/backups").acting_as(&it.world.owner).await;
    team.assert_inertia().equals("sites.0.test_failed", test.error);

    Box::pin(it.ends(answer("succeeded", "counting_rows", RESTORED))).await?;
    restore_tests::tell().await?;
    restore_tests::tell().await?;
    let works = format!("Backups of {} can be restored again", it.world.site.name);
    assert_eq!(messages().await?, [title.clone(), works.clone()]);

    // A new failure is news again. A schedule that is turned off and on starts afresh.
    Box::pin(it.ends(bad())).await?;
    restore_tests::tell().await?;
    assert_eq!(messages().await?, [title.clone(), works, title]);
    it.schedule("off").await.assert_redirect();
    assert_eq!(it.plan().await?.next_test_at, None);
    it.schedule("daily").await.assert_redirect();
    let plan = it.plan().await?;
    assert!(plan.next_test_at.is_some() && plan.test_failing_since.is_none());
    restore_tests::tell().await?;
    assert_eq!(messages().await?.len(), 3);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn everything_else_on_the_server_goes_first(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    let waits = async |why: &str| -> laravel::Result<()> {
        let runner = server(AGENT);
        let test = Box::pin(it.advance(&runner)).await?;
        assert_eq!(test.status, RestoreStatus::Queued, "{why}");
        assert!(test.claimed_at.is_none() && runner.history().is_empty(), "{why}");
        Ok(())
    };

    // Another site on the same server, with its files or only its database there.
    let server_id = it.world.site.server_id;
    let mut other = Site::factory().recycle(&it.world.team).create().await?;
    update!(other {
        server_id,
        setup_status: SetupStatus::Running
    })
    .await?;
    waits("a site is set up").await?;
    update!(other {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let release = Release::factory().for_(Release::site, &other).create().await?;
    let mut deployment = create!(Deployment {
        team: &it.world.team,
        site: &other,
        release: &release,
        trigger: Trigger::Manual,
        actor: "Mei Tan",
        status: DeploymentStatus::Running,
    })
    .await?;
    waits("another site is deployed").await?;
    update!(deployment {
        status: DeploymentStatus::Succeeded
    })
    .await?;

    let own = it.world.request().await?;
    // Asked for a minute ago, and the queue has not taken it yet.
    waits("a backup is in line").await?;
    let (_, started) = it.world.start(&own).await?;
    assert!(started);
    waits("a backup runs").await?;
    let own = Backup::find_or_fail(own.id).await?;
    it.world.follow(&own, unknown()).await?;
    it.world.app.travel(10.minutes());
    it.world.follow(&own, unknown()).await?;
    assert!(!Backup::find_or_fail(own.id).await?.status.active());

    Box::pin(it.sent()).await?;
    // One at a time: nothing else starts while it runs.
    let next = it.world.request().await?;
    let (_, started) = it.world.start(&next).await?;
    assert!(!started, "a backup waits for the test");
    assert_eq!(
        BackupRestore::find_or_fail(test.id).await?.status,
        RestoreStatus::Restoring
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_unfamiliar_restore_does_not_hold_up_another_sites_weekly_test(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let mut other = site(&it.world.team).await?;
    update!(other {
        server_id: it.world.site.server_id
    })
    .await?;
    super::restore_names::unfamiliar_restore(&other).await?;

    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

/// Nobody here learns when that setup ends, so the other sites wait only as long as one can take.
#[laravel::test(app = local_storage)]
async fn an_unfamiliar_setup_holds_up_another_sites_weekly_test_only_for_a_while(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let mut other = site(&it.world.team).await?;
    update!(other {
        server_id: it.world.site.server_id
    })
    .await?;
    Box::pin(it.due()).await?;
    update!(other {
        setup_started_at: laravel::now()
    })
    .await?;
    let id = i64::try_from(other.id)?;
    db::query!("UPDATE sites SET setup_status = 'new_status' WHERE id = {id}")
        .update()
        .await?;
    // Its own scheduled backup waits for that setup too.
    super::backup_names::scheduled(&other).await?;

    let test = Box::pin(it.advance(&server(AGENT))).await?;
    assert_eq!(test.status, RestoreStatus::Queued);
    assert!(test.claimed_at.is_none());
    it.world.app.travel(1.hours());
    Box::pin(it.sent()).await?;
    Ok(())
}

/// The deploy stays queued for the version that knows the setup.
#[laravel::test(app = local_storage)]
async fn a_deploy_that_waits_for_an_unfamiliar_setup_does_not_hold_up_another_sites_weekly_test(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let mut other = site(&it.world.team).await?;
    update!(other {
        server_id: it.world.site.server_id
    })
    .await?;
    let release = Release::factory().for_(Release::site, &other).create().await?;
    create!(Deployment {
        team: &it.world.team,
        site: &other,
        release: &release,
        trigger: Trigger::Manual,
        actor: "Mei Tan",
        status: DeploymentStatus::Queued,
    })
    .await?;
    let id = i64::try_from(other.id)?;
    db::query!("UPDATE sites SET setup_status = 'new_status' WHERE id = {id}")
        .update()
        .await?;

    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

/// A deploy whose build was sent just now, and has a state that only a newer version knows.
pub(super) async fn unfamiliar_build(team: &Team, site: &Site) -> laravel::Result<()> {
    let release = Release::factory().for_(Release::site, site).create().await?;
    let deployment = create!(Deployment {
        team: team,
        site: site,
        release: &release,
        trigger: Trigger::Manual,
        actor: "Mei Tan",
        status: DeploymentStatus::Running,
    })
    .await?;
    let build = create!(app::models::SiteBuild {
        deployment: &deployment,
        site: site,
        server_id: site.server_id,
        memory_mib: 1024,
        sent_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let id = build.id.cast_signed();
    db::query!("UPDATE site_builds SET state = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

/// Nobody here learns when that build ends. The agent stops one long before the two hours are over.
#[laravel::test(app = local_storage)]
async fn an_unfamiliar_build_holds_up_another_sites_weekly_test_only_for_a_while(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let mut other = site(&it.world.team).await?;
    update!(other {
        server_id: it.world.site.server_id
    })
    .await?;
    Box::pin(it.due()).await?;
    unfamiliar_build(&it.world.team, &other).await?;
    // Its own scheduled backup waits for that deploy too.
    super::backup_names::scheduled(&other).await?;

    let test = Box::pin(it.advance(&server(AGENT))).await?;
    assert_eq!(test.status, RestoreStatus::Queued);
    assert!(test.claimed_at.is_none());
    it.world.app.travel(2.hours());
    Box::pin(it.sent()).await?;
    Ok(())
}

/// The next copy of the other site waits for its unknown one, perhaps for ever.
#[laravel::test(app = local_storage)]
async fn a_copy_that_waits_for_an_unfamiliar_one_does_not_hold_up_another_sites_weekly_test(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let mut other = site(&it.world.team).await?;
    update!(other {
        server_id: it.world.site.server_id
    })
    .await?;
    let unknown = i64::try_from(super::backup_names::queued(&other).await?)?;
    db::query!("UPDATE backups SET status = 'new_status' WHERE id = {unknown}")
        .update()
        .await?;
    super::backup_names::queued(&other).await?;

    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

/// Another site's switch on this server, whose end nobody can tell.
#[laravel::test(app = local_storage)]
async fn a_switch_without_an_end_does_not_hold_a_test_back(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    let other = Site::factory().recycle(&it.world.team).create().await?;
    let sent = |time: laravel::time::Span| Some(laravel::now().minus(time).timestamp());
    let mut lost = create!(BackupRestore {
        team_id: it.world.team.id,
        site_id: Some(other.id),
        server_id: Some(it.world.site.server_id),
        site_name: &other.name,
        domain: &other.domain,
        database_name: "other",
        actor: "Mei Tan",
        status: RestoreStatus::Switching,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 1,
        restored_name: "other_restored_20261220_100000",
        kept_name: Some("other_before_20261221_100000"),
        job_id: None,
        sent_at: None,
    })
    .await?;
    for (job_id, sent_at) in [(None, None), (Some(laravel::str::uuid7()), sent(2.hours()))] {
        update!(lost { job_id, sent_at }).await?;
        let waits = BackupRestore::find_or_fail(test.id).await?;
        remote(&server(AGENT)).install(&it.world.app);
        Box::pin(restores::advance(
            &remote(&server(AGENT)),
            &Resolver::default(),
            waits.id,
        ))
        .await?;
        let waits = BackupRestore::find_or_fail(test.id).await?;
        assert_eq!((waits.status, waits.claimed_at), (RestoreStatus::Queued, None));
    }
    update!(lost {
        sent_at: sent(14.hours())
    })
    .await?;
    let runner = server(AGENT);
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    let runs = BackupRestore::find_or_fail(test.id).await?;
    assert_eq!(runs.status, RestoreStatus::Restoring, "{:?}", runs.error);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_deploy_waiting_for_a_known_web_server_only_blocks_its_own_test(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    let database = it.world.site.server_id;
    let mut other = Site::factory().recycle(&it.world.team).create().await?;
    update!(other {
        database_server_id: Some(database)
    })
    .await?;
    let release = Release::factory().for_(Release::site, &other).create().await?;
    let mut deploy = support::deployed(&other, &release, DeploymentStatus::Queued).await?;
    let waits = async || -> laravel::Result<()> {
        let runner = server(AGENT);
        assert_eq!(Box::pin(it.advance(&runner)).await?.status, RestoreStatus::Queued);
        assert!(runner.history().is_empty());
        Ok(())
    };
    waits().await?;
    let web = other.server_id.cast_signed();
    db::query!("UPDATE servers SET role = 'relay' WHERE id = {web}")
        .update()
        .await?;
    update!(deploy {
        status: DeploymentStatus::Running
    })
    .await?;
    waits().await?;
    update!(deploy {
        status: DeploymentStatus::Queued
    })
    .await?;

    let mut own = it.world.site.clone();
    update!(own {
        server_id: other.server_id,
        database_server_id: Some(database)
    })
    .await?;
    let release = Release::factory().for_(Release::site, &own).create().await?;
    let mut own_deploy = support::deployed(&own, &release, DeploymentStatus::Queued).await?;
    waits().await?;
    update!(own_deploy {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    update!(own {
        server_id: database,
        database_server_id: None::<u64>
    })
    .await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

/// Three sites share a database server. While the web server of one builds, that server has nothing to do.
#[laravel::test(app = local_storage)]
async fn a_build_on_another_server_does_not_hold_up_a_test(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    let database_server = it.world.site.server_id;
    let mut other = Site::factory().recycle(&it.world.team).create().await?;
    let web_server = other.server_id;
    assert_ne!(web_server, database_server);
    update!(other {
        database_server_id: Some(database_server),
        setup_status: SetupStatus::Ok,
    })
    .await?;
    let release = Release::factory().for_(Release::site, &other).create().await?;
    let deployment = create!(Deployment {
        team: &it.world.team,
        site: &other,
        release: &release,
        trigger: Trigger::Push,
        actor: "GitHub",
        status: DeploymentStatus::Running,
    })
    .await?;
    let mut build = create!(SiteBuild {
        deployment_id: deployment.id,
        site_id: other.id,
        server_id: database_server,
        memory_mib: 600,
        state: BuildState::Running,
    })
    .await?;
    let waits = async |why: &str| -> laravel::Result<()> {
        let runner = server(AGENT);
        let test = Box::pin(it.advance(&runner)).await?;
        assert_eq!(test.status, RestoreStatus::Queued, "{why}");
        assert!(runner.history().is_empty(), "{why}");
        Ok(())
    };
    waits("both need the disk of this server").await?;
    update!(build {
        server_id: web_server,
        state: BuildState::Built,
    })
    .await?;
    waits("its deploy has begun").await?;
    update!(build {
        state: BuildState::Running
    })
    .await?;
    let id = deployment.id.cast_signed();
    laravel::db::query!("UPDATE deployments SET status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    waits("only a newer panel knows what its deploy does").await?;
    laravel::db::query!("UPDATE deployments SET status = 'running' WHERE id = {id}")
        .update()
        .await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

/// The server stopped the test, and its answer never came. Whoever asks next hears that it stopped.
#[laravel::test(app = local_storage)]
async fn a_test_that_made_way_runs_again_when_the_answer_got_lost(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    let stopped = || answer("stopped", "restoring_data", RUNNING);
    let silent = || FakeResponse::exit(255);
    let waits = async || {
        Box::pin(it.told(stopped())).await.map(|test| {
            assert_eq!(
                (test.status, test.attempt, test.job_id, test.finished_at),
                (RestoreStatus::Queued, 1, None, None),
                "{:?}",
                test.error
            );
        })
    };
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", silent());
    restore_tests::make_way_for(&remote(&runner), &it.world.site).await;
    waits().await?;

    Box::pin(it.sent()).await?;
    let mut added = installs(&it).await?;
    let runner = server(AGENT);
    runner.on_key("job.stop", silent());
    runner.on_key("job.start", answer("running", "starting", RUNNING));
    Box::pin(database_programs::advance(&remote(&runner), added.id)).await?;
    waits().await?;
    update!(added {
        state: ProgramState::Ready
    })
    .await?;

    // Nothing is in its way now, and what the server says about this one counts again.
    Box::pin(it.sent()).await?;
    let ended = Box::pin(it.told(stopped())).await?;
    assert_eq!((ended.id, ended.status), (test.id, RestoreStatus::Stopped));
    assert_eq!(it.count().await?, 1);
    Ok(())
}

/// The worker that follows the test asks between the stop and its answer.
#[laravel::test(app = local_storage)]
async fn a_test_that_made_way_runs_once_more_when_its_worker_is_faster(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let stopped = || answer("stopped", "restoring_data", RUNNING);
    let mut deploys = remote(&FakeRunner::new());
    deploys.runner.on_key("job.stop", stopped());
    let paused = deploys.pause("job.stop");
    let stopping = Box::pin(restore_tests::make_way_for(&deploys, &it.world.site));
    let asked = async {
        paused.started.notified().await;
        let heard = Box::pin(it.told(stopped())).await;
        paused.resume.notify_one();
        heard
    };
    let both = async { tokio::join!(stopping, Box::pin(asked)) };
    let ((), heard) = tokio::time::timeout(Duration::from_secs(20), Box::pin(both))
        .await
        .expect("the deploy goes on");
    assert_eq!(heard?.status, RestoreStatus::Queued);
    let waits = it.latest().await?;
    assert_eq!((waits.id, waits.status), (test.id, RestoreStatus::Queued));

    Box::pin(it.sent()).await?;
    let passed = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!(passed.status, RestoreStatus::Passed);
    assert_eq!(it.count().await?, 1, "once more, not twice");
    Ok(())
}

/// It ended by itself just before the stop came, whether the answer to that arrived or not.
#[laravel::test(app = local_storage)]
async fn a_test_that_passed_before_the_stop_keeps_its_result(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let passed = || answer("succeeded", "counting_rows", RESTORED);
    for reply in [passed(), FakeResponse::exit(255)] {
        Box::pin(it.due()).await?;
        Box::pin(it.sent()).await?;
        let runner = FakeRunner::new();
        runner.on_key("job.stop", reply);
        restore_tests::make_way_for(&remote(&runner), &it.world.site).await;
        let test = Box::pin(it.told(passed())).await?;
        assert_eq!((test.status, test.rows), (RestoreStatus::Passed, Some(3400)));
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_stop_reaches_the_retry_when_the_first_job_failed(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let seen = it.latest().await?;
    let refused = || failed("restoring_data", "restore_failed");
    let retry = Box::pin(it.told(refused())).await?;
    assert_eq!((retry.status, retry.attempt), (RestoreStatus::Queued, 2));

    let runner = FakeRunner::new();
    runner.on_key("job.stop", refused());
    Box::pin(restores::stop(&it.world.owner, &remote(&runner), &seen)).await?;
    assert_eq!(runner.keys(), ["job.stop"]);
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_that_failed_before_the_stop_keeps_its_reason(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    for (problem, words) in [
        ("database_setup_failed", "PostgreSQL could not prepare"),
        ("restore_failed", "PostgreSQL refused"),
    ] {
        Box::pin(it.due()).await?;
        Box::pin(it.sent()).await?;
        let runner = FakeRunner::new();
        runner.on_key("job.stop", failed("restoring_data", problem));
        let test = it.latest().await?;
        Box::pin(restores::stop(&it.world.owner, &remote(&runner), &test)).await?;
        let ended = it.latest().await?;
        assert_eq!((ended.status, ended.attempt), (RestoreStatus::NotRun, 1));
        assert!(ended.error.unwrap().contains(words));
        assert!(it.plan().await?.test_failing_since.is_none());
    }
    Ok(())
}

/// Only a newer agent knows what this end means. It is one, so the test does not run again.
#[laravel::test(app = local_storage)]
async fn a_test_with_an_unknown_end_keeps_it_when_a_deploy_comes(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let merged = || answer("merged", "counting_rows", RUNNING);
    let runner = FakeRunner::new();
    runner.on_key("job.stop", merged());
    restore_tests::make_way_for(&remote(&runner), &it.world.site).await;
    assert_ne!(it.latest().await?.status, RestoreStatus::Queued);
    let ended = Box::pin(it.told(merged())).await?;
    // It says nothing against the backup either.
    assert_eq!((ended.id, ended.status), (test.id, RestoreStatus::NotRun));
    assert!(ended.error.unwrap().contains("Update Sokmo"));
    Ok(())
}

/// A person's stop is final, also when a deploy asked first or asks later, and when no answer came.
#[laravel::test(app = local_storage)]
async fn a_test_that_a_person_stops_does_not_run_again_after_a_deploy(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let stopped = || answer("stopped", "restoring_data", RUNNING);
    let answers = |reply: FakeResponse| {
        let runner = FakeRunner::new();
        runner.on_key("job.stop", reply);
        runner
    };
    let owner = &it.world.owner;

    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let silent = answers(FakeResponse::exit(255));
    restore_tests::make_way_for(&remote(&silent), &it.world.site).await;
    let test = it.latest().await?;
    Box::pin(restores::stop(owner, &remote(&answers(stopped())), &test)).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);

    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let test = it.latest().await?;
    assert!(
        Box::pin(restores::stop(owner, &remote(&silent), &test)).await.is_err(),
        "nobody knows yet whether it stopped"
    );
    restore_tests::make_way_for(&remote(&answers(stopped())), &it.world.site).await;
    let test = Box::pin(it.told(stopped())).await?;
    assert_eq!(test.status, RestoreStatus::Stopped);
    Ok(())
}

/// The answer to a person's stop got lost, or the job is still on its way. What gives a test another try by itself
/// does not take that back.
#[laravel::test(app = local_storage)]
async fn no_automatic_try_takes_back_a_persons_stop(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let stops = async |test: &BackupRestore| {
        let silent = FakeRunner::new();
        silent.on_key("job.stop", FakeResponse::exit(255));
        let asked = Box::pin(restores::stop(&it.world.owner, &remote(&silent), test)).await;
        assert!(asked.is_err(), "nobody knows yet whether it stopped");
    };

    // PostgreSQL refuses it, which would give it a second try.
    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let stopped = it.latest().await?;
    Box::pin(stops(&stopped)).await;
    let test = Box::pin(it.told(failed("restoring_data", "restore_failed"))).await?;
    assert_eq!(
        (test.id, test.status),
        (stopped.id, RestoreStatus::Stopped),
        "{:?}",
        test.error
    );
    assert!(test.finished_at.is_some());

    // The server is busy, which would put it back in line.
    Box::pin(it.due()).await?;
    it.world.app.travel(1.minute());
    let runner = server(AGENT);
    runner.on_key(
        "job.start",
        FakeResponse::ok().stdout(r#"{"answer":"busy","running":"other"}"#),
    );
    remote(&runner).install(&it.world.app);
    let mut sends = remote(&runner);
    let paused = sends.pause("job.start");
    let resolver = Resolver::default();
    let id = it.latest().await?.id;
    let sent = Box::pin(restores::advance(&sends, &resolver, id));
    let asked = async {
        paused.started.notified().await;
        let test = it.latest().await.expect("the test");
        Box::pin(stops(&test)).await;
        paused.resume.notify_one();
    };
    let both = async { tokio::join!(sent, Box::pin(asked)) };
    let (sent, ()) = tokio::time::timeout(Duration::from_secs(20), Box::pin(both))
        .await
        .unwrap_or_else(|_| panic!("the test was not sent: {:?}", runner.keys()));
    sent?;
    let test = BackupRestore::find_or_fail(id).await?;
    assert_eq!(test.status, RestoreStatus::Stopped, "{:?}", test.error);
    Ok(())
}

/// It began in time, late in its four hours. From the moment it makes way it has as long again, but not for ever.
#[laravel::test(app = local_storage)]
async fn a_test_that_made_way_gets_its_time_again(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let runs_and_makes_way = async || {
        Box::pin(it.sent()).await?;
        let runner = FakeRunner::new();
        runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
        restore_tests::make_way_for(&remote(&runner), &it.world.site).await;
        it.latest().await.map(|test| {
            assert_eq!(test.status, RestoreStatus::Queued, "{:?}", test.error);
        })
    };
    let looks = async || {
        Box::pin(move_restores_along()).await?;
        it.latest().await
    };
    let says_so = |test: &BackupRestore| {
        assert_eq!(test.status, RestoreStatus::NotRun);
        let why = test.error.as_deref().unwrap_or_default();
        assert!(why.starts_with("It made way for other work"), "{why}");
    };

    Box::pin(it.due()).await?;
    it.world.app.travel(235.minutes());
    Box::pin(runs_and_makes_way()).await?;
    it.world.app.travel(3.hours());
    let test = Box::pin(looks()).await?;
    assert_eq!(test.status, RestoreStatus::Queued, "{:?}", test.error);
    it.world.app.travel(61.minutes());
    says_so(&Box::pin(looks()).await?);

    // Something goes first every three hours. After a day it is over, and the next night has its own test.
    let test = Box::pin(it.due()).await?;
    for _ in 0..8 {
        Box::pin(runs_and_makes_way()).await?;
        it.world.app.travel(3.hours());
    }
    let late = Box::pin(looks()).await?;
    assert_eq!(late.id, test.id);
    says_so(&late);
    assert!(it.plan().await?.next_test_at.unwrap() < laravel::now().plus(25.hours()).timestamp());
    Ok(())
}

/// One server gives no answer. The test on the other one still makes way.
#[laravel::test(app = local_storage)]
async fn one_test_that_cannot_be_stopped_does_not_keep_the_others(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let first = it.latest().await?;
    let job = laravel::str::uuid7();
    // A site has one test at a time.
    let neighbour = site(&it.world.team).await?;
    let other = create!(BackupRestore {
        team_id: first.team_id,
        backup_id: first.backup_id,
        site_id: Some(neighbour.id),
        server_id: first.server_id,
        site_name: &first.site_name,
        domain: &first.domain,
        database_name: &first.database_name,
        actor: "The schedule",
        purpose: RestorePurpose::WeeklyTest,
        status: RestoreStatus::Restoring,
        backup_at: first.backup_at,
        backup_bytes: first.backup_bytes,
        restored_name: "",
        job_id: Some(job),
        sent_at: first.sent_at,
    })
    .await?;
    let runner = FakeRunner::new();
    // The one that is asked first gives no answer, whichever that is.
    let silent = OnceLock::new();
    runner.on(
        move |command| command.key == "job.stop" && *silent.get_or_init(|| command.script.clone()) == command.script,
        FakeResponse::exit(255),
    );
    for job in [first.job_id.unwrap(), job].map(|job| job.to_string()) {
        let mut stopped = answer("stopped", "restoring_data", RUNNING);
        for line in &mut stopped.output {
            line.text = line.text.replace("JOB", &job);
        }
        runner.on(
            move |command| command.key == "job.stop" && command.script.contains(&job),
            stopped,
        );
    }
    let made_way = restore_tests::make_way(&remote(&runner), &[it.world.site.server_id]).await;
    assert!(made_way.is_err(), "whoever asked hears of the first one");
    let history = runner.history();
    let asked = |job: Uuid| {
        let job = job.to_string();
        history
            .iter()
            .position(|command| command.key == "job.stop" && command.script.contains(&job))
            .expect("both were asked")
    };
    let first_asked = asked(first.job_id.unwrap()) < asked(job);
    let status = async |id: u64| BackupRestore::find_or_fail(id).await.map(|test| test.status);
    let (silent, stopped) = if first_asked {
        (first.id, other.id)
    } else {
        (other.id, first.id)
    };
    assert_eq!(status(silent).await?, RestoreStatus::Restoring);
    assert_eq!(status(stopped).await?, RestoreStatus::Queued);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_unfamiliar_test_cannot_make_way_for_an_installation(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let id = i64::try_from(Box::pin(it.due()).await?.id)?;
    Box::pin(it.sent()).await?;
    for (status, stopping) in [("new_status", None), ("restoring", Some("new_cause"))] {
        laravel::db::query!("UPDATE backup_restores SET status = {status}, stopping = {stopping} WHERE id = {id}")
            .update()
            .await?;
        assert!(Box::pin(installs(&it)).await.is_err());
    }
    laravel::db::query!("UPDATE backup_restores SET stopping = NULL WHERE id = {id}")
        .update()
        .await?;
    Box::pin(installs(&it)).await?;
    Ok(())
}

/// Installs MySQL on the server of the site.
async fn installs(it: &Tests) -> laravel::Result<ServerDatabase> {
    let mut machine = Server::find_or_fail(it.world.site.server_id).await?;
    update!(machine { agent_version: AGENT }).await?;
    Box::pin(database_programs::install(&it.world.owner, &machine, "mysql", "9.7")).await?;
    ServerDatabase::query().first_or_fail().await
}

#[laravel::test(app = local_storage)]
async fn an_installation_of_a_database_stops_a_test_and_it_runs_later(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let mut added = installs(&it).await?;

    let runner = server(AGENT);
    runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
    runner.on_key("job.start", answer("running", "starting", RUNNING));
    Box::pin(database_programs::advance(&remote(&runner), added.id)).await?;
    let keys: Vec<_> = runner.history().iter().map(|command| command.key.clone()).collect();
    let place = |key: &str| keys.iter().position(|sent| sent == key);
    assert!(
        place("job.stop").is_some() && place("job.stop") < place("job.start"),
        "{keys:?}"
    );
    let stopped = BackupRestore::find_or_fail(test.id).await?;
    assert_eq!((stopped.status, stopped.attempt), (RestoreStatus::Queued, 1));

    // Neither the test nor a person's restore begins before the server has the program.
    let waiting = server(AGENT);
    Box::pin(it.advance(&waiting)).await?;
    let restore = it
        .world
        .app
        .post(format!("/backups/{}/restore", it.backup.public_id))
        .acting_as(&it.world.owner)
        .json(json!({}));
    Box::pin(restore.into_future()).await.assert_redirect();
    let restore = Box::pin(it.advance(&waiting)).await?;
    assert_eq!(
        (restore.purpose, restore.status),
        (RestorePurpose::Keep, RestoreStatus::Queued),
        "{:?}",
        restore.error
    );
    assert!(waiting.history().is_empty());
    restore.delete().await?;
    update!(added {
        state: ProgramState::Ready
    })
    .await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

/// The test was on its way when somebody asked for the program, so the installation could not stop it.
#[laravel::test(app = local_storage)]
async fn a_test_that_arrives_beside_an_installation_ends_there(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    it.world.app.travel(1.minute());
    let mut arrives = remote(&server(AGENT));
    arrives
        .runner
        .on_key("job.start", answer("running", "reading_backup", RUNNING));
    arrives
        .runner
        .on_key("job.stop", answer("stopped", "reading_backup", RUNNING));
    let runner = arrives.runner.clone();
    remote(&runner).install(&it.world.app);
    let paused = arrives.pause("job.start");
    let resolver = Resolver::default();
    let sending = Box::pin(restores::advance(&arrives, &resolver, test.id));
    let asked = async {
        paused.started.notified().await;
        let added = Box::pin(installs(&it)).await;
        paused.resume.notify_one();
        added
    };
    let both = async { tokio::join!(sending, Box::pin(asked)) };
    let (sent, added) = tokio::time::timeout(Duration::from_secs(20), Box::pin(both))
        .await
        .unwrap_or_else(|_| panic!("the test was not sent: {:?}", runner.keys()));
    sent?;
    added?;
    let keys: Vec<_> = runner.history().iter().map(|command| command.key.clone()).collect();
    assert_eq!(keys.last().map(String::as_str), Some("job.stop"), "{keys:?}");
    assert_eq!(
        BackupRestore::find_or_fail(test.id).await?.status,
        RestoreStatus::Queued
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_or_a_deploy_stops_a_test_and_it_runs_later(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let test = Box::pin(it.due()).await?;
    let request = Box::pin(it.sent()).await?;

    // A deploy on the same server.
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
    restore_tests::make_way_for(&remote(&runner), &it.world.site).await;
    assert_eq!(runner.history().len(), 1, "one stop for one server");
    let stopped = BackupRestore::find_or_fail(test.id).await?;
    assert_eq!((stopped.status, stopped.attempt), (RestoreStatus::Queued, 1));
    let later = Box::pin(it.sent()).await?;
    assert_ne!(later.id, request.id);

    // A person's restore. The page of the site shows both.
    it.world
        .app
        .post(format!("/backups/{}/restore", it.backup.public_id))
        .acting_as(&it.world.owner)
        .json(json!({}))
        .await
        .assert_redirect();
    let restore = it.latest().await?;
    assert_eq!(restore.purpose, RestorePurpose::Keep);
    it.world.app.travel(1.minute());
    let runner = server(AGENT);
    runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    let restore = Box::pin(it.advance(&runner)).await?;
    assert_eq!(restore.status, RestoreStatus::Restoring, "{:?}", restore.error);
    let keys: Vec<_> = runner.history().iter().map(|command| command.key.clone()).collect();
    assert_eq!(keys.first().map(String::as_str), Some("job.stop"), "{keys:?}");
    assert_eq!(
        BackupRestore::find_or_fail(test.id).await?.status,
        RestoreStatus::Queued
    );
    let waiting = server(AGENT);
    Box::pin(restores::advance(&remote(&waiting), &Resolver::default(), test.id)).await?;
    assert!(waiting.history().is_empty(), "it waits for the restore");

    // The person's restore of the newest backup is this week's test, but the one in line still ends.
    let ready = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!((ready.status, ready.seconds), (RestoreStatus::Ready, Some(48)));
    assert_eq!(it.page().await["tests"]["passed"]["seconds"], 48);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_change_of_the_php_version_stops_a_test(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    let (mut other, _) = support::site_with_releases(&it.world.team, 1).await?;
    update!(other {
        server_id: it.world.site.server_id,
        setup_status: SetupStatus::Ok,
        runtime: Runtime::Php,
        php_version: "8.4",
    })
    .await?;
    let mut machine = Server::find_or_fail(other.server_id).await?;
    update!(machine { agent_version: AGENT }).await?;
    Box::pin(it.sent()).await?;

    it.world
        .app
        .put(format!("/sites/{}/php-version", other.public_id))
        .acting_as(&it.world.owner)
        .json(json!({ "version": "8.5" }))
        .await
        .assert_redirect();
    let change = SitePhpChange::query().first_or_fail().await?;
    let runner = server(AGENT);
    runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
    runner.on_key("job.start", answer("running", "starting", RUNNING));
    Box::pin(php_versions::advance(&remote(&runner), change.id)).await?;
    let keys: Vec<_> = runner.history().iter().map(|command| command.key.clone()).collect();
    let place = |key: &str| keys.iter().position(|sent| sent == key);
    assert!(
        place("job.stop").is_some() && place("job.stop") < place("job.start"),
        "{keys:?}"
    );
    // It waits until the change is over.
    let waiting = server(AGENT);
    let test = Box::pin(it.advance(&waiting)).await?;
    assert_eq!(test.status, RestoreStatus::Queued);
    assert!(waiting.history().is_empty());
    let mut change = SitePhpChange::find_or_fail(change.id).await?;
    update!(change {
        state: PhpChangeState::Done
    })
    .await?;
    Box::pin(it.sent()).await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_restore_by_a_person_counts_only_for_the_newest_backup(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let restore = async |backup: &Backup| -> laravel::Result<()> {
        it.world.app.travel(1.minute());
        it.world
            .app
            .post(format!("/backups/{}/restore", backup.public_id))
            .acting_as(&it.world.owner)
            .json(json!({}))
            .await
            .assert_redirect();
        Box::pin(it.sent()).await?;
        let mut ready = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
        assert_eq!(ready.status, RestoreStatus::Ready);
        update!(ready {
            status: RestoreStatus::Removed,
            finished_at: Some(laravel::now().timestamp())
        })
        .await?;
        Ok(())
    };
    it.world.app.travel(1.hour());
    let (newer, _) = Box::pin(it.world.finished()).await?;
    let near = laravel::now().plus(1.day()).timestamp();
    let mut plan = it.plan().await?;
    update!(plan {
        next_test_at: Some(near),
        test_failing_since: Some(near)
    })
    .await?;

    restore(&it.backup).await?;
    let plan = it.plan().await?;
    assert_eq!((plan.next_test_at, plan.test_failing_since), (Some(near), Some(near)));
    assert!(Backup::find_or_fail(it.backup.id).await?.restore_tested_at.is_some());

    restore(&newer).await?;
    let plan = it.plan().await?;
    assert!(plan.next_test_at.unwrap() > near.plus(1.day()));
    assert_eq!(plan.test_failing_since, None);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_backup_with_the_newest_data_is_tested(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    // It began before the other one, and storage had it later.
    let (late, _) = Box::pin(it.world.finished()).await?;
    let began = it.backup.started_at.unwrap();
    update!(Backup::query().filter(Backup::id.eq(late.id)) {
        started_at: Some(began.minus(6.hours())),
        finished_at: Some(began.plus(6.hours())),
    })
    .await?;
    it.only_weekly().await?;
    let test = Box::pin(it.due()).await?;
    assert_eq!((test.backup_id, test.backup_at), (Some(it.backup.id), began));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_does_not_begin_after_its_night(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    // The queue is stopped. The scheduler says so without it.
    let test = Box::pin(it.due()).await?;
    it.world.app.travel(3.hours());
    Box::pin(move_restores_along()).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Queued);
    it.world.app.travel(61.minutes());
    Box::pin(move_restores_along()).await?;
    let late = BackupRestore::find_or_fail(test.id).await?;
    assert_eq!(late.status, RestoreStatus::NotRun);
    assert!(late.error.unwrap().contains("4 hours"));

    // The whole panel was down when a test was due: it waits for the next night.
    let due = it.plan().await?.next_test_at.unwrap();
    it.world.app.travel_to(due.plus(6.hours()));
    Box::pin(move_restores_along()).await?;
    assert_eq!(it.count().await?, 1);
    let next = it.plan().await?.next_test_at.unwrap();
    assert_eq!(next, due.plus(24.hours()));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn two_delays_of_a_night_count_together(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    // The panel comes back three hours late, which is in time.
    let due = it.plan().await?.next_test_at.unwrap();
    it.world.app.travel_to(due.plus(3.hours()));
    Box::pin(move_restores_along()).await?;
    let test = it.latest().await?;
    assert_eq!(test.status, RestoreStatus::Queued);
    // The server is free only two hours after that.
    it.world.app.travel_to(due.plus(5.hours()));
    let runner = server(AGENT);
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    let late = Box::pin(it.advance(&runner)).await?;
    assert_eq!(late.status, RestoreStatus::NotRun);
    assert!(runner.keys().is_empty());
    assert_eq!(it.plan().await?.next_test_at.unwrap(), due.plus(24.hours()));

    // One that a person asks for has no planned time.
    Box::pin(it.now(&it.world.owner)).await.assert_redirect();
    it.world.app.travel(3.hours());
    let runner = server(AGENT);
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    assert_eq!(Box::pin(it.advance(&runner)).await?.status, RestoreStatus::Restoring);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_that_a_gone_worker_took_goes_with_the_schedule(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let mut test = Box::pin(it.due()).await?;
    update!(test {
        claimed_at: Some(laravel::now().timestamp())
    })
    .await?;
    for every in ["off", "daily"] {
        it.schedule(every).await.assert_redirect();
    }
    // The new schedule has a first copy to make. This is about the test.
    Backup::query().filter(Backup::first.eq(true)).delete().await?;
    it.world.app.travel(32.minutes());
    let runner = server(AGENT);
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    let stopped = Box::pin(it.advance(&runner)).await?;
    assert_eq!(stopped.status, RestoreStatus::Stopped);
    assert_eq!(stopped.error.as_deref(), Some("The schedule was turned off."));
    assert!(runner.keys().is_empty());

    // A person can still test without a schedule.
    Box::pin(it.now(&it.world.owner)).await.assert_redirect();
    let runner = server(AGENT);
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    assert_eq!(Box::pin(it.advance(&runner)).await?.status, RestoreStatus::Restoring);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_that_a_worker_prepares_still_looks_at_the_schedule_and_the_time(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    for off in [false, true] {
        let test = Box::pin(it.due()).await?;
        let due = test.planned_at.unwrap();
        let runner = server(AGENT);
        runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
        remote(&runner).install(&it.world.app);
        let mut slow = remote(&runner);
        let pause = slow.pause("agent.version");
        let resolver = Resolver::default();
        if !off {
            it.world.app.travel_to(due.plus(3.hours()).plus(59.minutes()));
        }
        let meanwhile = async {
            pause.started.notified().await;
            if off {
                it.schedule("off").await.assert_redirect();
            } else {
                it.world.app.travel(5.minutes());
            }
            pause.resume.notify_one();
        };
        let (more, ()) = tokio::join!(
            Box::pin(restores::advance(&slow, &resolver, test.id)),
            Box::pin(meanwhile)
        );
        assert!(!more?);
        assert!(!runner.keys().contains(&"job.start".to_owned()), "{:?}", runner.keys());
        let ended = BackupRestore::find_or_fail(test.id).await?;
        if off {
            assert_eq!(ended.status, RestoreStatus::Stopped);
            assert_eq!(ended.error.as_deref(), Some("The schedule was turned off."));
        } else {
            assert_eq!(ended.status, RestoreStatus::NotRun);
            let why = ended.error.unwrap();
            assert!(why.starts_with("It could not start within 4 hours"), "{why}");
            assert_eq!(it.plan().await?.next_test_at.unwrap(), due.plus(24.hours()));
        }
    }
    Ok(())
}

#[path = "../../database/migrations/2026_12_24_000544_remember_planned_tests_and_due_alerts.rs"]
mod planned_tests;

const BEFORE: [&str; 2] = [
    "ALTER TABLE backup_restores DROP COLUMN planned_at",
    "DROP TABLE owed_notices",
];

#[laravel::test(app = local_storage)]
async fn a_test_from_before_the_upgrade_keeps_its_time(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let due = it.plan().await?.next_test_at.unwrap();
    it.world.app.travel_to(due.plus(3.hours()));
    Box::pin(move_restores_along()).await?;
    for (purpose, planned) in [(RestorePurpose::WeeklyTest, Some(due)), (RestorePurpose::TestNow, None)] {
        let mut test = it.latest().await?;
        update!(test { purpose }).await?;
        laravel::db::transaction(async |tx| {
            for sql in BEFORE {
                tx.query(sql).statement().await?;
            }
            planned_tests::migrate(tx).await
        })
        .await?;
        assert_eq!(it.latest().await?.planned_at, planned);
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn no_test_without_a_schedule_or_a_backup(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    // A plan from before there were tests gets a time first.
    let mut plan = it.plan().await?;
    update!(plan {
        next_test_at: None::<Timestamp>
    })
    .await?;
    Box::pin(move_restores_along()).await?;
    assert!(it.plan().await?.next_test_at.unwrap() > laravel::now().timestamp());
    assert_eq!(it.count().await?, 0);

    let test = Box::pin(it.due()).await?;
    it.schedule("off").await.assert_redirect();
    assert_eq!(
        BackupRestore::find_or_fail(test.id).await?.status,
        RestoreStatus::Stopped
    );
    it.world.app.travel(30.days());
    Box::pin(move_restores_along()).await?;
    assert_eq!(it.count().await?, 1);

    it.schedule("daily").await.assert_redirect();
    Backup::query().delete().await?;
    let due = it.plan().await?.next_test_at.unwrap();
    it.world.app.travel_to(due.plus(1.minute()));
    Box::pin(move_restores_along()).await?;
    assert_eq!(it.count().await?, 1);
    assert_eq!(it.plan().await?.next_test_at.unwrap(), due.plus(24.hours()));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_deployer_can_test_now_and_stop_it(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    let member = async |role| User::factory().recycle(&it.world.team).with_role(role).create().await;
    let viewer = member(TeamRole::Viewer).await?;
    let deployer = member(TeamRole::Deployer).await?;
    let (stranger, _) = support::owner().await?;
    it.now(&viewer).await.assert_forbidden();
    it.now(&stranger).await.assert_not_found();
    it.now(&deployer).await.assert_redirect();
    it.world.queue.assert_pushed::<MoveRestore>();
    it.now(&deployer).await.assert_status(422).assert_invalid(&["test"]);
    let test = it.latest().await?;
    assert_eq!(
        (test.purpose, test.actor),
        (RestorePurpose::TestNow, deployer.name.clone())
    );

    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
    remote(&runner).install(&it.world.app);
    let stop = async |user: &User| {
        let request = it
            .world
            .app
            .delete(format!("/restores/{}/run", test.public_id))
            .acting_as(user)
            .json(json!({}));
        Box::pin(request.into_future()).await
    };
    stop(&viewer).await.assert_forbidden();
    stop(&deployer).await.assert_redirect();
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);

    // A week's test counts from here, and the Diary has what a person asked for.
    it.now(&deployer).await.assert_redirect();
    Box::pin(it.sent()).await?;
    let before = it.plan().await?.next_test_at.unwrap();
    let test = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!(test.status, RestoreStatus::Passed);
    assert!(it.plan().await?.next_test_at.unwrap() >= before);
    let diary = diary().await?;
    assert_eq!(
        diary[diary.len() - 2..],
        ["restore.test succeeded", "restore.tested succeeded"]
    );

    // Without a backup there is nothing to test. A server without the agent has its own answer.
    let mut server = Server::find_or_fail(it.world.site.server_id).await?;
    update!(server { ssh_user: "root" }).await?;
    it.now(&deployer).await.assert_status(422).assert_invalid(&["test"]);
    Backup::query().delete().await?;
    it.now(&deployer).await.assert_status(422).assert_invalid(&["test"]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn three_weeks_without_a_test_are_said(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.ends(answer("succeeded", "counting_rows", RESTORED))).await?;
    for _ in 0..3 {
        assert_eq!(it.page().await["tests"]["overdue"], false);
        let test = Box::pin(it.ends(failed("reading_backup", "disk_space"))).await?;
        assert_eq!(test.status, RestoreStatus::Skipped);
    }
    let tests = it.page().await["tests"].clone();
    assert_eq!(tests["overdue"], true);
    assert_eq!(tests["last"]["status"], "skipped");
    // Without any test the time counts from the day the schedule was turned on.
    let plan = BackupPlan::query().filter(BackupPlan::site_id.eq(it.world.site.id));
    let turned_on = |days: i64| Some(laravel::now().minus(days.days()).timestamp());
    update!(plan.clone() {
        turned_on_at: turned_on(20)
    })
    .await?;
    assert_eq!(it.page().await["tests"]["overdue"], false);
    BackupRestore::query().delete().await?;
    assert_eq!(it.page().await["tests"]["overdue"], false);
    update!(plan {
        turned_on_at: turned_on(22)
    })
    .await?;
    assert_eq!(it.page().await["tests"]["overdue"], true);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn old_tests_go_and_the_last_good_one_stays(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.ends(answer("succeeded", "counting_rows", RESTORED))).await?;
    let passed = it.latest().await?.id;
    for _ in 0..3 {
        Box::pin(it.ends(failed("reading_backup", "disk_space"))).await?;
    }
    let tests = it.page().await["tests"].clone();
    let states: Vec<_> = tests["weeks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|week| week["state"].clone())
        .collect();
    assert_eq!(states, ["passed", "skipped", "skipped", "skipped"]);

    // After 90 days only the last one that passed is left, and the page still knows it.
    it.world.app.travel(91.days());
    retention::delete_old_history().await?;
    let left = BackupRestore::query().pluck(BackupRestore::id).await?;
    assert_eq!(left, [passed]);
    assert_eq!(it.page().await["tests"]["passed"]["seconds"], 48);
    assert_eq!(it.page().await["tests"]["weeks"], json!([]));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_site_that_is_removed_takes_its_test_along(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", answer("stopped", "restoring_data", RUNNING));
    Box::pin(restores::stop_for_removal(&remote(&runner), &it.world.site)).await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::Stopped);
    // Its server is free again.
    let backup = it.world.request().await?;
    assert!(it.world.start(&backup).await?.1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_of_mysql_is_tested_too_unless_the_server_is_older(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-22T12:00:00Z"));
    let world = Box::pin(World::ready(app)).await?;
    in_mysql(&world, "8.4").await?;
    let asked = world.request().await?;
    let runner = server(AGENT);
    runner.on_key("job.start", job(&asked, "running", 0, "null"));
    world.start_on(&runner, &asked).await?;
    let file = work(&upload(&runner), &dump());
    let asked = Backup::find_or_fail(asked.id).await?;
    let (mut backup, _) = world
        .follow(&asked, mysql_job(&asked, file.len(), "8.4.2", "[]"))
        .await?;
    let it = Tests {
        job: Mutex::default(),
        world,
        backup: backup.clone(),
    };
    it.schedule("daily").await.assert_redirect();
    it.only_weekly().await?;

    let test = Box::pin(it.due()).await?;
    assert_eq!(test.status, RestoreStatus::Queued);
    it.world.app.travel(1.minute());
    let runner = server(AGENT);
    runner.on_key(
        "site.database.status",
        FakeResponse::ok()
            .stdout(r#"{"version":8,"release":"8.4","bytes":2048,"connections":1,"tables":2,"largest":[]}"#),
    );
    runner.on_key("job.start", answer("running", "reading_backup", RUNNING));
    let test = Box::pin(it.advance(&runner)).await?;
    assert_eq!(test.status, RestoreStatus::Restoring, "{:?}", test.error);
    assert!(matches!(
        sent_request(&runner).work,
        JobWork::RestoreDatabase { database, keep_as: None, .. } if database.kind == DatabaseKind::Mysql
    ));
    let test = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!(test.status, RestoreStatus::Passed);

    // One of a newer version is not offered, and the schedule leaves it out.
    update!(backup {
        database_release: Some("9.7.4")
    })
    .await?;
    let page = it.page().await;
    let refused = page["tests"]["refused"].as_str().unwrap().to_owned();
    assert!(refused.contains("newer MySQL"), "{refused}");
    it.world.app.travel(1.minute());
    it.now(&it.world.owner)
        .await
        .assert_status(422)
        .assert_invalid(&["test"]);
    let before = it.count().await?;
    let next = it.plan().await?.next_test_at.unwrap();
    it.world.app.travel_to(next.plus(30.seconds()));
    Box::pin(move_restores_along()).await?;
    assert_eq!(it.count().await?, before);
    assert!(it.plan().await?.next_test_at.unwrap() > next);
    Ok(())
}

/// The agent that restores MySQL has no word for MariaDB yet.
#[laravel::test(app = local_storage)]
async fn a_test_of_mariadb_needs_an_agent_that_knows_it(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-22T12:00:00Z"));
    let world = Box::pin(World::ready(app)).await?;
    in_program(&world, "mariadb", "11.8").await?;
    let asked = world.request().await?;
    let runner = server("0.17.0");
    runner.on_key("job.start", job(&asked, "running", 0, "null"));
    world.start_on(&runner, &asked).await?;
    let file = work(&upload(&runner), &dump());
    let asked = Backup::find_or_fail(asked.id).await?;
    let (backup, _) = world
        .follow(&asked, program_job(&asked, "mariadb", file.len(), "11.8.4", "[]"))
        .await?;
    let it = Tests {
        job: Mutex::default(),
        world,
        backup,
    };
    it.now(&it.world.owner).await.assert_redirect();
    let runner = server("0.16.0");
    let test = Box::pin(it.advance(&runner)).await?;
    let error = test.error.unwrap_or_default();
    assert!(error.contains("sokmo-agent 0.17.0"), "{error}");
    let asked = runner.history();
    assert!(!asked.iter().any(|command| command.key == "site.database.status"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_still_waits_for_cleanup_after_a_day(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    Box::pin(it.due()).await?;
    Box::pin(it.sent()).await?;
    it.world.app.travel(25.hours());
    for kind in DatabaseKind::ALL {
        let reason = sokmo_engine::job::JobProblem::RestoreCleanup.message_for(kind);
        let waiting = Box::pin(it.told(FakeResponse::exit(1).stderr(reason))).await?;
        assert_eq!(waiting.status, RestoreStatus::Restoring);
        assert!(waiting.finished_at.is_none());
        let note = waiting.error.unwrap();
        assert!(
            note.contains(kind.name()) && note.contains("clean up") && note.contains("keeps asking"),
            "{note}"
        );
    }
    let done = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert_eq!(done.status, RestoreStatus::Passed);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn weekly_database_problems_leave_the_copy_untested_until_next_night(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    it.channel().await?;
    for (step, problem, words) in [
        (
            "restoring_data",
            "database_setup_failed",
            "PostgreSQL could not prepare",
        ),
        ("starting", "database_unavailable", "PostgreSQL did not answer"),
        ("starting", "database_missing", "Put the backup back by hand"),
        ("restoring_data", "database_unreadable", "PostgreSQL could not read"),
    ] {
        let test = Box::pin(it.ends(failed(step, problem))).await?;
        assert_eq!(test.status, RestoreStatus::NotRun);
        assert!(test.error.as_deref().unwrap().contains(words));
        assert!(test.ready_at.is_none());
        assert!(Backup::find_or_fail(it.backup.id).await?.restore_tested_at.is_none());
        let plan = it.plan().await?;
        assert!(plan.test_failing_since.is_none());
        let wait = plan.next_test_at.unwrap().duration_since(laravel::now().timestamp());
        assert!(wait.as_hours() > 0 && wait.as_hours() < 25);
        restore_tests::tell().await?;
        assert!(messages().await?.is_empty());
        let page = Box::pin(it.page()).await;
        assert!(page["tests"]["passed"].is_null() && page["tests"]["failed"].is_null());
        assert_eq!(page["tests"]["last"]["status"], "not_run");
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_weekly_test_checks_the_program_when_the_live_read_fails(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Tests::new(app)).await?;
    for (state, words) in [
        (
            Some("running"),
            "PostgreSQL is running but is not accepting connections",
        ),
        (Some("stopped"), "PostgreSQL is not running"),
        (Some("failed"), "PostgreSQL is not running"),
        (None, "PostgreSQL did not answer"),
    ] {
        Box::pin(it.due()).await?;
        let runner = FakeRunner::new();
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"),
        );
        runner.on_key("site.database.status", FakeResponse::exit(1));
        runner.on_key("database.exists", FakeResponse::exit(1));
        runner.on_key(
            "database.answers",
            FakeResponse::ok().stdout(
                json!({
                    "uptime":1,"programs":[{"kind":"postgresql","answers":false,"state":state}]
                })
                .to_string(),
            ),
        );
        let test = Box::pin(it.advance(&runner)).await?;
        assert_eq!(test.status, RestoreStatus::NotRun);
        let reason = test.error.unwrap();
        assert!(reason.contains(words), "{reason}");
        assert!(!reason.contains("Start it"), "{reason}");
        let host = Server::find_or_fail(it.world.site.server_id).await?;
        let page = Box::pin(it.page()).await;
        assert_eq!(page["tests"]["last"]["help"], json!({"server":host.public_id}));
        assert!(sent_job(&runner).is_none());
    }
    Ok(())
}
