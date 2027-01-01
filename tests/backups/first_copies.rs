//! The first copy after a schedule is turned on: it starts at once, its restore test follows by itself,
//! and the pages show both.

use crate::support::backups::*;
use crate::support::lost_answers::{app_that_loses_answers, ready};
use crate::support::s3::{self, local_storage};
use app::actions::retention::delete_old_history;
use app::actions::{backup_plans, backups, restore_tests, restores};
use app::jobs::{MoveRestore, StartBackup};
use app::models::{
    Backup, BackupPlan, BackupRestore, BackupStatus, BackupTrigger, ProgramState, RestorePurpose, RestoreStatus,
    Server, ServerDatabase, Site, StopCause, StorageConnection, StorageKeys,
};
use app::services::public_http::Resolver;
use laravel::model::update;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use sokmo_engine::{FakeResponse, FakeRunner};

const AGENT: &str = "0.15.0";

/// Noon in UTC and the evening in Kuala Lumpur: far from every night run.
async fn world(app: Application) -> laravel::Result<World> {
    app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>().expect("a timestamp"));
    Box::pin(World::ready(app)).await
}

async fn turn(world: &World, sites: &[&Site], every: &str) -> laravel::testing::TestResponse {
    let ids: Vec<Uuid> = sites.iter().map(|site| site.public_id).collect();
    let request = world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .header("cookie", "sokmo_timezone=Asia%2FKuala_Lumpur")
        .json(json!({
            "sites": ids, "every": every, "keep_days": 14, "storage": world.connection.public_id,
        }));
    Box::pin(request.into_future()).await
}

async fn on(world: &World, sites: &[&Site]) -> laravel::Result<()> {
    turn(world, sites, "daily").await.assert_redirect();
    Ok(())
}

/// Another site on the server of the first one.
async fn neighbour(world: &World) -> laravel::Result<Site> {
    let mut site = site(&world.team).await?;
    update!(site {
        server_id: world.site.server_id
    })
    .await?;
    Ok(site)
}

async fn plan(site: &Site) -> laravel::Result<BackupPlan> {
    BackupPlan::query()
        .filter(BackupPlan::site_id.eq(site.id))
        .first_or_fail()
        .await
}

async fn backups_of(site: &Site) -> laravel::Result<Vec<Backup>> {
    Backup::query()
        .filter(Backup::site_id.eq(site.id))
        .order_by(Backup::id)
        .get()
        .await
}

async fn tests() -> laravel::Result<Vec<BackupRestore>> {
    BackupRestore::query().order_by(BackupRestore::id).get().await
}

async fn succeed(world: &World, backup: &Backup) -> laravel::Result<Backup> {
    let runner = server(AGENT);
    runner.on_key("job.start", job(backup, "running", 0, "null"));
    assert!(Box::pin(world.start_on(&runner, backup)).await?, "it did not start");
    let file = work(&upload(&runner), b"a small dump");
    let backup = Backup::find_or_fail(backup.id).await?;
    let done = job(&backup, "succeeded", file.len(), "null");
    let (backup, _) = Box::pin(world.follow(&backup, done)).await?;
    assert_eq!(backup.status, BackupStatus::Succeeded, "{:?}", backup.error);
    Ok(backup)
}

async fn fail(world: &World, backup: &Backup) -> laravel::Result<Backup> {
    let (_, started) = Box::pin(world.start(backup)).await?;
    assert!(started, "it did not start");
    let backup = Backup::find_or_fail(backup.id).await?;
    let bad = job(&backup, "failed", 1, "\"dump_failed\"");
    let (backup, _) = Box::pin(world.follow(&backup, bad)).await?;
    assert_eq!(backup.status, BackupStatus::Failed);
    Ok(backup)
}

/// What the server says about the job of a test. It worked for 48 seconds.
fn answer(state: &str, step: &str, more: &str) -> FakeResponse {
    let finished = if state == "running" { "null" } else { "148" };
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"JOB","kind":"restore_database","state":"{state}","step":"{step}","started_at":100,"updated_at":148,"finished_at":{finished},"bytes":4096,"postgres":18{more}}}"#
    ))
}

/// Sends a test to its server. Returns the number of its job, or nothing when it still waits.
async fn send(world: &World, test: &BackupRestore) -> laravel::Result<Option<String>> {
    let runner = server(AGENT);
    runner.on_key("job.start", answer("running", "reading_backup", r#","problem":null"#));
    remote(&runner).install(&world.app);
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    Ok(sent_job(&runner))
}

/// Runs a test to its end.
async fn ends(world: &World, test: &BackupRestore, end: FakeResponse) -> laravel::Result<BackupRestore> {
    let job = Box::pin(send(world, test)).await?.expect("the test was sent");
    let runner = FakeRunner::new();
    knows_only(&runner, &job, end);
    remote(&runner).install(&world.app);
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    BackupRestore::find_or_fail(test.id).await
}

fn every_table() -> FakeResponse {
    let more = r#","problem":null,"restored":{"tables":34,"rows":81204,"bytes":9000000}"#;
    answer("succeeded", "counting_rows", more)
}

async fn page(world: &World, url: &str) -> laravel::testing::TestResponse {
    let request = world.app.get(url).acting_as(&world.owner);
    let page = Box::pin(request.into_future()).await;
    page.assert_ok();
    page
}

async fn tab(world: &World) -> serde_json::Value {
    let page = page(world, &format!("/sites/{}/backups", world.site.public_id)).await;
    page.assert_inertia()
        .prop("backups")
        .cloned()
        .expect("the tab has its backups")
}

/// The first copy of each site on the team's page, by name.
async fn firsts(world: &World) -> Vec<(String, serde_json::Value)> {
    let page = page(world, "/backups").await;
    let sites = page
        .assert_inertia()
        .prop("sites")
        .cloned()
        .expect("the page has its sites");
    let mut firsts: Vec<_> = sites
        .as_array()
        .unwrap()
        .iter()
        .map(|site| (site["name"].as_str().unwrap().to_owned(), site["first"].clone()))
        .collect();
    firsts.sort_by(|a, b| a.0.cmp(&b.0));
    firsts
}

#[laravel::test(app = local_storage)]
async fn turning_it_on_makes_the_first_copy_at_once(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let saved = turn(&world, &[&world.site], "daily").await;
    saved.assert_redirect();
    let shown = world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .with_cookies_from(&saved)
        .await;
    shown.assert_inertia().flash(
        "success",
        format!(
            "Backing up {} every day. Backups stay for 14 days. The first copy starts now.",
            world.site.domain
        ),
    );

    let copies = backups_of(&world.site).await?;
    let [copy] = copies.as_slice() else {
        panic!("{} copies", copies.len());
    };
    assert_eq!(
        (copy.status, copy.trigger, copy.first, copy.storage_connection_id),
        (
            BackupStatus::Queued,
            BackupTrigger::Schedule,
            true,
            Some(world.connection.id)
        )
    );
    world.queue.assert_pushed_times::<StartBackup>(1);

    // The same choice again, or another number of days, is no new beginning.
    on(&world, &[&world.site]).await?;
    assert_eq!(backups_of(&world.site).await?.len(), 1);
    // The night still has its own run.
    assert!(plan(&world.site).await?.next_run_at.unwrap() > laravel::now().timestamp());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_restore_test_of_the_first_copy_follows_by_itself(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let first = succeed(&world, &world.latest().await?).await?;

    let queued = tests().await?;
    let [test] = queued.as_slice() else {
        panic!("{} tests", queued.len());
    };
    assert_eq!(
        (test.purpose, test.status, test.backup_id),
        (RestorePurpose::WeeklyTest, RestoreStatus::Queued, Some(first.id))
    );
    world.queue.assert_not_pushed::<MoveRestore>();
    backups::go_on(world.site.server_id).await?;
    world.queue.assert_pushed_times::<MoveRestore>(1);
    let shown = tab(&world).await;
    assert_eq!(shown["rows"][0]["first"], true);
    assert_eq!(shown["tests"]["running"]["waiting"], true);

    let test = ends(&world, test, every_table()).await?;
    assert_eq!(
        (test.status, test.tables),
        (RestoreStatus::Passed, Some(34)),
        "{:?}",
        test.error
    );
    let next = plan(&world.site).await?.next_test_at.unwrap();
    assert!(
        next > laravel::now().plus(2.days()).timestamp(),
        "the next test is a weekly one"
    );

    // The copy of the night is an ordinary one: it is tested in its week.
    let night = plan(&world.site).await?.next_run_at.unwrap();
    world.app.travel_to(night.plus(30.seconds()));
    backups::move_along(&Resolver::default()).await?;
    let second = world.latest().await?;
    assert_ne!(second.id, first.id);
    assert!(!second.first);
    succeed(&world, &second).await?;
    assert_eq!(tests().await?.len(), 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_server_makes_and_opens_one_copy_at_a_time(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    let third = neighbour(&world).await?;
    let elsewhere = site(&world.team).await?;
    on(&world, &[&world.site, &second, &third, &elsewhere]).await?;
    assert_eq!(Backup::query().filter(Backup::first.eq(true)).count().await?, 4);
    // One for each server. The others would only find it busy.
    world.queue.assert_pushed_times::<StartBackup>(2);

    let one = backups_of(&world.site).await?.remove(0);
    let two = backups_of(&second).await?.remove(0);
    assert!(Box::pin(world.start(&one)).await?.1);
    assert!(!Box::pin(world.start(&two)).await?.1, "the server is busy");
    // Another server does not wait for that.
    let other = backups_of(&elsewhere).await?.remove(0);
    assert!(Box::pin(world.start(&other)).await?.1);

    // Its own test goes before the copies of the other sites, so each is opened soon after it was sent.
    let running = Backup::find_or_fail(one.id).await?;
    update!(Backup::query().filter(Backup::id.eq(running.id)) {
        status: BackupStatus::Queued, job_id: None::<Uuid>, claimed_at: None::<Timestamp>
    })
    .await?;
    succeed(&world, &one).await?;
    let test = tests().await?.remove(0);
    let job = Box::pin(send(&world, &test)).await?;
    assert!(
        job.is_some(),
        "copies that only wait for their first turn do not stop it"
    );
    assert!(!Box::pin(world.start(&two)).await?.1, "the server opens a copy");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_next_site_does_not_wait_for_the_minute(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    on(&world, &[&world.site, &second]).await?;
    succeed(&world, &backups_of(&world.site).await?.remove(0)).await?;
    let test = tests().await?.remove(0);
    ends(&world, &test, every_table()).await?;
    world.queue.assert_pushed_times::<StartBackup>(1);
    backups::go_on(world.site.server_id).await?;
    world.queue.assert_pushed_times::<StartBackup>(2);
    let next = backups_of(&second).await?.remove(0);
    world
        .queue
        .assert_pushed_where::<StartBackup>(move |job| job.backup_id == next.id);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_ordinary_test_still_waits_for_every_backup(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    on(&world, &[&world.site]).await?;
    succeed(&world, &world.latest().await?).await?;
    let test = tests().await?.remove(0);
    ends(&world, &test, every_table()).await?;
    update!(Backup::query() { first: false }).await?;
    on(&world, &[&second]).await?;
    restore_tests::start_now(&world.owner, &world.site).await?;
    let test = tests().await?.pop().unwrap();
    assert!(Box::pin(send(&world, &test)).await?.is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_from_a_moment_ago_is_the_first_one(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let (copy, _) = Box::pin(world.finished()).await?;
    assert!(!copy.first);
    assert!(
        tests().await?.is_empty(),
        "without a schedule nothing is tested by itself"
    );
    on(&world, &[&world.site]).await?;
    assert_eq!(backups_of(&world.site).await?.len(), 1);
    assert!(Backup::find_or_fail(copy.id).await?.first);
    assert_eq!(tests().await?.len(), 1);

    // An old one does not count: its data is from before.
    turn(&world, &[&world.site], "off").await.assert_redirect();
    world.app.travel(3.hours());
    on(&world, &[&world.site]).await?;
    let copies = backups_of(&world.site).await?;
    assert_eq!(copies.iter().map(|copy| copy.first).collect::<Vec<_>>(), [false, true]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_is_on_its_way_becomes_the_first_one(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let own = Box::pin(world.request()).await?;
    on(&world, &[&world.site]).await?;
    assert_eq!(backups_of(&world.site).await?.len(), 1);
    succeed(&world, &own).await?;
    assert_eq!(tests().await?.len(), 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn turning_it_off_calls_off_the_first_copy_and_its_test(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    on(&world, &[&world.site, &second]).await?;
    succeed(&world, &backups_of(&world.site).await?.remove(0)).await?;
    turn(&world, &[&world.site, &second], "off").await.assert_redirect();
    assert_eq!(backups_of(&second).await?[0].status, BackupStatus::Stopped);
    assert_eq!(tests().await?[0].status, RestoreStatus::Stopped);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_first_copy_that_fails_can_be_tried_again_at_once(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let failed = fail(&world, &world.latest().await?).await?;
    let retry = world.latest().await?;
    assert_ne!(retry.id, failed.id);
    assert!(retry.first && retry.start_after.is_some());
    let shown = tab(&world).await;
    assert_eq!(shown["rows"][1]["stopped_at"], "database");

    // One that a worker is just starting keeps its storage.
    let claimed = |at: Option<Timestamp>| update!(Backup::query().filter(Backup::id.eq(retry.id)) { claimed_at: at });
    claimed(Some(laravel::now().timestamp())).await?;
    let taken = Box::pin(backups::request(&world.owner, &world.site, world.connection.public_id)).await;
    assert!(format!("{:?}", taken.err()).contains("already on its way"));
    claimed(None).await?;

    // "Try again" does not wait for the ten minutes, and makes no other copy.
    let again = Box::pin(world.request()).await?;
    assert_eq!(again.id, retry.id);
    assert!(again.start_after.is_none());
    fail(&world, &again).await?;
    assert!(plan(&world.site).await?.failing_since.is_some());

    // The next one is made by a person, and is still the first one of this schedule.
    let own = Box::pin(world.request()).await?;
    assert!(own.first && own.trigger == BackupTrigger::Manual);
    // One that is really on its way is not started twice.
    let refused = world
        .app
        .post(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .json(json!({ "storage": world.connection.public_id }))
        .await;
    refused.assert_invalid(&["backup"]);
    succeed(&world, &own).await?;
    assert_eq!(tests().await?.len(), 1);
    assert!(plan(&world.site).await?.failing_since.is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_first_copy_that_a_deploy_stopped_is_still_the_first(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let copy = world.latest().await?;
    Box::pin(world.start(&copy)).await?;
    update!(Backup::query().filter(Backup::id.eq(copy.id)) {
        stopping: Some(StopCause::Deploy)
    })
    .await?;
    let copy = Backup::find_or_fail(copy.id).await?;
    let (copy, _) = Box::pin(world.follow(&copy, job(&copy, "stopped", 1, "null"))).await?;
    assert_eq!(copy.status, BackupStatus::Stopped);
    let again = world.latest().await?;
    assert!(again.id != copy.id && again.first);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_does_not_open_is_tried_again_tonight(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    succeed(&world, &world.latest().await?).await?;
    let test = tests().await?.remove(0);
    let bad = answer("failed", "restoring_data", r#","problem":"backup_damaged""#);
    let test = ends(&world, &test, bad).await?;
    assert_eq!(test.status, RestoreStatus::Failed, "{:?}", test.error);
    let next = plan(&world.site).await?.next_test_at.unwrap();
    assert!(next < laravel::now().plus(1.day()).timestamp());
    let shown = tab(&world).await;
    assert_eq!(shown["tests"]["last"]["status"], "failed");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_new_site_gets_its_first_copy_at_once_too(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .json(json!({
            "sites": [], "every": "daily", "keep_days": 14, "storage": world.connection.public_id, "new_sites": true,
        }))
        .await
        .assert_redirect();
    world.app.travel(1.minute());
    let new = site(&world.team).await?;
    no_site_gets(&world, &new, &world.connection).await;
    backup_plans::start_due().await?;
    let copies = backups_of(&new).await?;
    assert_eq!(copies.len(), 1);
    assert!(copies[0].first && copies[0].status == BackupStatus::Queued);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn nothing_is_red_for_a_night_before_it_was_turned_on(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let own = Box::pin(world.request()).await?;
    fail(&world, &own).await?;
    world.app.travel(1.day());
    on(&world, &[&world.site]).await?;
    let shown = tab(&world).await;
    let states: Vec<_> = shown["nights"]
        .as_array()
        .unwrap()
        .iter()
        .map(|night| night["state"].as_str().unwrap())
        .collect();
    assert!(!states.contains(&"failed") && !states.contains(&"missed"), "{states:?}");
    assert_eq!(states.last(), Some(&"running"));
    assert_eq!(
        shown["nights"][12]["reason"],
        "A copy failed that day, before the schedule was turned on."
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_first_copy_of_mysql_is_opened_too_unless_the_server_is_older(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    in_mysql(&world, "9.7.4").await?;
    on(&world, &[&world.site]).await?;
    let copy = world.latest().await?;
    let runner = server(AGENT);
    runner.on_key("job.start", job(&copy, "running", 0, "null"));
    assert!(Box::pin(world.start_on(&runner, &copy)).await?);
    let file = work(&upload(&runner), b"a small dump");
    let copy = Backup::find_or_fail(copy.id).await?;
    // The server went back to an older MySQL meanwhile.
    update!(ServerDatabase::query().filter(ServerDatabase::state.eq(ProgramState::Ready)) { version: "8.4.9" }).await?;
    let done = mysql_job(&copy, file.len(), "9.7.4", "[]");
    let (copy, _) = Box::pin(world.follow(&copy, done)).await?;
    assert_eq!(copy.status, BackupStatus::Succeeded, "{:?}", copy.error);
    assert!(tests().await?.is_empty(), "that server cannot read it");
    assert!(tab(&world).await["tests"]["refused"].is_string());

    update!(ServerDatabase::query().filter(ServerDatabase::state.eq(ProgramState::Ready)) { version: "9.7.4" }).await?;
    turn(&world, &[&world.site], "off").await.assert_redirect();
    on(&world, &[&world.site]).await?;
    assert_eq!(tests().await?.len(), 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_page_of_the_team_shows_how_far_each_site_is(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    let site = &mut world.site;
    update!(site { name: "a" }).await?;
    let mut second = neighbour(&world).await?;
    update!(second { name: "b" }).await?;
    let of = |a: &str, b: &str| vec![("a".to_owned(), json!(a)), ("b".to_owned(), json!(b))];
    let nothing = vec![("a".to_owned(), json!(null)), ("b".to_owned(), json!(null))];
    assert_eq!(firsts(&world).await, nothing);

    on(&world, &[&world.site, &second]).await?;
    assert_eq!(firsts(&world).await, of("waiting", "waiting"));
    let one = backups_of(&world.site).await?.remove(0);
    let runner = server(AGENT);
    runner.on_key("job.start", job(&one, "running", 0, "null"));
    Box::pin(world.start_on(&runner, &one)).await?;
    assert_eq!(firsts(&world).await, of("copying", "waiting"));
    let file = work(&upload(&runner), b"a small dump");
    let one = Backup::find_or_fail(one.id).await?;
    Box::pin(world.follow(&one, job(&one, "succeeded", file.len(), "null"))).await?;
    assert_eq!(firsts(&world).await, of("sent", "waiting"));

    // An open page hears of a test that began, although only the test changed.
    let seen = laravel::now().timestamp();
    world.app.travel(1.minute());
    let test = tests().await?.remove(0);
    let number = Box::pin(send(&world, &test)).await?.expect("the test was sent");
    let request = world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .header("x-sokmo-since", seen.to_string())
        .header("x-sokmo-zone", "Asia/Kuala_Lumpur");
    let news = Box::pin(request.into_future()).await;
    let news = news.assert_inertia().prop("sites").cloned().unwrap();
    assert_eq!(news[0]["first"], "opening", "{news}");

    let runner = FakeRunner::new();
    knows_only(&runner, &number, every_table());
    remote(&runner).install(&world.app);
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    assert_eq!(firsts(&world).await, of("opened", "waiting"));

    let two = backups_of(&second).await?.remove(0);
    fail(&world, &two).await?;
    let retry = world.latest().await?;
    assert_eq!(firsts(&world).await, of("opened", "waiting"), "it runs once more");
    world.app.travel(11.minutes());
    fail(&world, &retry).await?;
    assert_eq!(firsts(&world).await, of("opened", "failed"));

    // The next day it is a list like every day.
    world.app.travel(1.day());
    assert_eq!(firsts(&world).await, nothing);
    assert_eq!(Server::query().count().await?, 2);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_that_could_not_run_does_not_take_back_that_a_copy_did_not_open(
    app: Application,
) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    succeed(&world, &world.latest().await?).await?;
    let test = tests().await?.remove(0);
    ends(&world, &test, every_table()).await?;
    assert!(tab(&world).await["tests"]["failed"].is_null());

    let again = async || {
        world.app.travel(1.hour());
        restore_tests::start_now(&world.owner, &world.site).await?;
        tests()
            .await
            .map(|mut tests| tests.pop().expect("a test was put in line"))
    };
    let bad = answer("failed", "restoring_data", r#","problem":"backup_damaged""#);
    ends(&world, &again().await?, bad).await?;
    let mut away = again().await?;
    update!(away {
        status: RestoreStatus::NotRun,
        error: Some("The server did not answer."),
        finished_at: Some(laravel::now().timestamp())
    })
    .await?;
    let shown = tab(&world).await;
    assert_eq!(shown["tests"]["last"]["status"], "not_run");
    assert_eq!(shown["tests"]["failed"]["status"], "failed", "{}", shown["tests"]);
    // Also when nothing else was tested for longer than the page looks back.
    world.app.travel(100.days());
    for _ in 0..2 {
        delete_old_history().await?;
        assert_eq!(tab(&world).await["tests"]["failed"]["status"], "failed");
    }
    // It keeps that one. The one that could not run is gone, like every old one.
    assert_eq!(tests().await?.len(), 2);

    // Only a copy that opens ends it.
    ends(&world, &again().await?, every_table()).await?;
    assert!(tab(&world).await["tests"]["failed"].is_null());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_a_person_asks_for_is_theirs_also_while_a_second_try_waits(
    app: Application,
) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    fail(&world, &world.latest().await?).await?;
    let retry = world.latest().await?;
    assert_eq!(retry.trigger, BackupTrigger::Schedule);

    // Retention deletes what the schedule made, and turning it off takes that out of the line.
    let own = Box::pin(world.request()).await?;
    assert_eq!(own.id, retry.id);
    assert_eq!((own.trigger, &own.actor), (BackupTrigger::Manual, &world.owner.name));
    turn(&world, &[&world.site], "off").await.assert_redirect();
    assert_eq!(Backup::find_or_fail(own.id).await?.status, BackupStatus::Queued);
    succeed(&world, &own).await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_on_its_way_to_another_bucket_is_not_the_first_one(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    let own = Box::pin(world.request()).await?;
    assert!(Box::pin(world.start(&own)).await?.1);
    let old = world.connection.id;
    world.connection = s3::connection(&world.team, &world.s3.endpoint).await?;
    on(&world, &[&world.site]).await?;
    let copies = backups_of(&world.site).await?;
    assert_eq!(copies.iter().map(|copy| copy.first).collect::<Vec<_>>(), [false]);

    // A deploy stops it, and it stays what a person asked for.
    update!(Backup::query().filter(Backup::id.eq(own.id)) {
        stopping: Some(StopCause::Deploy)
    })
    .await?;
    let own = Backup::find_or_fail(own.id).await?;
    Box::pin(world.follow(&own, job(&own, "stopped", 1, "null"))).await?;
    let again = world.latest().await?;
    assert_eq!(
        (again.first, again.trigger, again.storage_connection_id),
        (false, BackupTrigger::Manual, Some(old))
    );

    // Its end makes room for the first one, in the bucket that was chosen.
    succeed(&world, &again).await?;
    assert!(tests().await?.is_empty(), "that copy is not the first one");
    let first = world.latest().await?;
    assert_eq!(
        (first.first, first.status, first.trigger, first.storage_connection_id),
        (
            true,
            BackupStatus::Queued,
            BackupTrigger::Schedule,
            Some(world.connection.id)
        )
    );
    backups::after_job(again.id).await?;
    world
        .queue
        .assert_pushed_where::<StartBackup>(move |job| job.backup_id == first.id);
    succeed(&world, &world.latest().await?).await?;
    assert_eq!(tests().await?.len(), 1);
    assert_eq!(backups_of(&world.site).await?.len(), 3, "there is one first copy");
    Ok(())
}

#[path = "../../database/migrations/2026_12_25_000552_mark_first_backups.rs"]
mod mark_first_backups;

#[laravel::test(app = local_storage)]
async fn the_upgrade_builds_the_index_without_holding_the_backups(_app: Application) -> laravel::Result<()> {
    let index = async || {
        laravel::db::query!("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('backups_first_per_site')")
            .scalar::<bool>()
            .await
    };
    assert_eq!(index().await?, Some(true));
    laravel::db::transaction(async |tx| {
        tx.query("ALTER TABLE backups DROP COLUMN first").statement().await?;
        mark_first_backups::migrate(tx).await
    })
    .await?;
    // The step that locks the table adds the column only. The next one works beside everything else.
    assert_eq!(index().await?, None);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_first_copy_is_opened_after_a_test_of_an_older_one(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let (old, _) = Box::pin(world.finished()).await?;
    world.app.travel(3.hours());
    restore_tests::start_now(&world.owner, &world.site).await?;
    on(&world, &[&world.site]).await?;
    let first = world.latest().await?;
    assert!(first.first && first.id != old.id);
    let first = succeed(&world, &first).await?;
    let waiting = tests().await?;
    assert_eq!(
        waiting.iter().map(|test| test.backup_id).collect::<Vec<_>>(),
        [Some(old.id)],
        "a site has one test at a time"
    );

    ends(&world, &waiting[0], every_table()).await?;
    let all = tests().await?;
    assert_eq!(all.len(), 2, "the first copy has its turn now");
    assert_eq!(
        (all[1].backup_id, all[1].purpose, all[1].status),
        (Some(first.id), RestorePurpose::WeeklyTest, RestoreStatus::Queued)
    );
    restore_tests::after_job(waiting[0].id).await?;
    let next = all[1].id;
    world
        .queue
        .assert_pushed_where::<MoveRestore>(move |job| job.restore_id == next);

    // Once is enough, also when it does not open.
    let bad = answer("failed", "restoring_data", r#","problem":"backup_damaged""#);
    ends(&world, &all[1], bad).await?;
    assert_eq!(tests().await?.len(), 2);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_held_by_an_unfamiliar_restore_lets_the_next_site_back_up(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    on(&world, &[&world.site, &second]).await?;
    succeed(&world, &backups_of(&world.site).await?.remove(0)).await?;
    let next = backups_of(&second).await?.remove(0);
    assert!(!Box::pin(world.start(&next)).await?.1);

    super::restore_names::unfamiliar_restore(&world.site).await?;
    assert!(Box::pin(world.start(&next)).await?.1);
    Ok(())
}

/// The deploy of that build stays open for the version that knows it.
#[laravel::test(app = local_storage)]
async fn a_test_held_by_an_unfamiliar_build_lets_the_next_site_back_up_after_a_while(
    app: Application,
) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    on(&world, &[&world.site, &second]).await?;
    succeed(&world, &backups_of(&world.site).await?.remove(0)).await?;
    let test = tests().await?.remove(0);
    let next = backups_of(&second).await?.remove(0);
    super::restore_tests::unfamiliar_build(&world.team, &world.site).await?;
    assert!(!Box::pin(world.start(&next)).await?.1);

    world.app.travel(2.hours());
    assert!(Box::pin(send(&world, &test)).await?.is_none());
    assert!(Box::pin(world.start(&next)).await?.1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_first_copy_waits_for_the_test_of_the_one_before_it(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let second = neighbour(&world).await?;
    on(&world, &[&world.site, &second]).await?;
    succeed(&world, &backups_of(&world.site).await?.remove(0)).await?;
    let test = tests().await?.remove(0);
    let next = backups_of(&second).await?.remove(0);
    // The minute's check sends every copy that waits, and no worker has the test yet.
    assert!(!Box::pin(world.start(&next)).await?.1, "the test goes first");

    // The test waits for any other backup, so that one may not wait for the test.
    update!(Backup::query().filter(Backup::id.eq(next.id)) { first: false }).await?;
    assert!(Box::pin(send(&world, &test)).await?.is_none());
    assert!(Box::pin(world.start(&next)).await?.1);
    let next = Backup::find_or_fail(next.id).await?;
    Box::pin(world.follow(&next, job(&next, "failed", 1, "\"dump_failed\""))).await?;
    update!(Backup::query().filter(Backup::site_id.eq(second.id)) { first: true, start_after: None::<Timestamp> })
        .await?;
    ends(&world, &test, every_table()).await?;
    assert!(Box::pin(world.start(&world.latest().await?)).await?.1);
    Ok(())
}

/// Looks for up to 3 seconds whether something waits for the locks of this transaction. Other tests have
/// theirs in the same database.
async fn somebody_waits() -> laravel::Result<bool> {
    for _ in 0..60 {
        // A transaction keeps its first list of connections, without those that are opened later.
        laravel::db::query!("SELECT pg_stat_clear_snapshot()::text")
            .scalar::<String>()
            .await?;
        let waits = laravel::db::query!(
            "SELECT EXISTS (SELECT FROM pg_stat_activity WHERE pg_backend_pid() = ANY(pg_blocking_pids(pid)))"
        )
        .scalar::<bool>()
        .await?;
        if waits == Some(true) {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(false)
}

/// With real transactions: one person deletes the copy of a moment ago while another turns backups on.
#[laravel::test(app = app_that_loses_answers)]
async fn a_copy_that_is_being_deleted_is_not_the_first_one(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    let (copy, _) = Box::pin(world.finished()).await?;
    let delete = laravel::db::transaction(async |_| {
        let mut copy = Backup::query()
            .filter(Backup::id.eq(copy.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        update!(copy {
            status: BackupStatus::Expired
        })
        .await?;
        assert!(somebody_waits().await?, "nobody waits for the copy");
        Ok(())
    });
    let turned_on = async {
        // The other one has it first.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        on(&world, &[&world.site]).await
    };
    let (deleted, turned_on) = tokio::join!(delete, turned_on);
    deleted?;
    turned_on?;
    let copies = backups_of(&world.site).await?;
    assert_eq!(
        copies.iter().map(|copy| (copy.status, copy.first)).collect::<Vec<_>>(),
        [(BackupStatus::Expired, false), (BackupStatus::Queued, true)]
    );
    Ok(())
}

/// With real transactions: neither the end of the first copy nor that of the other test sees the other one.
#[laravel::test(app = app_that_loses_answers)]
async fn a_first_copy_and_the_test_before_it_do_not_miss_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    let mine = async || {
        BackupRestore::query()
            .filter(BackupRestore::site_id.eq(world.site.id))
            .order_by(BackupRestore::id)
            .get()
            .await
    };
    let (old, _) = Box::pin(world.finished()).await?;
    world.app.travel(3.hours());
    restore_tests::start_now(&world.owner, &world.site).await?;
    let test = mine().await?.remove(0);
    let number = Box::pin(send(&world, &test)).await?.expect("the test was sent");
    on(&world, &[&world.site]).await?;
    let first = world.latest().await?;
    assert!(first.first && first.id != old.id);
    // A server does not do both at once. Its answers can still reach the panel at the same time.
    update!(BackupRestore::query().filter(BackupRestore::id.eq(test.id)) { job_id: None::<Uuid>, claimed_at: None::<Timestamp> }).await?;
    let runner = server(AGENT);
    runner.on_key("job.start", job(&first, "running", 0, "null"));
    assert!(Box::pin(world.start_on(&runner, &first)).await?);
    let file = work(&upload(&runner), b"a small dump");
    let first = Backup::find_or_fail(first.id).await?;
    let job_id: Uuid = number.parse().expect("a number");
    update!(BackupRestore::query().filter(BackupRestore::id.eq(test.id)) { job_id: Some(job_id) }).await?;

    let copied = laravel::db::transaction(async |_| {
        Box::pin(world.follow(&first, job(&first, "succeeded", file.len(), "null"))).await?;
        somebody_waits().await
    });
    let opened = async {
        // The copy has it first.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let runner = FakeRunner::new();
        knows_only(&runner, &number, every_table());
        Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await
    };
    let (copied, opened) = tokio::join!(copied, opened);
    copied?;
    opened?;
    let all = mine().await?;
    assert_eq!(all[0].status, RestoreStatus::Passed);
    assert_eq!(
        all.iter().map(|test| test.backup_id).collect::<Vec<_>>(),
        [Some(old.id), Some(first.id)]
    );
    Ok(())
}

/// A second bucket, with a key of its own.
async fn offsite(world: &World) -> laravel::Result<StorageConnection> {
    let mut other = s3::connection(&world.team, &world.s3.endpoint).await?;
    update!(other {
        name: "Offsite",
        bucket: "acme-offsite",
        keys: StorageKeys {
            access_key: "OFFSITEACCESSKEY1234".into(),
            secret_key: "example".into(),
        },
    })
    .await?;
    Ok(other)
}

/// The app of this site has the key of the storage, as it can have since before Sokmo looked at that.
async fn has_the_key(site: &Site, storage: &StorageConnection) -> laravel::Result<()> {
    let mut site = Site::find_or_fail(site.id).await?;
    let key = &storage.keys.access_key;
    update!(site {
        environment: format!("APP_KEY=kept\nAWS_ACCESS_KEY_ID={key}\n")
    })
    .await
}

/// "Use storage" on the page of a site refuses storage that is for backups.
async fn no_site_gets(world: &World, site: &Site, storage: &StorageConnection) {
    let request = world
        .app
        .post(format!("/sites/{}/storage", site.public_id))
        .acting_as(&world.owner)
        .json(json!({ "connection": storage.public_id }));
    Box::pin(request.into_future())
        .await
        .assert_status(422)
        .assert_invalid(&["connection"]);
}

/// A deploy stops this copy, which a server makes.
async fn a_deploy_stops(world: &World, copy: &Backup) -> laravel::Result<Backup> {
    update!(Backup::query().filter(Backup::id.eq(copy.id)) {
        stopping: Some(StopCause::Deploy)
    })
    .await?;
    let copy = Backup::find_or_fail(copy.id).await?;
    let (copy, _) = Box::pin(world.follow(&copy, job(&copy, "stopped", 1, "null"))).await?;
    assert_eq!(copy.status, BackupStatus::Stopped);
    Ok(copy)
}

#[laravel::test(app = local_storage)]
async fn no_first_copy_begins_in_storage_that_a_site_uses(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let shop = neighbour(&world).await?;
    has_the_key(&shop, &world.connection).await?;
    let reason = format!(
        "The key of Backups is in the .env of {}. Choose a bucket with a key of its own for backups.",
        shop.domain
    );
    turn(&world, &[&world.site], "daily")
        .await
        .assert_status(422)
        .assert_invalid_messages(&[("storage", &reason)]);
    assert!(backups_of(&world.site).await?.is_empty());
    world.queue.assert_nothing_pushed();

    // Elsewhere it begins, and from then on no site gets that storage.
    let offsite = offsite(&world).await?;
    let world = World {
        connection: offsite,
        ..world
    };
    on(&world, &[&world.site]).await?;
    let first = world.latest().await?;
    assert_eq!(
        (first.first, first.status, first.storage_connection_id),
        (true, BackupStatus::Queued, Some(world.connection.id))
    );
    no_site_gets(&world, &shop, &world.connection).await;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_second_try_does_not_begin_in_storage_that_a_site_uses(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let copy = world.latest().await?;
    let old = world.connection.clone();

    // The team moves its backups away from there while the first copy is made.
    let shop = neighbour(&world).await?;
    has_the_key(&shop, &old).await?;
    world.connection = offsite(&world).await?;
    on(&world, &[&world.site]).await?;
    no_site_gets(&world, &world.site, &world.connection).await;

    fail(&world, &copy).await?;
    let copies = backups_of(&world.site).await?;
    let shown: Vec<_> = copies
        .iter()
        .map(|copy| (copy.status, copy.attempt, copy.first, copy.storage_connection_id))
        .collect();
    assert_eq!(
        shown,
        [
            (BackupStatus::Failed, 1, true, Some(old.id)),
            (BackupStatus::Queued, 1, true, Some(world.connection.id)),
        ]
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_second_try_goes_on_where_the_schedule_sends_its_copies(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let shop = neighbour(&world).await?;
    has_the_key(&shop, &world.connection).await?;
    fail(&world, &world.latest().await?).await?;
    let retry = world.latest().await?;
    assert_eq!(
        (retry.attempt, retry.first, retry.status, retry.storage_connection_id),
        (2, true, BackupStatus::Queued, Some(world.connection.id))
    );
    no_site_gets(&world, &world.site, &world.connection).await;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_a_deploy_stopped_says_why_it_does_not_run_again(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let own = Box::pin(world.request()).await?;
    Box::pin(world.start(&own)).await?;
    let shop = neighbour(&world).await?;
    has_the_key(&shop, &world.connection).await?;
    let own = a_deploy_stops(&world, &own).await?;
    let reason = format!(
        "A deploy stopped it, and it does not run again. The key of Backups is in the .env of {}. Choose a bucket with \
         a key of its own for backups.",
        shop.domain
    );
    assert_eq!(own.error.as_deref(), Some(reason.as_str()));
    assert_eq!(backups_of(&world.site).await?.len(), 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_person_cannot_send_the_second_try_to_storage_that_a_site_uses(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    fail(&world, &world.latest().await?).await?;
    let retry = world.latest().await?;
    let offsite = offsite(&world).await?;
    has_the_key(&neighbour(&world).await?, &offsite).await?;
    let request = world
        .app
        .post(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .json(json!({ "storage": offsite.public_id }));
    Box::pin(request.into_future())
        .await
        .assert_status(422)
        .assert_invalid(&["storage"]);
    let still = Backup::find_or_fail(retry.id).await?;
    assert_eq!(
        (still.trigger, still.start_after, still.storage_connection_id),
        (BackupTrigger::Schedule, retry.start_after, Some(world.connection.id))
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_person_who_stops_the_first_copy_gets_no_other_one(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let copy = world.latest().await?;
    world.connection = offsite(&world).await?;
    on(&world, &[&world.site]).await?;
    let runner = server(AGENT);
    Box::pin(backups::call_off(
        &remote(&runner),
        &Resolver::default(),
        &copy,
        "Ada stopped it.",
    ))
    .await?;
    let copies = backups_of(&world.site).await?;
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].status, BackupStatus::Stopped);
    Ok(())
}

/// A copy that a person asked for, all the way into storage.
async fn own_copy(world: &World) -> laravel::Result<Backup> {
    let copy = Box::pin(world.request()).await?;
    succeed(world, &copy).await
}

fn does_not_open() -> FakeResponse {
    answer("failed", "restoring_data", r#","problem":"backup_damaged""#)
}

/// Another storage connection of the team. From now on the page chooses it.
async fn another_bucket(world: &mut World) -> laravel::Result<(u64, u64)> {
    let old = world.connection.id;
    world.connection = s3::connection(&world.team, &world.s3.endpoint).await?;
    Ok((old, world.connection.id))
}

/// Restores a copy beside the database for a person, and removes that database again.
async fn restored_by_hand(world: &World, copy: &Backup) -> laravel::Result<()> {
    world.app.travel(1.minute());
    let request = world
        .app
        .post(format!("/backups/{}/restore", copy.public_id))
        .acting_as(&world.owner)
        .json(json!({}));
    Box::pin(request.into_future()).await.assert_redirect();
    let restore = tests().await?.pop().expect("a restore");
    assert_eq!(restore.purpose, RestorePurpose::Keep);
    let mut restore = ends(world, &restore, every_table()).await?;
    assert_eq!(restore.status, RestoreStatus::Ready, "{:?}", restore.error);
    update!(restore {
        status: RestoreStatus::Removed,
        finished_at: Some(laravel::now().timestamp())
    })
    .await
}

#[laravel::test(app = local_storage)]
async fn an_older_copy_that_opens_does_not_make_the_newest_one_good(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let older = succeed(&world, &world.latest().await?).await?;
    ends(&world, &tests().await?.remove(0), every_table()).await?;
    world.app.travel(1.hour());
    let newer = own_copy(&world).await?;
    restore_tests::start_now(&world.owner, &world.site).await?;
    ends(&world, &tests().await?.pop().unwrap(), does_not_open()).await?;
    let failed = async || tab(&world).await["tests"]["failed"].clone();
    assert_eq!(failed().await["of_last_good"], true);

    restored_by_hand(&world, &older).await?;
    assert!(plan(&world.site).await?.test_failing_since.is_some());
    let shown = tab(&world).await;
    assert_eq!(shown["tests"]["failed"]["status"], "failed", "{}", shown["tests"]);
    assert_eq!(
        shown["tests"]["passed"]["backup_at"],
        json!(older.started_at),
        "that one did open"
    );
    // The plan forgets it when it is turned off and on. The copy is not better for that.
    turn(&world, &[&world.site], "off").await.assert_redirect();
    assert_eq!(failed().await["status"], "failed");
    on(&world, &[&world.site]).await?;
    assert!(plan(&world.site).await?.test_failing_since.is_none());
    assert_eq!(failed().await["status"], "failed");

    restored_by_hand(&world, &newer).await?;
    assert!(failed().await.is_null());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_the_copy_that_was_tested_does_not_open(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    succeed(&world, &world.latest().await?).await?;
    ends(&world, &tests().await?.remove(0), does_not_open()).await?;
    world.app.travel(1.hour());
    own_copy(&world).await?;
    let failed = tab(&world).await["tests"]["failed"].clone();
    assert_eq!(
        (&failed["status"], &failed["of_last_good"]),
        (&json!("failed"), &json!(false))
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_second_try_into_another_bucket_is_not_the_first_one(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    fail(&world, &world.latest().await?).await?;
    let (planned, chosen) = another_bucket(&mut world).await?;
    let own = Box::pin(world.request()).await?;
    assert_eq!((own.storage_connection_id, own.first), (Some(chosen), false));
    succeed(&world, &own).await?;
    assert!(tests().await?.is_empty(), "nothing opens it by itself");
    let first = world.latest().await?;
    assert_eq!(
        (first.first, first.status, first.storage_connection_id),
        (true, BackupStatus::Queued, Some(planned))
    );
    world.app.travel(11.minutes());
    succeed(&world, &first).await?;
    assert_eq!(tests().await?.len(), 1);
    assert_eq!(world.latest().await?.id, first.id);
    Ok(())
}

/// A deploy stops the test of a first copy, and its answer gets lost. The copy is still opened after the deploy.
#[laravel::test(app = local_storage)]
async fn a_first_copy_is_tested_after_the_deploy_that_stopped_its_test(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let copy = succeed(&world, &world.latest().await?).await?;
    let test = tests().await?.remove(0);
    let job = Box::pin(send(&world, &test)).await?.expect("the test was sent");
    let runner = FakeRunner::new();
    runner.on_key("job.stop", FakeResponse::exit(255));
    restore_tests::make_way_for(&remote(&runner), &world.site).await;
    let runner = FakeRunner::new();
    knows_only(&runner, &job, answer("stopped", "restoring_data", r#","problem":null"#));
    remote(&runner).install(&world.app);
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;

    let passed = ends(&world, &test, every_table()).await?;
    assert_eq!(passed.status, RestoreStatus::Passed);
    assert_eq!(tests().await?.len(), 1);
    assert!(Backup::find_or_fail(copy.id).await?.restore_tested_at.is_some());
    Ok(())
}

/// The second try says why the first one failed, and not why a person's copy to another bucket did.
#[laravel::test(app = local_storage)]
async fn the_second_try_of_a_first_copy_knows_why_the_first_one_failed(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let failed = fail(&world, &world.latest().await?).await?;
    let reason = json!(failed.error);
    let first_try = tab(&world).await["rows"][0]["first_try"].clone();
    assert_eq!(first_try, json!({ "error": reason, "stopped_at": "database" }));

    another_bucket(&mut world).await?;
    let own = Box::pin(world.request()).await?;
    Box::pin(world.start(&own)).await?;
    let own = Backup::find_or_fail(own.id).await?;
    let (own, _) = Box::pin(world.follow(&own, job(&own, "failed", 1, "\"upload_refused\""))).await?;
    assert_ne!(json!(own.error), reason);
    let rows = tab(&world).await["rows"].clone();
    assert_eq!((&rows[0]["status"], &rows[0]["attempt"]), (&json!("queued"), &json!(2)));
    assert_eq!(rows[0]["first_try"], first_try);
    assert!(rows[2]["first_try"].is_null(), "that was the first one");
    Ok(())
}

/// The first copy failed once, and a copy to another bucket went in between. What follows is still the second try.
#[laravel::test(app = local_storage)]
async fn a_first_copy_has_two_tries_also_with_a_copy_to_another_bucket_between(
    app: Application,
) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    fail(&world, &world.latest().await?).await?;
    let (planned, _) = another_bucket(&mut world).await?;
    let own = Box::pin(world.request()).await?;
    succeed(&world, &own).await?;
    let second = world.latest().await?;
    assert_eq!(
        (
            second.first,
            second.attempt,
            second.trigger,
            second.storage_connection_id
        ),
        (true, 2, BackupTrigger::Schedule, Some(planned))
    );
    assert!(
        !Box::pin(world.start(&second)).await?.1,
        "the server rests a moment first"
    );
    world.app.travel(11.minutes());
    fail(&world, &second).await?;
    assert_eq!(world.latest().await?.id, second.id, "there is no third try");
    assert!(plan(&world.site).await?.failing_since.is_some());
    Ok(())
}

/// Here the schedule went to another bucket, and not the copy. The first one over there has two tries of its own.
#[laravel::test(app = local_storage)]
async fn a_second_try_that_a_person_took_is_none_of_the_next_bucket(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    fail(&world, &world.latest().await?).await?;
    let own = Box::pin(world.request()).await?;
    assert_eq!((own.trigger, own.attempt), (BackupTrigger::Manual, 2));
    let (_, chosen) = another_bucket(&mut world).await?;
    on(&world, &[&world.site]).await?;
    succeed(&world, &own).await?;
    let first = world.latest().await?;
    assert_eq!(
        (first.first, first.attempt, first.storage_connection_id),
        (true, 1, Some(chosen))
    );
    assert!(first.start_after.is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_first_copy_follows_the_schedule_into_another_bucket(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    on(&world, &[&world.site]).await?;
    let old = world.latest().await?;
    let runner = server(AGENT);
    runner.on_key("job.start", job(&old, "running", 0, "null"));
    assert!(Box::pin(world.start_on(&runner, &old)).await?);
    let (_, chosen) = another_bucket(&mut world).await?;
    on(&world, &[&world.site]).await?;
    let file = work(&upload(&runner), b"a small dump");
    let old = Backup::find_or_fail(old.id).await?;
    let (old, _) = Box::pin(world.follow(&old, job(&old, "succeeded", file.len(), "null"))).await?;
    assert_eq!(old.status, BackupStatus::Succeeded);
    assert!(tests().await?.is_empty(), "the schedule goes elsewhere");
    let first = world.latest().await?;
    assert_eq!(
        (first.first, first.status, first.storage_connection_id),
        (true, BackupStatus::Queued, Some(chosen))
    );
    succeed(&world, &first).await?;
    assert_eq!(tests().await?.len(), 1);
    assert_eq!(world.latest().await?.id, first.id, "there is one first copy");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_the_new_schedule_took_over_runs_again(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    let off = async || {
        turn(&world, &[&world.site], "off").await.assert_redirect();
    };
    on(&world, &[&world.site]).await?;
    let copy = world.latest().await?;
    assert!(Box::pin(world.start(&copy)).await?.1);
    world.app.travel(2.minutes());
    off().await;
    world.app.travel(1.minute());
    on(&world, &[&world.site]).await?;
    assert_eq!(
        world.latest().await?.id,
        copy.id,
        "it became the first one of this schedule"
    );

    let stopped = async |copy: &Backup| -> laravel::Result<()> {
        update!(Backup::query().filter(Backup::id.eq(copy.id)) { stopping: Some(StopCause::Deploy) }).await?;
        let copy = Backup::find_or_fail(copy.id).await?;
        Box::pin(world.follow(&copy, job(&copy, "stopped", 1, "null"))).await?;
        Ok(())
    };
    stopped(&copy).await?;
    let again = world.latest().await?;
    assert!(again.id != copy.id && again.first, "a deploy stopped it");

    assert!(Box::pin(world.start(&again)).await?.1);
    world.app.travel(1.minute());
    off().await;
    on(&world, &[&world.site]).await?;
    let again = Backup::find_or_fail(again.id).await?;
    Box::pin(world.follow(&again, job(&again, "failed", 1, "\"dump_failed\""))).await?;
    let second = world.latest().await?;
    assert!(second.id != again.id && second.start_after.is_some(), "it failed once");

    // Off is still off.
    world.app.travel(11.minutes());
    assert!(Box::pin(world.start(&second)).await?.1);
    off().await;
    stopped(&second).await?;
    assert_eq!(world.latest().await?.id, second.id);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_test_of_a_copy_that_was_taken_over_runs_again(app: Application) -> laravel::Result<()> {
    let world = world(app).await?;
    on(&world, &[&world.site]).await?;
    succeed(&world, &world.latest().await?).await?;
    let test = tests().await?.remove(0);
    assert!(Box::pin(send(&world, &test)).await?.is_some());
    world.app.travel(1.minute());
    turn(&world, &[&world.site], "off").await.assert_redirect();
    on(&world, &[&world.site]).await?;
    assert_eq!(tests().await?.len(), 1, "it is being opened");
    // A deploy goes first, and puts it back in line.
    update!(BackupRestore::query().filter(BackupRestore::id.eq(test.id)) {
        status: RestoreStatus::Queued, job_id: None::<Uuid>, claimed_at: None::<Timestamp>
    })
    .await?;
    assert_eq!(ends(&world, &test, every_table()).await?.status, RestoreStatus::Passed);
    Ok(())
}

/// Two sites on one server, `a` and `b`. An older copy of `a` waits for its test while both get a first copy,
/// and that of `a` is in storage by now. Returns the other site and the test.
async fn behind_an_older_test(world: &mut World) -> laravel::Result<(Site, BackupRestore)> {
    let site = &mut world.site;
    update!(site { name: "a" }).await?;
    let mut second = neighbour(world).await?;
    update!(second { name: "b" }).await?;
    Box::pin(world.finished()).await?;
    world.app.travel(3.hours());
    restore_tests::start_now(&world.owner, &world.site).await?;
    let older = tests().await?.remove(0);
    on(world, &[&world.site, &second]).await?;
    succeed(world, &backups_of(&world.site).await?.pop().unwrap()).await?;
    assert_eq!(tests().await?.len(), 1, "a site has one test at a time");
    Ok((second, older))
}

#[laravel::test(app = local_storage)]
async fn a_test_that_a_first_copy_waits_for_goes_before_the_next_site(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    let (second, older) = behind_an_older_test(&mut world).await?;
    let next = backups_of(&second).await?.remove(0);
    assert!(!Box::pin(world.start(&next)).await?.1, "the first site is not done");
    let id = older.id;
    backups::go_on(world.site.server_id).await?;
    world
        .queue
        .assert_pushed_where::<MoveRestore>(move |job| job.restore_id == id);
    ends(&world, &older, every_table()).await?;
    let own = tests().await?.pop().unwrap();
    assert_ne!(own.id, older.id);
    assert!(!Box::pin(world.start(&next)).await?.1, "now its own copy is opened");
    ends(&world, &own, every_table()).await?;
    assert!(Box::pin(world.start(&next)).await?.1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_first_copy_behind_an_older_test_is_not_done(app: Application) -> laravel::Result<()> {
    let mut world = world(app).await?;
    let (_, older) = behind_an_older_test(&mut world).await?;
    let of_a = async || firsts(&world).await.remove(0).1;
    assert_eq!(of_a().await, "sent");
    let number = Box::pin(send(&world, &older)).await?;
    // Another copy is being opened, not this one.
    assert_eq!(of_a().await, "sent");
    let runner = FakeRunner::new();
    knows_only(&runner, &number.expect("the test was sent"), every_table());
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), older.id)).await?;
    assert_eq!(of_a().await, "sent");
    ends(&world, &tests().await?.pop().unwrap(), every_table()).await?;
    assert_eq!(of_a().await, "opened");
    Ok(())
}

/// With real transactions: does this while something else has the first lock, and takes the second one as soon
/// as somebody waits.
async fn beside<T>(
    first: impl AsyncFnOnce() -> laravel::Result<()>,
    second: impl AsyncFnOnce() -> laravel::Result<()>,
    work: impl Future<Output = laravel::Result<T>>,
) -> laravel::Result<T> {
    let other = laravel::db::transaction(async |_| {
        first().await?;
        assert!(somebody_waits().await?, "nobody waits");
        second().await
    });
    let work = async {
        // The other one has it first.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        work.await
    };
    let (other, work) = tokio::join!(other, work);
    other?;
    work
}

/// A deploy locks the server and then the site.
async fn beside_a_deploy<T>(site: &Site, work: impl Future<Output = laravel::Result<T>>) -> laravel::Result<T> {
    let server = async || {
        let server = Server::query().filter(Server::id.eq(site.server_id)).lock_for_update();
        server.first_or_fail().await.map(drop)
    };
    beside(server, async || locked(site).await, work).await
}

async fn locked(site: &Site) -> laravel::Result<()> {
    let site = Site::query().filter(Site::id.eq(site.id)).lock_for_update();
    site.first_or_fail().await.map(drop)
}

async fn tests_of(site: &Site) -> laravel::Result<Vec<BackupRestore>> {
    BackupRestore::query()
        .filter(BackupRestore::site_id.eq(site.id))
        .order_by(BackupRestore::id)
        .get()
        .await
}

#[laravel::test(app = app_that_loses_answers)]
async fn turning_it_on_and_a_deploy_do_not_wait_for_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    beside_a_deploy(&world.site, on(&world, &[&world.site])).await?;
    assert!(world.latest().await?.first);
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn a_button_and_a_deploy_do_not_wait_for_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    let place = world.connection.public_id;
    let copy = Box::pin(backups::request(&world.owner, &world.site, place));
    let copy = beside_a_deploy(&world.site, copy).await?;
    succeed(&world, &copy).await?;
    let test = Box::pin(restore_tests::start_now(&world.owner, &world.site));
    beside_a_deploy(&world.site, test).await?;
    assert_eq!(tests_of(&world.site).await?.len(), 1);
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn the_end_of_a_first_copy_and_a_deploy_do_not_wait_for_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    on(&world, &[&world.site]).await?;
    let first = world.latest().await?;
    let runner = server(AGENT);
    runner.on_key("job.start", job(&first, "running", 0, "null"));
    assert!(Box::pin(world.start_on(&runner, &first)).await?);
    let file = work(&upload(&runner), b"a small dump");
    let first = Backup::find_or_fail(first.id).await?;
    let done = job(&first, "succeeded", file.len(), "null");
    let (first, _) = beside_a_deploy(&world.site, Box::pin(world.follow(&first, done))).await?;
    assert_eq!(first.status, BackupStatus::Succeeded);
    assert_eq!(tests_of(&world.site).await?.len(), 1);
    Ok(())
}

/// A first copy that waits until the test of an older one is over. The server has that test.
async fn a_test_in_front(world: &World) -> laravel::Result<(Backup, BackupRestore, String)> {
    Box::pin(world.finished()).await?;
    world.app.travel(3.hours());
    restore_tests::start_now(&world.owner, &world.site).await?;
    on(world, &[&world.site]).await?;
    let first = succeed(world, &world.latest().await?).await?;
    let older = tests_of(&world.site).await?.remove(0);
    let number = Box::pin(send(world, &older)).await?.expect("the test was sent");
    Ok((first, older, number))
}

async fn is_over(test: &BackupRestore, number: &str, end: FakeResponse) -> laravel::Result<()> {
    let runner = FakeRunner::new();
    knows_only(&runner, number, end);
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), test.id)).await?;
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn the_end_of_a_test_and_a_deploy_do_not_wait_for_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    let (first, older, number) = Box::pin(a_test_in_front(&world)).await?;
    beside_a_deploy(&world.site, is_over(&older, &number, every_table())).await?;
    let all = tests_of(&world.site).await?;
    assert_eq!(all[0].status, RestoreStatus::Passed);
    assert_eq!(all[1].backup_id, Some(first.id));
    Ok(())
}

#[laravel::test(app = app_that_loses_answers)]
async fn the_end_of_a_test_and_that_of_a_copy_do_not_wait_for_each_other(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let world = Box::pin(World::ready(app)).await?;
    let (first, older, number) = Box::pin(a_test_in_front(&world)).await?;
    // The end of a copy locks its site and itself, and then the plan.
    let site_and_copy = async || {
        locked(&world.site).await?;
        let copy = Backup::query().filter(Backup::id.eq(first.id)).lock_for_update();
        copy.first_or_fail().await.map(drop)
    };
    let its_plan = async || {
        let plan = BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id));
        plan.lock_for_update().first_or_fail().await.map(drop)
    };
    beside(site_and_copy, its_plan, is_over(&older, &number, does_not_open())).await?;
    let all = tests_of(&world.site).await?;
    assert_eq!(all[0].status, RestoreStatus::Failed);
    assert_eq!(all[1].backup_id, Some(first.id));
    Ok(())
}

#[path = "../../database/migrations/2026_12_25_000556_index_first_backups.rs"]
mod index_first_backups;

#[laravel::test(app = local_storage)]
async fn the_index_is_built_beside_the_work_of_the_panel(_app: Application) -> laravel::Result<()> {
    // PostgreSQL refuses only the way that holds nobody up inside a transaction.
    let built = laravel::db::transaction(async |tx| {
        tx.query("DROP INDEX backups_first_per_site").statement().await?;
        index_first_backups::migrate(&laravel::db::default_connection()?).await
    })
    .await;
    let refused = built.expect_err("the build holds the table");
    assert!(
        format!("{refused:?}").contains("CREATE INDEX CONCURRENTLY cannot run inside a transaction block"),
        "{refused:?}"
    );
    Ok(())
}
