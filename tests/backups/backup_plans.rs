//! The schedule of backups: when they run, what happens when they do not, and who hears of it.

use crate::support;

use crate::support::SignsIn as _;
use crate::support::backups::*;
use crate::support::s3::{self, Mode, local_storage};
use app::actions::backup_coverage::{Of, SiteCoverage};
use app::actions::{backup_plans, backups};
use app::jobs::StartBackup;
use app::models::{
    Backup, BackupDefault, BackupEvery, BackupPlan, BackupRestore, BackupStatus, BackupTrigger, Deployment,
    DeploymentStatus, Project, Release, Runtime, Server, ServerRole, Site, TeamRole, Trigger, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, MinSeverity};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use sokmo_engine::FakeRunner;

fn at(moment: &str) -> Timestamp {
    moment.parse().expect("a timestamp")
}

/// A site whose minute is `minutes` after 01:00.
fn site_at(minutes: u128) -> Uuid {
    Uuid::from_u128(240 * 1_000_000 + minutes)
}

/// The next `count` runs after `after`, as UTC times.
fn runs(every: BackupEvery, zone: &str, minutes: u128, after: &str, count: usize) -> Vec<String> {
    let mut last = at(after);
    (0..count)
        .map(|_| {
            last = BackupPlan::next_run(every, zone, site_at(minutes), last)
                .unwrap()
                .unwrap();
            last.to_string()
        })
        .collect()
}

#[test]
fn runs_are_at_night_where_the_person_lives() {
    use BackupEvery::Daily;
    // 02:30 in Kuala Lumpur (UTC+8), in Kolkata (UTC+5:30) and in UTC.
    assert_eq!(
        runs(Daily, "Asia/Kuala_Lumpur", 90, "2026-12-22T00:00:00Z", 2),
        ["2026-12-22T18:30:00Z", "2026-12-23T18:30:00Z"]
    );
    assert_eq!(
        runs(Daily, "Asia/Calcutta", 90, "2026-12-22T00:00:00Z", 1),
        ["2026-12-22T21:00:00Z"]
    );
    assert_eq!(
        runs(Daily, "Nowhere/Else", 90, "2026-12-22T00:00:00Z", 1),
        ["2026-12-22T02:30:00Z"]
    );
    // Exactly at the time of a run, the next one is tomorrow.
    assert_eq!(
        runs(Daily, "UTC", 90, "2026-12-22T02:30:00Z", 1),
        ["2026-12-23T02:30:00Z"]
    );
}

#[test]
fn clock_changes_neither_skip_nor_repeat_a_run() {
    use BackupEvery::{Daily, SixHours};
    // New York skips 02:00 to 03:00 on 8 March 2026. The run is at 03:30 that day.
    assert_eq!(
        runs(Daily, "America/New_York", 90, "2026-03-07T00:00:00Z", 3),
        ["2026-03-07T07:30:00Z", "2026-03-08T07:30:00Z", "2026-03-09T06:30:00Z"]
    );
    // It repeats 01:00 to 02:00 on 1 November 2026. Only the first 01:30 counts.
    assert_eq!(
        runs(Daily, "America/New_York", 30, "2026-10-31T00:00:00Z", 3),
        ["2026-10-31T05:30:00Z", "2026-11-01T05:30:00Z", "2026-11-02T06:30:00Z"]
    );
    // Berlin skips 02:00 to 03:00 on 29 March 2026. The later runs of that day stay on the clock.
    assert_eq!(
        runs(SixHours, "Europe/Berlin", 90, "2026-03-28T20:00:00Z", 5),
        [
            "2026-03-29T01:30:00Z",
            "2026-03-29T06:30:00Z",
            "2026-03-29T12:30:00Z",
            "2026-03-29T18:30:00Z",
            "2026-03-30T00:30:00Z"
        ]
    );
}

#[test]
fn sites_are_spread_over_the_night() {
    let mut minutes: Vec<_> = (0..400)
        .map(|_| {
            let site = laravel::str::uuid7();
            let run = BackupPlan::next_run(BackupEvery::Daily, "UTC", site, at("2026-12-22T00:00:00Z"));
            run.unwrap().unwrap()
        })
        .collect();
    minutes.sort_unstable();
    assert!(minutes[0] >= at("2026-12-22T01:00:00Z") && minutes[399] < at("2026-12-22T05:00:00Z"));
    minutes.dedup();
    assert!(minutes.len() > 150, "{} different minutes for 400 sites", minutes.len());
}

async fn plan(site: &Site) -> laravel::Result<BackupPlan> {
    BackupPlan::query()
        .filter(BackupPlan::site_id.eq(site.id))
        .first_or_fail()
        .await
}

async fn set(world: &World, user: &User, sites: &[Uuid], every: &str, keep: i16) -> laravel::testing::TestResponse {
    put(world, user, sites, every, keep).signed_in_as(user).await
}

fn put(world: &World, user: &User, sites: &[Uuid], every: &str, keep: i16) -> laravel::testing::TestRequest {
    world
        .app
        .put("/backup-plans")
        .acting_as(user)
        .header("cookie", "sokmo_timezone=Asia%2FKuala_Lumpur")
        .json(json!({
            "sites": sites, "every": every, "keep_days": keep, "storage": world.connection.public_id,
        }))
}

/// These tests are about the nights. The copy that comes at once has its own: `first_copies`.
async fn without_first_copies() -> laravel::Result<()> {
    Backup::query().filter(Backup::first.eq(true)).delete().await?;
    Ok(())
}

/// A world on 22 December 2026 at noon UTC with a daily schedule.
async fn planned(app: Application) -> laravel::Result<World> {
    app.travel_to(at("2026-12-22T12:00:00Z"));
    let world = World::ready(app).await?;
    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_redirect();
    without_first_copies().await?;
    Ok(world)
}

/// Travels to just after the next planned run and lets the scheduler look.
async fn next_night(world: &World) -> laravel::Result<Backup> {
    let next = plan(&world.site).await?.next_run_at.expect("a next run");
    world.app.travel_to(next.plus(30.seconds()));
    backups::move_along(&Resolver::default()).await?;
    world.latest().await
}

async fn count() -> laravel::Result<u64> {
    Backup::query().count().await
}

/// Lets a waiting backup fail on its server.
async fn fail(world: &World, backup: &Backup) -> laravel::Result<Backup> {
    fail_with(world, backup, "dump_failed").await
}

async fn fail_with(world: &World, backup: &Backup, problem: &str) -> laravel::Result<Backup> {
    world.start(backup).await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    assert_eq!(backup.status, BackupStatus::Running, "{:?}", backup.error);
    let (backup, _) = world
        .follow(&backup, job(&backup, "failed", 1, &format!("\"{problem}\"")))
        .await?;
    assert_eq!(backup.status, BackupStatus::Failed);
    Ok(backup)
}

async fn succeed(world: &World, backup: &Backup) -> laravel::Result<Backup> {
    let (runner, _) = world.start(backup).await?;
    let file = work(&upload(&runner), b"a small dump");
    let backup = Backup::find_or_fail(backup.id).await?;
    let (backup, _) = world
        .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(backup.status, BackupStatus::Succeeded, "{:?}", backup.error);
    Ok(backup)
}

/// A whole night that fails twice.
async fn bad_night(world: &World) -> laravel::Result<()> {
    let first = next_night(world).await?;
    fail(world, &first).await?;
    world.app.travel(11.minutes());
    fail(world, &world.latest().await?).await?;
    Ok(())
}

async fn channel(world: &World, name: &str, events: Vec<EventType>) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T0/B0/pager".into(),
    };
    create!(Channel {
        team_id: world.team.id,
        kind: ChannelKind::Slack,
        name,
        target: "hooks.slack.com/…",
        secrets,
        events,
    })
    .await
}

/// Every message so far, oldest first.
async fn messages() -> laravel::Result<Vec<String>> {
    Delivery::query().order_by(Delivery::id).pluck(Delivery::title).await
}

#[laravel::test(app = local_storage)]
async fn one_click_plans_a_backup_for_tonight(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let plan = plan(&world.site).await?;
    assert_eq!((plan.every, plan.keep_days), (BackupEvery::Daily, 14));
    assert_eq!(plan.time_zone, "Asia/Kuala_Lumpur");
    assert_eq!(plan.storage_connection_id, Some(world.connection.id));
    assert_eq!(plan.turned_on_by.as_deref(), Some(world.owner.name.as_str()));
    // Tonight between 01:00 and 05:00 in Kuala Lumpur.
    let next = plan.next_run_at.unwrap();
    assert!(next >= at("2026-12-22T17:00:00Z") && next < at("2026-12-22T21:00:00Z"));

    // Nothing starts before that.
    world.app.travel_to(next.minus(1.minute()));
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 0);

    let backup = next_night(&world).await?;
    assert_eq!(
        (backup.status, backup.trigger),
        (BackupStatus::Queued, BackupTrigger::Schedule)
    );
    assert_eq!(backup.actor, "The schedule");
    // One was for the first copy.
    world.queue.assert_pushed_times::<StartBackup>(2);
    let after = self::plan(&world.site).await?.next_run_at.unwrap();
    assert_eq!(after, next.plus(24.hours()));

    // The minute's check does not add another one.
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    succeed(&world, &backup).await?;
    // The Diary holds what people did, not every good night.
    assert_eq!(
        diary().await?,
        ["backup_key.download succeeded", "backup.plan succeeded"]
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn runs_missed_while_the_panel_was_down_become_one(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    world.app.travel_to(at("2026-12-26T09:00:00Z"));
    backups::move_along(&Resolver::default()).await?;
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    let next = plan(&world.site).await?.next_run_at.unwrap();
    // Some sites have exactly 01:00 in Kuala Lumpur.
    assert!(next >= at("2026-12-26T17:00:00Z") && next < at("2026-12-26T21:00:00Z"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn two_schedulers_start_one_backup(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let next = plan(&world.site).await?.next_run_at.unwrap();
    world.app.travel_to(next.plus(1.minute()));
    let (one, two, three) = tokio::join!(
        Box::pin(backup_plans::start_due()),
        Box::pin(backup_plans::start_due()),
        Box::pin(backup_plans::start_due())
    );
    one.and(two).and(three)?;
    assert_eq!(count().await?, 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_persons_backup_counts_for_the_night_once_it_is_good(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let due = plan(&world.site).await?.next_run_at.unwrap();
    world.app.travel_to(due.minus(5.minutes()));
    let (own, file) = world.sent().await?;
    world.app.travel_to(due.plus(1.minute()));
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    assert_eq!(plan(&world.site).await?.next_run_at, Some(due), "it is not settled yet");
    world.follow(&own, job(&own, "succeeded", file.len(), "null")).await?;
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    assert_eq!(plan(&world.site).await?.next_run_at, Some(due.plus(24.hours())));

    // One that fails does not count.
    let due = due.plus(24.hours());
    world.app.travel_to(due.minus(5.minutes()));
    let own = world.request().await?;
    fail(&world, &own).await?;
    assert_eq!(count().await?, 2, "a person decides for themselves about a second try");
    let backup = next_night(&world).await?;
    assert_eq!((count().await?, backup.trigger), (3, BackupTrigger::Schedule));
    Ok(())
}

/// A plan of every 6 hours whose first backup has begun, with the time of that run.
async fn every_six_hours(app: Application) -> laravel::Result<(World, Backup, FakeRunner, Timestamp)> {
    let world = planned(app).await?;
    set(&world, &world.owner, &[world.site.public_id], "six_hours", 14)
        .await
        .assert_redirect();
    let due = plan(&world.site).await?.next_run_at.unwrap();
    let first = next_night(&world).await?;
    let (runner, started) = world.start(&first).await?;
    assert!(started);
    Ok((world, Backup::find_or_fail(first.id).await?, runner, due))
}

#[laravel::test(app = local_storage)]
async fn a_late_backup_is_as_old_as_its_data(app: Application) -> laravel::Result<()> {
    let (world, first, runner, due) = every_six_hours(app).await?;
    let file = work(&upload(&runner), b"a small dump");
    let done = || job(&first, "succeeded", file.len(), "null");
    world.s3.behave(Mode::RefusesParts(503, "SlowDown"));
    assert!(world.follow(&first, done()).await?.1);

    // The next run waits: the first one may still count for it.
    let second = due.plus(6.hours());
    world.app.travel_to(second.plus(1.minute()));
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(
        (count().await?, plan(&world.site).await?.next_run_at),
        (1, Some(second))
    );

    world.app.travel_to(due.plus(9.hours()));
    world.s3.behave(Mode::Works);
    let (saved, _) = world.follow(&first, done()).await?;
    assert_eq!(saved.status, BackupStatus::Succeeded);
    // It holds the data of nine hours ago, so one new backup makes up for the run.
    for _ in 0..2 {
        backups::move_along(&Resolver::default()).await?;
        assert_eq!(count().await?, 2);
    }
    let next = world.latest().await?;
    assert_eq!(
        (next.status, next.trigger),
        (BackupStatus::Queued, BackupTrigger::Schedule)
    );
    assert_eq!(plan(&world.site).await?.next_run_at, Some(due.plus(12.hours())));

    let coverage = SiteCoverage::load(Of::Site(world.site.id)).await?;
    assert_eq!(coverage[0].last_good_at, saved.started_at);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_longer_than_its_schedule_gives_the_server_a_pause(app: Application) -> laravel::Result<()> {
    let (world, first, runner, due) = every_six_hours(app).await?;
    let file = work(&upload(&runner), b"a small dump");
    world.app.travel_to(due.plus(6.hours()).plus(1.minute()));
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    // The server worked on it for seven hours.
    world.app.travel_to(due.plus(7.hours()));
    let (saved, _) = world
        .follow(&first, job(&first, "succeeded", file.len(), "null"))
        .await?;
    assert_eq!(saved.status, BackupStatus::Succeeded);
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    assert_eq!(plan(&world.site).await?.next_run_at, Some(due.plus(12.hours())));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_late_backup_does_not_take_the_run_after_it(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    set(&world, &world.owner, &[world.site.public_id], "six_hours", 14)
        .await
        .assert_redirect();
    let due = plan(&world.site).await?.next_run_at.unwrap();
    let first = next_night(&world).await?;
    // The server is busy until half an hour before the second run, and storage until after the third.
    world.app.travel_to(due.plus(5.hours()).plus(30.minutes()));
    let (runner, _) = world.start(&first).await?;
    let first = Backup::find_or_fail(first.id).await?;
    let file = work(&upload(&runner), b"a small dump");
    let done = || job(&first, "succeeded", file.len(), "null");
    world.s3.behave(Mode::RefusesParts(503, "SlowDown"));
    assert!(world.follow(&first, done()).await?.1);
    for hours in [6, 12] {
        world.app.travel_to(due.plus(hours.hours()).plus(1.minute()));
        backups::move_along(&Resolver::default()).await?;
        assert_eq!(count().await?, 1);
    }
    world.s3.behave(Mode::Works);
    let (saved, _) = world.follow(&first, done()).await?;
    assert_eq!(saved.status, BackupStatus::Succeeded);
    // It counts for the second run. The third one begins now.
    for _ in 0..2 {
        backups::move_along(&Resolver::default()).await?;
        assert_eq!(count().await?, 2);
    }
    assert_eq!(plan(&world.site).await?.next_run_at, Some(due.plus(18.hours())));
    Ok(())
}

/// Whether the second run of the day begins, when the server worked this long on the two tries of the
/// first one and storage took the backup only after the second run was due.
async fn begins_after(app: Application, first_try: i64, second_try: i64) -> laravel::Result<bool> {
    let (world, first, _, due) = every_six_hours(app).await?;
    world.app.travel(first_try.minutes());
    world
        .follow(&first, job(&first, "failed", 1, "\"dump_failed\""))
        .await?;
    world.app.travel(11.minutes());
    let second = world.latest().await?;
    let (runner, started) = world.start(&second).await?;
    assert!(started);
    let second = Backup::find_or_fail(second.id).await?;
    let file = work(&upload(&runner), b"a small dump");
    let done = || job(&second, "succeeded", file.len(), "null");
    world.app.travel(second_try.minutes());
    world.s3.behave(Mode::RefusesParts(503, "SlowDown"));
    assert!(world.follow(&second, done()).await?.1);
    world.app.travel_to(due.plus(8.hours()));
    world.s3.behave(Mode::Works);
    let (saved, _) = world.follow(&second, done()).await?;
    assert_eq!(saved.status, BackupStatus::Succeeded);
    backups::move_along(&Resolver::default()).await?;
    Ok(count().await? == 3)
}

#[laravel::test(app = local_storage)]
async fn a_try_that_failed_at_once_is_no_work(app: Application) -> laravel::Result<()> {
    assert!(begins_after(app, 0, 200).await?);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn both_tries_count_as_work(app: Application) -> laravel::Result<()> {
    assert!(!begins_after(app, 200, 170).await?);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_run_that_a_person_stopped_does_not_begin_again(app: Application) -> laravel::Result<()> {
    let (world, first, _, due) = every_six_hours(app).await?;
    world.app.travel_to(due.plus(6.hours()).plus(1.minute()));
    backups::move_along(&Resolver::default()).await?;
    let remote = support::FakeRemote::new();
    remote.runner.on_key("job.stop", job(&first, "stopped", 5, "null"));
    remote.install(&world.app);
    world
        .app
        .delete(format!("/backups/{}/run", first.public_id))
        .acting_as(&world.owner)
        .await
        .assert_redirect();
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(count().await?, 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_persons_backup_that_began_long_before_the_night_does_not_count(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let due = plan(&world.site).await?.next_run_at.unwrap();
    world.app.travel_to(due.minus(3.hours()));
    let (own, file) = world.sent().await?;
    world.app.travel_to(due.plus(1.minute()));
    world.follow(&own, job(&own, "succeeded", file.len(), "null")).await?;
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(
        (count().await?, world.latest().await?.trigger),
        (2, BackupTrigger::Schedule)
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_scheduled_backup_gets_one_second_try(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let first = next_night(&world).await?;
    // The server restarted, so the job ended without a result.
    world.start(&first).await?;
    let running = Backup::find_or_fail(first.id).await?;
    world
        .follow(&running, job(&running, "failed", 1, "\"interrupted\""))
        .await?;
    let second = world.latest().await?;
    assert_eq!((second.status, second.attempt), (BackupStatus::Queued, 2));
    assert!(plan(&world.site).await?.failing_since.is_none());

    // The server rests a moment first.
    assert!(!world.start(&second).await?.1);
    world.app.travel(11.minutes());
    fail(&world, &second).await?;
    assert_eq!(count().await?, 2, "there is no third try");
    assert!(plan(&world.site).await?.failing_since.is_some());
    assert!(diary().await?.contains(&"backup.finish failed".to_owned()));

    // Backups never pause: the next night tries again, and a good one ends it.
    let next = next_night(&world).await?;
    assert_eq!((next.attempt, next.status), (1, BackupStatus::Queued));
    succeed(&world, &next).await?;
    assert!(plan(&world.site).await?.failing_since.is_none());
    Ok(())
}

async fn deploy(world: &World, status: DeploymentStatus) -> laravel::Result<Deployment> {
    let release = Release::factory().recycle(&world.site).create().await?;
    create!(Deployment {
        team_id: world.team.id,
        site_id: world.site.id,
        release_id: release.id,
        trigger: Trigger::Manual,
        actor: "Ada",
        status,
    })
    .await
}

/// A deploy that stops the running backup and ends.
async fn deploy_over(world: &World, backup: &Backup) -> laravel::Result<()> {
    let mut deployment = deploy(world, DeploymentStatus::Running).await?;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", job(backup, "stopped", 5, "null"));
    backups::give_way(&remote(&runner), &Resolver::default(), &world.site).await?;
    let again = world.latest().await?;
    assert!(!world.start(&again).await?.1, "the deploy goes first");
    update!(deployment {
        status: DeploymentStatus::Succeeded,
        finished_at: laravel::now().timestamp()
    })
    .await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_deploys_stop_waits_for_a_quiet_moment(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let first = next_night(&world).await?;
    world.start(&first).await?;
    let first = Backup::find_or_fail(first.id).await?;
    deploy_over(&world, &first).await?;

    // After one deploy it runs again at once.
    let second = world.latest().await?;
    assert_eq!(
        (second.deploy_stops, second.attempt, second.trigger),
        (1, 1, BackupTrigger::Schedule)
    );
    assert!(world.start(&second).await?.1);
    let second = Backup::find_or_fail(second.id).await?;
    world.app.travel(1.minute());
    deploy_over(&world, &second).await?;

    // After two, it waits until there was no deploy for 30 minutes.
    let third = world.latest().await?;
    assert_eq!(third.deploy_stops, 2);
    world.app.travel(20.minutes());
    assert!(!world.start(&third).await?.1);
    let mut late = deploy(&world, DeploymentStatus::Succeeded).await?;
    update!(late {
        finished_at: laravel::now().timestamp()
    })
    .await?;
    world.app.travel(20.minutes());
    assert!(!world.start(&third).await?.1, "a new deploy starts the wait again");
    world
        .app
        .get("/backups?view=history")
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("view", "history")
        .first("backups", |row| {
            row.equals("deploy_stops", 2).equals("status", "queued").etc()
        });
    world.app.travel(11.minutes());
    assert!(world.start(&third).await?.1);
    assert!(!diary().await?.iter().any(|line| line.starts_with("backup.finish")));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_deploy_is_told_from_a_failure_whoever_hears_of_the_end_first(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let backup = next_night(&world).await?;
    world.start(&backup).await?;
    let backup = Backup::find_or_fail(backup.id).await?;
    // The deploy asked the server to stop it, and the minute's check hears it first.
    update!(Backup::query().filter(Backup::id.eq(backup.id)) {
        stopping: Some(app::models::StopCause::Deploy)
    })
    .await?;
    let (stopped, _) = world.follow(&backup, job(&backup, "stopped", 5, "null")).await?;
    assert_eq!(stopped.status, BackupStatus::Stopped);
    let again = world.latest().await?;
    assert_eq!((again.deploy_stops, again.attempt), (1, 1));

    // Stopped on the server by nobody the panel knows: that is a run without a result.
    world.start(&again).await?;
    let again = Backup::find_or_fail(again.id).await?;
    let (failed, _) = world.follow(&again, job(&again, "stopped", 5, "null")).await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert_eq!(world.latest().await?.attempt, 2);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn turning_it_off_calls_off_what_waits(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let waiting = next_night(&world).await?;
    set(&world, &world.owner, &[world.site.public_id], "off", 14)
        .await
        .assert_redirect();
    assert_eq!(Backup::find_or_fail(waiting.id).await?.status, BackupStatus::Stopped);
    let off = plan(&world.site).await?;
    assert_eq!((off.every, off.next_run_at), (BackupEvery::Off, None));
    world.app.travel(5.days());
    backups::move_along(&Resolver::default()).await?;
    backup_plans::tell().await?;
    assert_eq!((count().await?, messages().await?.len()), (1, 0));

    // On again: from now, in the zone of who turns it on, with the last choice as a start.
    world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .header("cookie", "sokmo_timezone=Europe%2FBerlin")
        .json(json!({
            "sites": [world.site.public_id], "every": "six_hours", "keep_days": 14, "storage": world.connection.public_id,
        }))
        .await
        .assert_redirect();
    let on = plan(&world.site).await?;
    assert_eq!((on.id, on.time_zone.as_str()), (off.id, "Europe/Berlin"));
    let next = on.next_run_at.unwrap();
    assert!(next > laravel::now().timestamp() && next <= laravel::now().plus(6.hours()).timestamp());
    // A change of an active plan keeps its zone.
    set(&world, &world.owner, &[world.site.public_id], "daily", 30)
        .await
        .assert_redirect();
    let changed = plan(&world.site).await?;
    assert_eq!((changed.time_zone.as_str(), changed.keep_days), ("Europe/Berlin", 30));
    assert_eq!(changed.turned_on_at, on.turned_on_at);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_a_gone_worker_took_goes_with_the_schedule(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let mut waiting = next_night(&world).await?;
    update!(waiting {
        claimed_at: Some(laravel::now().timestamp())
    })
    .await?;
    set(&world, &world.owner, &[world.site.public_id], "off", 14)
        .await
        .assert_redirect();
    // Turning it on again is a new schedule, and does not bring this one back.
    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_redirect();
    world.app.travel(32.minutes());
    let asked = world.s3.seen().len();
    let (runner, started) = world.start(&waiting).await?;
    assert!(!started && runner.keys().is_empty());
    assert_eq!(world.s3.seen().len(), asked);
    let stopped = Backup::find_or_fail(waiting.id).await?;
    assert_eq!(
        (stopped.status, stopped.error.as_deref()),
        (BackupStatus::Stopped, Some("The schedule was turned off."))
    );
    assert_eq!(
        count().await?,
        2,
        "there is no second try, only the first copy of the new schedule"
    );
    let first = world.latest().await?;
    assert_eq!((first.status, first.first), (BackupStatus::Queued, true));

    // A person needs no schedule.
    set(&world, &world.owner, &[world.site.public_id], "off", 14)
        .await
        .assert_redirect();
    let own = world.request().await?;
    assert!(world.start(&own).await?.1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_a_worker_prepares_goes_with_the_schedule(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let waiting = next_night(&world).await?;
    let runner = server("0.12.0");
    runner.on_key("job.start", job(&waiting, "running", 0, "null"));
    let mut slow = remote(&runner);
    let pause = slow.pause("agent.version");
    let resolver = Resolver::default();
    let off = async {
        pause.started.notified().await;
        let answer = set(&world, &world.owner, &[world.site.public_id], "off", 14).await;
        pause.resume.notify_one();
        answer
    };
    let (started, off) = tokio::join!(Box::pin(backups::start(&slow, &resolver, waiting.id)), Box::pin(off));
    off.assert_redirect();
    started?;
    assert!(!runner.keys().contains(&"job.start".to_owned()), "{:?}", runner.keys());
    let stopped = Backup::find_or_fail(waiting.id).await?;
    assert_eq!(
        (stopped.status, stopped.error.as_deref(), stopped.upload_open),
        (BackupStatus::Stopped, Some("The schedule was turned off."), false)
    );
    assert!(world.s3.is_empty(), "nothing stays in storage");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_second_try_belongs_to_the_schedule_of_the_first(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    let first = next_night(&world).await?;
    world.start(&first).await?;
    world.app.travel(1.minute());
    set(&world, &world.owner, &[world.site.public_id], "off", 14)
        .await
        .assert_redirect();
    // The new schedule goes elsewhere, so it does not take this one over.
    world.connection = s3::connection(&world.team, &world.s3.endpoint).await?;
    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_redirect();
    let first = Backup::find_or_fail(first.id).await?;
    let (failed, _) = world
        .follow(&first, job(&first, "failed", 1, "\"dump_failed\""))
        .await?;
    assert_eq!(failed.status, BackupStatus::Failed);
    assert_eq!(count().await?, 2, "there is no second try");
    let next = world.latest().await?;
    assert_eq!(
        (next.first, next.attempt, next.storage_connection_id),
        (true, 1, Some(world.connection.id))
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_failure_is_told_once_and_so_is_the_end_of_it(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let both = channel(&world, "both", vec![EventType::BackupFailed, EventType::BackupMissing]).await?;
    // Only bad news of the worst kind, and only about failures.
    let mut strict = channel(&world, "strict", vec![EventType::BackupFailed]).await?;
    update!(strict {
        min_severity: MinSeverity::Danger
    })
    .await?;
    channel(&world, "other", vec![EventType::SiteDown]).await?;

    let first = next_night(&world).await?;
    fail(&world, &first).await?;
    backup_plans::tell().await?;
    assert!(messages().await?.is_empty(), "the second try can still work");
    world.app.travel(11.minutes());
    fail(&world, &world.latest().await?).await?;
    let (one, two) = tokio::join!(Box::pin(backup_plans::tell()), Box::pin(backup_plans::tell()));
    one.and(two)?;
    let failed = format!("Backup of {} failed", world.site.name);
    assert_eq!(
        messages().await?,
        [failed.clone(), failed.clone()],
        "one for each channel"
    );
    let delivery = Delivery::query().first_or_fail().await?;
    let message = serde_json::to_value(&delivery.message)?;
    assert!(message["url"].as_str().unwrap().ends_with("/backups"));
    assert!(message["text"].as_str().unwrap().starts_with("It failed twice."));

    // The next night fails too. That is not news.
    bad_night(&world).await?;
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 2);

    // Two days after it was turned on there is no good backup. That is news, once.
    world.app.travel_to(at("2026-12-24T12:01:00Z"));
    backup_plans::tell().await?;
    backup_plans::tell().await?;
    let missing = format!("No recent backup of {}", world.site.name);
    assert_eq!(messages().await?[2..], [missing]);

    let good = next_night(&world).await?;
    succeed(&world, &good).await?;
    let (one, two) = tokio::join!(Box::pin(backup_plans::tell()), Box::pin(backup_plans::tell()));
    one.and(two)?;
    let works = format!("Backups of {} are working again", world.site.name);
    assert_eq!(messages().await?[3..], [works.clone(), works], "one for each channel");
    world.app.travel(3.hours());
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 5);
    assert_eq!(
        Delivery::query()
            .filter(Delivery::channel_id.eq(both.id))
            .count()
            .await?,
        3
    );

    // A new failure is news again.
    bad_night(&world).await?;
    backup_plans::tell().await?;
    assert_eq!(messages().await?[5..], [failed.clone(), failed]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn no_good_backup_looks_only_at_the_last_good_one(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupMissing]).await?;
    let good = next_night(&world).await?;
    let good = succeed(&world, &good).await?;
    // The queue is dead: no backup starts, and none fails.
    let finished = good.finished_at.unwrap();
    world.app.travel_to(finished.plus(47.hours()));
    backup_plans::tell().await?;
    assert!(messages().await?.is_empty());
    world.app.travel_to(finished.plus(49.hours()));
    backup_plans::tell().await?;
    let missing = format!("No recent backup of {}", world.site.name);
    assert_eq!(messages().await?, std::slice::from_ref(&missing));
    world.app.travel(10.days());
    backup_plans::tell().await?;
    assert_eq!(messages().await?, std::slice::from_ref(&missing));

    // A person's own backup is a good one too.
    let own = world.request().await?;
    succeed(&world, &own).await?;
    backup_plans::tell().await?;
    let works = format!("Backups of {} are working again", world.site.name);
    assert_eq!(messages().await?, [missing, works]);
    Ok(())
}

/// From now on a person's backup goes to another bucket than the one of the schedule.
async fn chosen_elsewhere(world: &mut World) -> laravel::Result<()> {
    world.connection = s3::connection(&world.team, &world.s3.endpoint).await?;
    Ok(())
}

/// The schedule cannot reach its own bucket, and a copy somewhere else says nothing about that.
#[laravel::test(app = local_storage)]
async fn a_copy_in_another_bucket_does_not_hide_a_broken_schedule(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    let planned = world.connection.id;
    channel(&world, "pager", vec![EventType::BackupFailed]).await?;
    let good = next_night(&world).await?;
    succeed(&world, &good).await?;
    bad_night(&world).await?;
    backup_plans::tell().await?;
    let failed = format!("Backup of {} failed", world.site.name);
    assert_eq!(messages().await?, std::slice::from_ref(&failed));
    let since = plan(&world.site).await?.failing_since;
    assert!(since.is_some());

    let due = plan(&world.site).await?.next_run_at.unwrap();
    world.app.travel_to(due.minus(15.minutes()));
    let reason = world.latest().await?.error;
    chosen_elsewhere(&mut world).await?;
    let refused = world.request().await?;
    let refused = fail_with(&world, &refused, "upload_refused").await?;
    assert_ne!(refused.storage_connection_id, Some(planned));
    assert!(reason.is_some() && refused.error != reason);
    let own = world.request().await?;
    let own = succeed(&world, &own).await?;
    assert_ne!(own.storage_connection_id, Some(planned));
    assert_eq!(
        plan(&world.site).await?.failing_since,
        since,
        "its own bucket still fails"
    );
    // The newest copy is good, and the page still says why the schedule fails.
    let page = async || {
        world
            .app
            .get(format!("/sites/{}/backups", world.site.public_id))
            .acting_as(&world.owner)
            .await
            .assert_ok()
            .assert_inertia()
    };
    page()
        .await
        .equals("backups.rows.0.status", "succeeded")
        .equals("backups.plan.failing", true)
        .equals("backups.plan.failing_because", reason);
    world.app.travel(1.hour());
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 1, "nothing works again");

    let next = next_night(&world).await?;
    assert_eq!(
        (next.trigger, next.status, next.storage_connection_id),
        (BackupTrigger::Schedule, BackupStatus::Queued, Some(planned))
    );
    succeed(&world, &next).await?;
    assert!(plan(&world.site).await?.failing_since.is_none());
    page()
        .await
        .equals("backups.plan.failing", false)
        .equals("backups.plan.failing_because", serde_json::Value::Null);
    backup_plans::tell().await?;
    let works = format!("Backups of {} are working again", world.site.name);
    assert_eq!(messages().await?, [failed, works]);
    Ok(())
}

/// A bucket refused a copy long ago and works again. A schedule that fails elsewhere and comes back to it does
/// not fail because of that.
#[laravel::test(app = local_storage)]
async fn an_old_failure_does_not_explain_why_the_schedule_fails_now(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    let home = world.connection.clone();
    let old = world.request().await?;
    fail_with(&world, &old, "upload_refused").await?;
    let good = world.request().await?;
    succeed(&world, &good).await?;
    // The first copy in the other bucket would wait for its restore test.
    BackupRestore::query().delete().await?;

    let site = world.site.public_id;
    chosen_elsewhere(&mut world).await?;
    set(&world, &world.owner, &[site], "daily", 14).await.assert_redirect();
    bad_night(&world).await?;
    world.connection = home.clone();
    set(&world, &world.owner, &[site], "daily", 14).await.assert_redirect();
    let now = plan(&world.site).await?;
    assert_eq!(now.storage_connection_id, Some(home.id));
    assert!(now.failing_since.is_some(), "nothing worked since");

    let because = async || {
        let plan = plan(&world.site).await?;
        backup_plans::failing_because(&world.site, &plan).await
    };
    assert_eq!(because().await?, None);
    // What fails there from now on does explain it.
    world.app.travel(1.minute());
    let own = world.request().await?;
    let own = fail(&world, &own).await?;
    assert!(own.error.is_some());
    assert_eq!(because().await?, own.error);
    Ok(())
}

/// Somebody sends a copy to another bucket while the second try of the schedule waits. The schedule still gets
/// that try in its own bucket, however the other copy ends, and hears nothing of a failure over there.
#[laravel::test(app = local_storage)]
async fn a_copy_in_another_bucket_leaves_the_schedule_its_second_try(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    let place = world.connection.id;
    channel(&world, "pager", vec![EventType::BackupFailed]).await?;
    let good = next_night(&world).await?;
    succeed(&world, &good).await?;
    let home = world.connection.clone();
    for works in [true, false] {
        world.connection = home.clone();
        let first = next_night(&world).await?;
        fail(&world, &first).await?;
        let waits = world.latest().await?;
        assert_eq!((waits.attempt, waits.storage_connection_id), (2, Some(place)));

        chosen_elsewhere(&mut world).await?;
        let own = world.request().await?;
        assert_eq!(own.trigger, BackupTrigger::Manual);
        if works {
            succeed(&world, &own).await?;
        } else {
            world.start(&own).await?;
            let own = Backup::find_or_fail(own.id).await?;
            world.app.travel(20.minutes());
            world.follow(&own, job(&own, "failed", 1, "\"dump_failed\"")).await?;
        }
        assert!(plan(&world.site).await?.failing_since.is_none(), "it says nothing");

        let again = world.latest().await?;
        assert_eq!(
            again.worked_before, waits.worked_before,
            "the other copy is no try of it"
        );
        assert_eq!(
            (again.trigger, again.status, again.attempt, again.storage_connection_id),
            (BackupTrigger::Schedule, BackupStatus::Queued, 2, Some(place))
        );
        assert_eq!(again.actor, "The schedule");
        world.app.travel(11.minutes());
        let rows = count().await?;
        if works {
            succeed(&world, &again).await?;
        } else {
            fail(&world, &again).await?;
            assert!(plan(&world.site).await?.failing_since.is_some());
        }
        assert_eq!(count().await?, rows, "there is no third try");
    }
    backup_plans::tell().await?;
    assert_eq!(messages().await?, [format!("Backup of {} failed", world.site.name)]);
    Ok(())
}

/// In the same bucket it is the second try, as before.
#[laravel::test(app = local_storage)]
async fn a_person_who_does_not_wait_takes_the_second_try_over(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let good = next_night(&world).await?;
    succeed(&world, &good).await?;
    let first = next_night(&world).await?;
    fail(&world, &first).await?;
    let rows = count().await?;
    let own = world.request().await?;
    assert_eq!((own.trigger, own.attempt), (BackupTrigger::Manual, 2));
    fail(&world, &own).await?;
    assert_eq!(count().await?, rows);
    assert!(plan(&world.site).await?.failing_since.is_some());
    Ok(())
}

/// The first try went to the old bucket and the second one to the new one, which then becomes that of the schedule.
/// There it was the first failure, whether the schedule just moved or was turned off and on.
#[laravel::test(app = local_storage)]
async fn two_failures_count_only_in_the_same_bucket(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupFailed]).await?;
    for again in [false, true] {
        let good = next_night(&world).await?;
        succeed(&world, &good).await?;
        // Opening that one goes before the next first copy, and is not what this is about.
        BackupRestore::query().delete().await?;
        let first = next_night(&world).await?;
        fail(&world, &first).await?;
        chosen_elsewhere(&mut world).await?;
        let own = world.request().await?;
        assert_eq!((own.trigger, own.attempt), (BackupTrigger::Manual, 2));
        world.start(&own).await?;
        let sites = [world.site.public_id];
        if again {
            set(&world, &world.owner, &sites, "off", 14).await.assert_redirect();
            world.app.travel(1.minute());
        }
        set(&world, &world.owner, &sites, "daily", 14).await.assert_redirect();

        let own = Backup::find_or_fail(own.id).await?;
        world.app.travel(20.minutes());
        world.follow(&own, job(&own, "failed", 1, "\"dump_failed\"")).await?;
        assert!(plan(&world.site).await?.failing_since.is_none(), "again: {again}");
        backup_plans::tell().await?;
        assert!(messages().await?.is_empty());
        let second = world.latest().await?;
        assert_eq!(
            (
                second.trigger,
                second.status,
                second.attempt,
                second.storage_connection_id
            ),
            (
                BackupTrigger::Schedule,
                BackupStatus::Queued,
                2,
                Some(world.connection.id)
            ),
            "again: {again}"
        );
        assert!(second.start_after.unwrap() > laravel::now().plus(9.minutes()).timestamp());
        assert!(second.worked_before >= 20 * 60, "the first try over there was work too");

        world.app.travel(11.minutes());
        let rows = count().await?;
        fail(&world, &second).await?;
        assert!(plan(&world.site).await?.failing_since.is_some());
        assert_eq!(count().await?, rows, "there is no third try");
        // The next round begins without this failure.
        update!(BackupPlan::query().filter(BackupPlan::site_id.eq(world.site.id)) {
            failing_since: None::<Timestamp>
        })
        .await?;
    }
    Ok(())
}

/// The dialog says that only the entry in the list goes away.
#[laravel::test(app = local_storage)]
async fn a_failed_entry_that_is_removed_leaves_the_second_try(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-22T12:00:00Z"));
    let mut world = World::ready(app).await?;
    let own = world.request().await?;
    succeed(&world, &own).await?;
    // The copy from a moment ago counts as the first one, so the schedule has none of its own yet.
    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_redirect();
    assert_eq!(count().await?, 1);
    let place = world.connection.id;

    let first = next_night(&world).await?;
    let mut failed = fail(&world, &first).await?;
    chosen_elsewhere(&mut world).await?;
    let own = world.request().await?;
    world.start(&own).await?;
    failed.load(Backup::storage_connection).await?;
    let removed = backups::remove(&world.owner, &Resolver::default(), &failed, false).await?;
    assert!(removed.is_ok());
    let own = Backup::find_or_fail(own.id).await?;
    world.follow(&own, job(&own, "failed", 1, "\"dump_failed\"")).await?;

    let second = world.latest().await?;
    assert_eq!(
        (
            second.trigger,
            second.status,
            second.attempt,
            second.storage_connection_id
        ),
        (BackupTrigger::Schedule, BackupStatus::Queued, 2, Some(place))
    );
    assert!(second.start_after.unwrap() > laravel::now().plus(9.minutes()).timestamp());
    assert!(!second.first, "there is a good copy in that bucket");
    Ok(())
}

/// The second try of a schedule that somebody turned off still runs, and there is a new schedule for another bucket.
/// Its failure says nothing about the new one.
#[laravel::test(app = local_storage)]
async fn a_failure_of_the_schedule_before_is_none_of_the_new_one(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupFailed]).await?;
    let first = next_night(&world).await?;
    fail(&world, &first).await?;
    world.app.travel(11.minutes());
    let second = world.latest().await?;
    assert_eq!(second.attempt, 2);
    world.start(&second).await?;

    world.app.travel(1.minute());
    set(&world, &world.owner, &[world.site.public_id], "off", 14)
        .await
        .assert_redirect();
    chosen_elsewhere(&mut world).await?;
    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_redirect();
    let second = Backup::find_or_fail(second.id).await?;
    world
        .follow(&second, job(&second, "failed", 1, "\"dump_failed\""))
        .await?;
    assert!(plan(&world.site).await?.failing_since.is_none());
    backup_plans::tell().await?;
    assert!(messages().await?.is_empty());

    // The new one makes its own beginning, and its own second failure counts.
    let next = world.latest().await?;
    assert_eq!(
        (next.first, next.attempt, next.storage_connection_id),
        (true, 1, Some(world.connection.id))
    );
    fail(&world, &next).await?;
    world.app.travel(11.minutes());
    fail(&world, &world.latest().await?).await?;
    assert!(plan(&world.site).await?.failing_since.is_some());
    Ok(())
}

/// Nobody waits for the second try of a schedule that is off by then.
#[laravel::test(app = local_storage)]
async fn a_copy_in_another_bucket_brings_no_try_back_that_was_called_off(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    let good = next_night(&world).await?;
    succeed(&world, &good).await?;
    let first = next_night(&world).await?;
    fail(&world, &first).await?;
    let home = world.connection.clone();
    chosen_elsewhere(&mut world).await?;
    let own = world.request().await?;
    let rows = count().await?;
    let elsewhere = std::mem::replace(&mut world.connection, home);
    set(&world, &world.owner, &[world.site.public_id], "off", 14)
        .await
        .assert_redirect();
    world.connection = elsewhere;
    succeed(&world, &own).await?;
    assert_eq!(count().await?, rows);
    Ok(())
}

/// Nothing fails when the queue is dead. A person's copy ends "no good backup", but the schedule does not work
/// again before one of its own bucket is good.
#[laravel::test(app = local_storage)]
async fn a_copy_in_another_bucket_does_not_say_that_the_schedule_works_again(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupMissing]).await?;
    let good = next_night(&world).await?;
    let good = succeed(&world, &good).await?;
    world.app.travel_to(good.finished_at.unwrap().plus(49.hours()));
    backup_plans::tell().await?;
    let missing = format!("No recent backup of {}", world.site.name);
    assert_eq!(messages().await?, std::slice::from_ref(&missing));

    let planned = world.connection.clone();
    chosen_elsewhere(&mut world).await?;
    let own = world.request().await?;
    succeed(&world, &own).await?;
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 1);

    world.connection = planned;
    let own = world.request().await?;
    succeed(&world, &own).await?;
    backup_plans::tell().await?;
    let works = format!("Backups of {} are working again", world.site.name);
    assert_eq!(messages().await?, [missing, works]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_late_backup_does_not_put_off_the_alert(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupMissing]).await?;
    let first = next_night(&world).await?;
    let began = succeed(&world, &first).await?.started_at.unwrap();
    world.app.travel_to(began.plus(30.hours()));
    let (own, file) = world.sent().await?;
    world.app.travel_to(began.plus(49.hours()));
    backup_plans::tell().await?;
    let missing = format!("No recent backup of {}", world.site.name);
    assert_eq!(messages().await?, std::slice::from_ref(&missing));

    // It began before the alert, and is good only now. That is still good news.
    world.app.travel_to(began.plus(50.hours()));
    world.follow(&own, job(&own, "succeeded", file.len(), "null")).await?;
    backup_plans::tell().await?;
    let works = format!("Backups of {} are working again", world.site.name);
    assert_eq!(messages().await?, [missing.clone(), works.clone()]);

    // Its data is two days old before the end of it is.
    world.app.travel_to(began.plus(77.hours()));
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 2);
    world.app.travel_to(began.plus(79.hours()));
    backup_plans::tell().await?;
    assert_eq!(messages().await?, [missing.clone(), works, missing]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn many_sites_share_a_message(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupFailed, EventType::BackupMissing]).await?;
    let mut sites = vec![world.site.public_id];
    for _ in 0..7 {
        sites.push(site(&world.team).await?.public_id);
    }
    set(&world, &world.owner, &sites, "daily", 14).await.assert_redirect();
    let now = laravel::now().timestamp();
    let break_down = async |sites: &[Uuid]| {
        let ids = Site::query()
            .filter(Site::public_id.is_in(sites))
            .pluck(Site::id)
            .await?;
        update!(BackupPlan::query().filter(BackupPlan::site_id.is_in(ids)) { failing_since: Some(now) }).await
    };
    break_down(&sites[..1]).await?;
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 1);
    // The others follow within the hour and wait for it to end, together.
    break_down(&sites[1..]).await?;
    world.app.travel(30.minutes());
    backup_plans::tell().await?;
    assert_eq!(messages().await?.len(), 1);
    world.app.travel(31.minutes());
    backup_plans::tell().await?;
    backup_plans::tell().await?;
    assert_eq!(messages().await?[1..], ["Backups of 7 sites failed"]);
    let message = serde_json::to_value(
        &Delivery::query()
            .order_by(Delivery::id.desc())
            .first_or_fail()
            .await?
            .message,
    )?;
    assert!(message["url"].as_str().unwrap().ends_with("/backups"));
    assert!(message["facts"][0]["value"].as_str().unwrap().ends_with("and 2 more"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn many_sites_are_planned_at_once(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut ids = vec![world.site.public_id];
    for _ in 0..3 {
        ids.push(site(&world.team).await?.public_id);
    }
    let without = Site::factory().recycle(&world.team).create().await?;
    ids.push(without.public_id);
    let saved = set(&world, &world.owner, &ids, "daily", 14).await;
    saved.assert_redirect();
    let page = world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .with_cookies_from(&saved)
        .await;
    page.assert_inertia().flash(
        "success",
        "Backing up 4 sites every day. Backups stay for 14 days. The first copies start now, one site at a time on \
         each server. Skipped 1 site without a database.",
    );
    assert_eq!(BackupPlan::query().count().await?, 4);
    assert_eq!(diary().await?.last().unwrap(), "backup.plan succeeded");
    // The same choice again changes nothing and leaves no trace.
    let lines = diary().await?.len();
    set(&world, &world.owner, &ids, "daily", 14).await.assert_redirect();
    assert_eq!(diary().await?.len(), lines);

    let page = world.app.get("/backups").acting_as(&world.owner).await;
    page.assert_inertia()
        .equals("view", "sites")
        .has_count("sites", 4)
        .equals("without_database", 1)
        .first("sites", |site| {
            site.equals("state", "pending")
                .equals("every", "daily")
                .equals("last_good_at", json!(null))
                .etc()
        });
    // Two days without a good one is a problem, as for the alert.
    world.app.travel(3.days());
    world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .first("sites", |site| site.equals("state", "problem").etc());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_plan_needs_the_key_a_bucket_and_a_database(app: Application) -> laravel::Result<()> {
    let world = World::new(app).await?;
    let site = [world.site.public_id];
    set(&world, &world.owner, &site, "daily", 14)
        .await
        .assert_status(422)
        .assert_invalid(&["plan"]);
    world.save_key().await?;
    set(&world, &world.owner, &site, "daily", 13)
        .await
        .assert_status(422)
        .assert_invalid(&["keep_days"]);
    set(&world, &world.owner, &site, "hourly", 14).await.assert_status(422);
    set(&world, &world.owner, &[], "daily", 14)
        .await
        .assert_status(422)
        .assert_invalid(&["sites"]);
    world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .json(json!({ "sites": site, "every": "daily" }))
        .await
        .assert_status(422)
        .assert_invalid(&["storage"]);
    assert_eq!(BackupPlan::query().count().await?, 0);
    // Without the browser's zone it is UTC.
    world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .json(json!({ "sites": site, "every": "daily", "storage": world.connection.public_id }))
        .await
        .assert_redirect();
    let plan = plan(&world.site).await?;
    assert_eq!((plan.time_zone.as_str(), plan.keep_days), ("UTC", 14));

    // The bucket of a plan stays, also before the first backup.
    let path = format!("/storage/{}", world.connection.public_id);
    let remove = async || world.app.delete(&path).acting_as(&world.owner).json(json!({})).await;
    remove().await.assert_status(422).assert_invalid(&["storage"]);
    set(&world, &world.owner, &site, "off", 14).await.assert_redirect();
    remove().await.assert_redirect();
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn each_role_plans_what_it_may(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let ids = [world.site.public_id];
    let member = async |role| User::factory().recycle(&world.team).with_role(role).create().await;

    let viewer = member(TeamRole::Viewer).await?;
    set(&world, &viewer, &ids, "daily", 14).await.assert_status(403);
    world
        .app
        .get("/backups")
        .acting_as(&viewer)
        .await
        .assert_inertia()
        .equals("can_plan", false)
        .has_count("sites", 1);

    let deployer = member(TeamRole::Deployer).await?;
    set(&world, &deployer, &ids, "daily", 30).await.assert_redirect();
    // A shorter time deletes backups, and only an admin deletes backups. Going over "off" does not help.
    let shorten = async || set(&world, &deployer, &ids, "daily", 7).await;
    shorten().await.assert_status(422).assert_invalid(&["keep_days"]);
    set(&world, &deployer, &ids, "off", 7).await.assert_redirect();
    assert_eq!(plan(&world.site).await?.keep_days, 30);
    shorten().await.assert_status(422).assert_invalid(&["keep_days"]);
    set(&world, &deployer, &ids, "six_hours", 90).await.assert_redirect();
    for role in [TeamRole::Admin, TeamRole::Owner] {
        let keep = if role == TeamRole::Admin { 14 } else { 7 };
        set(&world, &member(role).await?, &ids, "daily", keep)
            .await
            .assert_redirect();
        assert_eq!(plan(&world.site).await?.keep_days, keep);
    }

    // Another team's site and bucket do not exist for a stranger, and one of them spoils the rest.
    let (stranger, team) = support::owner().await?;
    set(&world, &stranger, &ids, "off", 14).await.assert_status(404);
    let own = site(&team).await?;
    set(&world, &stranger, &[own.public_id, ids[0]], "off", 14)
        .await
        .assert_status(404);
    set(&world, &stranger, &[own.public_id], "daily", 14)
        .await
        .assert_status(422)
        .assert_invalid(&["storage"]);
    world
        .app
        .get("/backups")
        .acting_as(&stranger)
        .await
        .assert_inertia()
        .has_count("sites", 1)
        .has_count("storage", 0);
    assert_eq!(plan(&world.site).await?.every, BackupEvery::Daily);
    Ok(())
}

/// Older backups go when the time gets shorter, as when somebody deletes one. The rest of a plan deletes nothing.
#[laravel::test(app = local_storage)]
async fn only_a_shorter_time_asks_who_you_are(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (owner, ids) = (&world.owner, [world.site.public_id]);
    for (every, keep) in [
        ("daily", 30),
        ("six_hours", 30),
        ("daily", 90),
        ("off", 7),
        ("daily", 90),
    ] {
        put(&world, owner, &ids, every, keep).await.assert_redirect();
    }
    for every in ["daily", "six_hours"] {
        put(&world, owner, &ids, every, 30)
            .await
            .assert_status(423)
            .assert_header("x-sokmo-confirm", "password");
    }
    let kept = plan(&world.site).await?;
    assert_eq!((kept.keep_days, kept.every), (90, BackupEvery::Daily));
    set(&world, owner, &ids, "daily", 30).await.assert_redirect();
    assert_eq!(plan(&world.site).await?.keep_days, 30);
    Ok(())
}

/// A site that is being removed keeps its plan as it is, so nothing gets shorter.
#[laravel::test(app = local_storage)]
async fn a_site_that_is_being_removed_does_not_ask_who_you_are(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut going = site(&world.team).await?;
    set(&world, &world.owner, &[going.public_id], "daily", 90)
        .await
        .assert_redirect();
    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_redirect();
    update!(going {
        removing_at: laravel::now()
    })
    .await?;
    put(
        &world,
        &world.owner,
        &[going.public_id, world.site.public_id],
        "daily",
        30,
    )
    .await
    .assert_redirect();
    assert_eq!(plan(&going).await?.keep_days, 90);
    assert_eq!(plan(&world.site).await?.keep_days, 30);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_busy_server_takes_its_backups_one_by_one(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let mut neighbour = site(&world.team).await?;
    update!(neighbour {
        server_id: world.site.server_id
    })
    .await?;
    set(&world, &world.owner, &[neighbour.public_id], "daily", 14)
        .await
        .assert_redirect();
    // One for the first copy of each, and tonight one more.
    world.queue.assert_pushed_times::<StartBackup>(2);
    world.app.travel(1.day());
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<StartBackup>(4);
    let both = Backup::query().order_by(Backup::id).get().await?;
    assert_eq!(both.len(), 2);
    assert!(world.start(&both[0]).await?.1);
    assert!(!world.start(&both[1]).await?.1);
    // While one runs, the other does not even ask.
    backups::move_along(&Resolver::default()).await?;
    world.queue.assert_pushed_times::<StartBackup>(4);
    assert_eq!(Server::query().count().await?, 2);

    // It has no day to start in: a server can be away for longer, and the alert covers that.
    world.app.travel(2.days());
    backups::move_along(&Resolver::default()).await?;
    assert_eq!(Backup::find_or_fail(both[1].id).await?.status, BackupStatus::Queued);
    Ok(())
}

async fn new_sites(world: &World, every: &str, on: bool) -> laravel::testing::TestResponse {
    world
        .app
        .put("/backup-plans")
        .acting_as(&world.owner)
        .json(json!({
            "sites": [], "every": every, "keep_days": 30, "storage": world.connection.public_id, "new_sites": on,
        }))
        .await
}

#[laravel::test(app = local_storage)]
async fn new_sites_join_by_themselves(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (_, stranger_team) = support::owner().await?;
    new_sites(&world, "daily", true).await.assert_redirect();
    world.app.travel(1.minute());
    let new = site(&world.team).await?;
    let foreign = site(&stranger_team).await?;
    let on_root = site(&world.team).await?;
    update!(Server::query().filter(Server::id.eq(on_root.server_id)) {
        ssh_user: "root"
    })
    .await?;
    let planned = async || {
        BackupPlan::query()
            .order_by(BackupPlan::id)
            .pluck(BackupPlan::site_id)
            .await
    };

    // Two schedulers at once give it one plan.
    let (one, two) = tokio::join!(Box::pin(backup_plans::start_due()), Box::pin(backup_plans::start_due()));
    one.and(two)?;
    assert_eq!(planned().await?, [new.id], "not the older site, nor {}", foreign.id);
    let joined = plan(&new).await?;
    assert_eq!((joined.every, joined.keep_days), (BackupEvery::Daily, 30));
    assert!(joined.next_run_at.is_some());
    assert_eq!(diary().await?.last().unwrap(), "backup.plan succeeded");

    // Once its server is on the agent, that site joins too. One that was turned off stays off.
    update!(Server::query().filter(Server::id.eq(on_root.server_id)) {
        ssh_user: "sokmo"
    })
    .await?;
    set(&world, &world.owner, &[new.public_id], "off", 30)
        .await
        .assert_redirect();
    backup_plans::start_due().await?;
    assert_eq!(planned().await?, [new.id, on_root.id]);
    assert_eq!(plan(&new).await?.every, BackupEvery::Off);

    new_sites(&world, "off", false).await.assert_redirect();
    assert_eq!(BackupDefault::query().count().await?, 0);
    world.app.travel(1.minute());
    site(&world.team).await?;
    backup_plans::start_due().await?;
    assert_eq!(planned().await?.len(), 2);

    let viewer = User::factory()
        .recycle(&world.team)
        .with_role(TeamRole::Viewer)
        .create()
        .await?;
    world
        .app
        .put("/backup-plans")
        .acting_as(&viewer)
        .json(json!({ "sites": [], "every": "off", "new_sites": false }))
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_server_without_the_agent_is_named_before_anything_starts(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut server = Server::find_or_fail(world.site.server_id).await?;
    update!(server { ssh_user: "root" }).await?;
    let refused = world
        .app
        .post(format!("/sites/{}/backups", world.site.public_id))
        .acting_as(&world.owner)
        .json(json!({ "storage": world.connection.public_id }))
        .await;
    refused.assert_status(422).assert_invalid(&["backup"]);
    assert!(refused.json().to_string().contains(&server.name));
    assert_eq!(Backup::query().count().await?, 0);

    set(&world, &world.owner, &[world.site.public_id], "daily", 14)
        .await
        .assert_status(422)
        .assert_invalid(&["plan"]);
    // Among others, only that site is left out.
    let other = site(&world.team).await?;
    let ids = [world.site.public_id, other.public_id];
    let saved = set(&world, &world.owner, &ids, "daily", 14).await;
    saved.assert_redirect();
    assert_eq!(BackupPlan::query().pluck(BackupPlan::site_id).await?, [other.id]);
    let page = world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .with_cookies_from(&saved)
        .await;
    page.assert_inertia().flash(
        "success",
        format!(
            "Backing up {} every day. Backups stay for 14 days. The first copy starts now. Skipped 1 site. Backups \
             need the Sokmo agent on {}. Switch it on its server page first.",
            other.domain, server.name
        ),
    );
    page.assert_inertia().scope("summary", |summary| {
        summary
            .equals("sites", 2)
            .equals("fresh", 0)
            .equals("unplanned", 1)
            .equals("stored_bytes", 0)
            .has("next_run_at")
    });
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_page_counts_what_was_backed_up_in_a_day(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (backup, _) = world.finished().await?;
    site(&world.team).await?;
    let project = Project::find_or_fail(world.site.project_id).await?;
    let project_page = format!("/projects/{}", project.public_id);
    for (hours, fresh) in [(23, 1), (2, 0)] {
        world.app.travel(hours.hours());
        for (page, prop) in [("/backups", "summary"), (project_page.as_str(), "backups")] {
            world
                .app
                .get(page)
                .acting_as(&world.owner)
                .await
                .assert_inertia()
                .scope(prop, |summary| summary.equals("fresh", fresh).etc());
        }
    }
    world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .scope("summary", |summary| {
            summary.equals("stored_bytes", backup.bytes).equals("sites", 2).etc()
        });
    Ok(())
}

/// What each page says about the site's backups while its environment is this.
async fn told(world: &World, environment: &str) -> laravel::Result<(serde_json::Value, serde_json::Value)> {
    let mut site = Site::find_or_fail(world.site.id).await?;
    let environment = environment.replace("NAME", &site.database_name());
    update!(site { environment }).await?;
    let page = world.app.get("/backups").acting_as(&world.owner).await;
    let row = json!(page.assert_inertia().page().props)["sites"][0].clone();
    let tab = world
        .app
        .get(format!("/sites/{}/backups", site.public_id))
        .acting_as(&world.owner)
        .await;
    Ok((row, json!(tab.assert_inertia().page().props)["backups"].clone()))
}

#[laravel::test(app = local_storage)]
async fn a_database_that_sokmo_does_not_back_up_is_named(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let first = next_night(&world).await?;
    succeed(&world, &first).await?;
    let name = world.site.database_name();
    let own = [
        "",
        "DATABASE_URL=postgres://shop:secret@127.0.0.1:5432/NAME",
        "DATABASE_URL=\"postgres://shop:secret@localhost/NAME?sslmode=disable\"",
        "DATABASE_URL=postgres://shop:secret@127.0.0.1:5432/NAME?host=/var/run/postgresql",
        // Nobody can say where these lead.
        "DATABASE_URL=${OTHER_URL}",
        "DATABASE_URL=nonsense",
        "DATABASE_URL=postgres:///NAME?host=/tmp",
        // Only PHP reads this one.
        "DATABASE_URL=postgres://shop:secret@localhost/NAME\nDB_URL=postgres://shop:secret@db.example.com/NAME",
    ];
    for environment in own {
        let (row, tab) = told(&world, environment).await?;
        assert_eq!(row["state"], "good", "{environment}");
        assert_eq!(row["reason"], json!(null), "{environment}");
        assert_eq!(tab["plan"]["state"], "good", "{environment}");
        assert_eq!(tab["other_database"], json!(null), "{environment}");
    }
    let words = format!("The app uses another database. Sokmo backs up {name}, not that one.");
    let others = [
        "DATABASE_URL=postgres://shop:secret@db.example.com:5432/NAME",
        "DATABASE_URL=postgres://shop:secret@localhost:6432/NAME",
        "DATABASE_URL=postgres://shop:secret@localhost/other",
        "DATABASE_URL=postgres://shop:secret@127.0.0.1:5432/other?host=/var/run/postgresql",
        "DATABASE_URL=mysql://shop:secret@localhost/NAME",
        "DATABASE_URL=sqlite://database.sqlite",
    ];
    for environment in others {
        let (row, tab) = told(&world, environment).await?;
        assert_eq!(row["state"], "problem", "{environment}");
        assert_eq!(row["reason"], words, "{environment}");
        assert_eq!(tab["plan"]["state"], "problem", "{environment}");
        assert_eq!(tab["other_database"], words, "{environment}");
    }
    // It goes on as planned: the database is still there.
    assert!(plan(&world.site).await?.next_run_at.is_some());
    world
        .app
        .get("/backups")
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .scope("summary", |summary| summary.equals("fresh", 0).etc());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn laravel_php_finds_its_database_in_other_keys(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let first = next_night(&world).await?;
    succeed(&world, &first).await?;
    let mut site = Site::find_or_fail(world.site.id).await?;
    update!(site { runtime: Runtime::Php }).await?;
    let own = "DATABASE_URL=postgres://shop:secret@127.0.0.1:5432/NAME";
    let cases = [
        (
            format!("{own}\nDB_CONNECTION=pgsql\nDB_URL=\"${{DATABASE_URL}}\""),
            "good",
        ),
        // `DB_URL` decides over all others.
        (
            format!("{own}\nDB_URL=postgres://shop:secret@db.example.com/NAME"),
            "problem",
        ),
        (
            "DATABASE_URL=postgres://shop:secret@db.example.com/NAME\nDB_URL=\"${DATABASE_URL}\"".into(),
            "problem",
        ),
        (
            format!("{own}\nDB_HOST=db.example.com\nDB_DATABASE=other\nDB_URL=\"${{DATABASE_URL}}\""),
            "good",
        ),
        // Without it, the parts do.
        (
            format!("{own}\nDB_CONNECTION=pgsql\nDB_HOST=db.example.com\nDB_DATABASE=NAME"),
            "problem",
        ),
        (
            format!("{own}\nDB_CONNECTION=pgsql\nDB_HOST=127.0.0.1\nDB_DATABASE=NAME"),
            "good",
        ),
        (
            format!("{own}\nDB_CONNECTION=pgsql\nDB_PORT=6432\nDB_DATABASE=NAME"),
            "problem",
        ),
        (format!("{own}\nDB_CONNECTION=sqlite"), "problem"),
        (own.to_owned(), "good"),
    ];
    for (environment, state) in cases {
        let (row, _) = told(&world, &environment).await?;
        assert_eq!(row["state"], state, "{environment}");
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_database_on_its_own_server_is_known_by_its_address(app: Application) -> laravel::Result<()> {
    let world = planned(app).await?;
    let first = next_night(&world).await?;
    succeed(&world, &first).await?;
    let mut host = Server::factory()
        .recycle(&world.team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(host {
        ip_address: "203.0.113.40".parse::<std::net::IpAddr>()?
    })
    .await?;
    let mut site = Site::find_or_fail(world.site.id).await?;
    update!(site {
        database: "server",
        database_server_id: host.id,
        database_network: "public"
    })
    .await?;
    for (address, state) in [
        ("203.0.113.40:5432/NAME", "good"),
        ("203.0.113.41:5432/NAME", "problem"),
        ("localhost:5432/NAME", "problem"),
        // The socket leads to PostgreSQL on the app's own server.
        ("203.0.113.40:5432/NAME?host=/var/run/postgresql", "problem"),
    ] {
        let (row, _) = told(&world, &format!("DATABASE_URL=postgres://shop:secret@{address}")).await?;
        assert_eq!(row["state"], state, "{address}");
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_new_site_that_cannot_be_planned_does_not_hold_up_the_next(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    new_sites(&world, "daily", true).await.assert_redirect();
    world.app.travel(1.minute());
    let broken = site(&world.team).await?;
    let next = site(&world.team).await?;
    refuses_changes("backup_plans", "site_id", broken.id).await?;

    backup_plans::start_due().await?;
    let planned = BackupPlan::query().pluck(BackupPlan::site_id).await?;
    assert_eq!(planned, [next.id]);
    Ok(())
}

/// A copy that a person sends elsewhere fails too, before the team hears of the schedule.
#[laravel::test(app = local_storage)]
async fn the_alert_gives_the_reason_of_the_schedule(app: Application) -> laravel::Result<()> {
    let mut world = planned(app).await?;
    channel(&world, "pager", vec![EventType::BackupFailed]).await?;
    bad_night(&world).await?;
    let reason = world.latest().await?.error.expect("a reason");
    chosen_elsewhere(&mut world).await?;
    let own = world.request().await?;
    let other = fail_with(&world, &own, "upload_refused")
        .await?
        .error
        .expect("a reason");
    assert_ne!(reason, other);

    backup_plans::tell().await?;
    let sent = Delivery::query().first_or_fail().await?;
    let sent = serde_json::to_string(&sent)?;
    assert!(sent.contains(&reason), "{sent}");
    assert!(!sent.contains(&other), "{sent}");
    // The page that a message about several sites leads to.
    let page = world.app.get("/backups").acting_as(&world.owner).await;
    let sites = page.assert_ok().assert_inertia().page().props["sites"].to_string();
    assert!(sites.contains(&reason) && !sites.contains(&other), "{sites}");
    Ok(())
}
