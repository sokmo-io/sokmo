//! The server worked on a Redis, and the panel never heard how it ended. It asks what is there, and until it knows,
//! the room stays held and nobody changes anything.

use crate::site_redis::{
    NOWHERE, add, agent, in_redis, in_the_database, job, left, live, live_in, place, refused, remove, willing,
    with_redis, work,
};
use crate::support;

use app::actions::site_redis;
use app::models::{
    RedisChangeKind, RedisChangeState, RedisPlaces, RedisStep, Server, ServerStatus, Site, SiteRedis, SiteRedisChange,
    Team, User,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::{FakeResponse, FakeRunner};

const CACHE: RedisPlaces = RedisPlaces { cache: true, ..NOWHERE };

/// It takes the job, and then says nothing any more.
fn silent(runner: &FakeRunner) {
    runner.forget_answers();
    agent(runner);
    in_the_database(runner, 0);
    for key in ["job.start", "job.status", "redis.status"] {
        runner.on_key(key, FakeResponse::exit(255).stderr("no server"));
    }
}

/// It answers again, and has no Redis for the site.
fn without(runner: &FakeRunner) {
    down(runner, json!({ "limit_bytes": null }));
}

/// It answers again. The Redis of the site does not run, and it says `more` of it.
fn down(runner: &FakeRunner, more: Value) {
    runner.forget_answers();
    agent(runner);
    in_the_database(runner, 0);
    let mut status = json!({ "running": false, "version": null, "used_bytes": null, "jobs": null });
    for (key, value) in more.as_object().into_iter().flatten() {
        status[key] = value.clone();
    }
    runner.on_key("redis.status", FakeResponse::ok().stdout(status.to_string()));
}

/// The removals that the server got, each with whether it only goes on with one that was cut off.
fn asks_to_remove(runner: &FakeRunner) -> Vec<bool> {
    let history = runner.history();
    let sent = history.iter().filter(|command| command.key == "job.start");
    let work = sent.map(|command| {
        serde_json::from_slice::<JobRequest>(command.stdin.as_deref().unwrap())
            .unwrap()
            .work
    });
    work.filter_map(|work| match work {
        JobWork::RemoveRedis { only_begun, .. } => Some(only_begun),
        _ => None,
    })
    .collect()
}

/// Presses "Finish setup" on a page that shows this Redis.
async fn finish(app: &Application, user: &User, site: &Site, redis: u64) -> TestResponse {
    add(app, user, site, json!({ "redis": redis })).await
}

fn with(runner: &FakeRunner) {
    runner.forget_answers();
    agent(runner);
    in_the_database(runner, 0);
    in_redis(runner, 0);
}

/// Works on the change until the panel gives up.
async fn give_up(app: &Application, site: &Site) -> laravel::Result<SiteRedisChange> {
    work(app, site).await?;
    let change = work(app, site).await?;
    assert_eq!(change.state, RedisChangeState::Running, "{:?}", change.error);
    app.travel(3.hours());
    let change = work(app, site).await?;
    assert_eq!(change.state, RedisChangeState::Failed);
    Ok(change)
}

#[laravel::test]
async fn the_server_says_whether_a_lost_addition_worked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    silent(&runner);
    add(&app, &user, &site, json!({})).await.assert_redirect();
    let change = give_up(&app, &site).await?;
    assert!(
        change
            .error
            .unwrap()
            .contains("asks the server every minute what is there")
    );
    // It can be there, so nobody else gets its room, and nothing leads the app to it.
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);
    site_redis::move_along().await?;
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);
    let text = refused(&place(&app, &user, &site, CACHE).await);
    assert!(text.contains("does not know yet"), "{text}");
    let text = refused(&add(&app, &user, &site, json!({})).await);
    assert!(text.contains("does not know yet"), "{text}");

    without(&runner);
    site_redis::move_along().await?;
    assert!(SiteRedis::of(site.id).await?.is_none());
    assert_eq!(site_redis::kept_free(site.server_id).await?, 0);

    silent(&runner);
    add(&app, &user, &site, json!({})).await.assert_redirect();
    give_up(&app, &site).await?;
    with(&runner);
    site_redis::move_along().await?;
    let has = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((has.limit_mb, has.version.as_deref()), (64, Some("9.0.1")));
    // The page has the button that connects the site to it.
    place(&app, &user, &site, CACHE).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn the_server_says_whether_a_lost_removal_worked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    silent(&runner);
    remove(&app, &user, &site).await.assert_redirect();
    let error = give_up(&app, &site).await?.error.unwrap();
    assert!(!error.contains("still there"), "{error}");
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);
    let text = refused(&remove(&app, &user, &site).await);
    assert!(text.contains("does not know yet"), "{text}");

    // It is there. A press asks too, when the minute's look did not come yet.
    with(&runner);
    remove(&app, &user, &site).await.assert_redirect();
    silent(&runner);
    give_up(&app, &site).await?;
    without(&runner);
    site_redis::move_along().await?;
    assert!(SiteRedis::of(site.id).await?.is_none());
    assert_eq!(site_redis::kept_free(site.server_id).await?, 0);
    Ok(())
}

/// The server said why it did not work, so the page says that and nothing of a Redis.
#[laravel::test]
async fn an_addition_that_the_server_refused_leaves_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    without(&runner);
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("set_redis", "failed", json!({ "problem": "interrupted" })));
    }
    add(&app, &user, &site, json!({})).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Failed);
    assert!(SiteRedis::of(site.id).await?.is_none());
    Ok(())
}

/// Servers that stay silent do not keep the others from being asked.
#[laravel::test]
async fn every_redis_gets_its_turn(app: Application) -> laravel::Result<()> {
    let (_, site) = live().await?;
    let mut away = Server::factory().create().await?;
    update!(away {
        status: ServerStatus::Failed
    })
    .await?;
    for _ in 0..20 {
        let silent = Site::factory().recycle(&away).create().await?;
        create!(SiteRedis {
            site_id: silent.id,
            limit_mb: 64,
            unsure: true,
            version: None::<String>,
        })
        .await?;
    }
    app.travel(1.minutes());
    create!(SiteRedis {
        site_id: site.id,
        limit_mb: 128,
        unsure: true,
        version: None::<String>,
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    with(&runner);
    for _ in 0..2 {
        app.travel(1.minutes());
        site_redis::move_along().await?;
    }
    assert_eq!(SiteRedis::of(site.id).await?.unwrap().limit_mb, 64);
    Ok(())
}

/// The copy of the panel is from the middle of an addition.
#[laravel::test]
async fn a_restored_panel_asks_about_an_addition_that_was_open(app: Application) -> laravel::Result<()> {
    let (_, site) = live().await?;
    left(&site, RedisChangeKind::Add, RedisStep::Server).await?;
    let new = live_in(&Team::find_or_fail(site.team_id).await?).await?;
    left(&new, RedisChangeKind::Add, RedisStep::Setup).await?;
    let runner = support::FakeRemote::new().install(&app);
    app.command("sokmo:after-restore").await.assert_successful();
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);
    // It waited for the setup of its site, and that can have ended after the copy was made.
    assert!(SiteRedis::of(new.id).await?.is_some_and(|redis| redis.unsure));
    without(&runner);
    site_redis::move_along().await?;
    for id in [site.id, new.id] {
        assert!(SiteRedis::of(id).await?.is_none());
    }
    Ok(())
}

/// The copy is from the middle of a larger limit, which the server can have by now.
#[laravel::test]
async fn a_restored_panel_holds_the_room_of_a_larger_limit(app: Application) -> laravel::Result<()> {
    let (_, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let mut change = left(&site, RedisChangeKind::Limit, RedisStep::Server).await?;
    update!(change { limit_mb: Some(256) }).await?;
    support::FakeRemote::new().install(&app);
    app.command("sokmo:after-restore").await.assert_successful();
    let has = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((has.limit_mb, has.unsure), (256, true));
    Ok(())
}

/// The server lost its power after it stopped Redis for good, and before it deleted it. Its limit still counts there.
#[laravel::test]
async fn a_removal_that_was_cut_off_is_finished(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    silent(&runner);
    remove(&app, &user, &site).await.assert_redirect();
    give_up(&app, &site).await?;

    let half = json!({ "limit_bytes": 67_108_864, "removing": true });
    down(&runner, half);
    runner.on_key("job.start", job("remove_redis", "running", json!({})));
    assert_eq!(asks_to_remove(&runner), [false]);
    site_redis::move_along().await?;
    // Without the mark on the server it does nothing: a new Redis can be there when it arrives.
    assert_eq!(asks_to_remove(&runner), [false, true]);
    // The room stays held, and nobody changes a Redis that goes.
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);
    let text = refused(&add(&app, &user, &site, json!({})).await);
    assert!(text.contains("does not know yet"), "{text}");

    without(&runner);
    site_redis::move_along().await?;
    assert!(SiteRedis::of(site.id).await?.is_none());
    assert_eq!(site_redis::kept_free(site.server_id).await?, 0);
    Ok(())
}

/// The server was cut off before Redis ever ran. The room is held, and the same request again ends the work.
#[laravel::test]
async fn an_addition_that_was_cut_off_can_be_finished(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    silent(&runner);
    add(&app, &user, &site, json!({})).await.assert_redirect();
    give_up(&app, &site).await?;
    down(&runner, json!({ "limit_bytes": 67_108_864 }));
    site_redis::move_along().await?;
    let has = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((has.limit_mb, has.unsure, has.version), (64, false, None));
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);

    // Only the setup that the page showed goes on, never another one.
    let text = refused(&add(&app, &user, &site, json!({})).await);
    assert!(text.contains("not finished"), "{text}");
    let text = refused(&finish(&app, &user, &site, has.id + 1).await);
    assert!(text.contains("another Redis"), "{text}");
    finish(&app, &user, &site, has.id).await.assert_redirect();
    runner.forget_answers();
    willing(&runner, 64);
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    let now = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((now.id, now.version.as_deref()), (has.id, Some("9.0.1")));
    // One that ran is not added once more.
    let text = refused(&finish(&app, &user, &site, has.id).await);
    assert!(text.contains("has a Redis already"), "{text}");
    SiteRedis::query().delete().await?;
    let text = refused(&finish(&app, &user, &site, has.id).await);
    assert!(text.contains("no longer there"), "{text}");
    Ok(())
}

/// Redis ran and did not answer for a moment, so nobody knew its version. That is no setup to finish.
#[laravel::test]
async fn a_redis_that_answers_later_is_no_unfinished_setup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    silent(&runner);
    add(&app, &user, &site, json!({})).await.assert_redirect();
    give_up(&app, &site).await?;
    down(&runner, json!({ "limit_bytes": 67_108_864 }));
    site_redis::move_along().await?;
    let has = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((has.unsure, has.version), (false, None));

    with(&runner);
    site_redis::move_along().await?;
    let has = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((has.unsure, has.version.as_deref()), (false, Some("9.0.1")));
    // Everything is known, so the server is not asked again.
    let asked = runner.keys().len();
    site_redis::move_along().await?;
    assert_eq!(runner.keys().len(), asked);
    Ok(())
}

/// Two looks see the same removal that was cut off. By the time that the slower one hears it, another Redis is there.
#[laravel::test]
async fn a_late_look_at_a_removal_does_not_touch_a_new_redis(app: Application) -> laravel::Result<()> {
    let (_, site) = live().await?;
    let row = async |unsure| {
        create!(SiteRedis {
            site_id: site.id,
            limit_mb: 64,
            unsure,
            version: Some("9.0.1"),
        })
        .await
    };
    row(true).await?;
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause("redis.status");
    let runner = remote.install(&app);
    down(&runner, json!({ "limit_bytes": 67_108_864, "removing": true }));
    let replaced = async {
        paused.started.notified().await;
        SiteRedis::query().delete().await.unwrap();
        row(false).await.unwrap();
        paused.resume.notify_one();
    };
    let (looked, ()) = tokio::join!(Box::pin(site_redis::move_along()), replaced);
    looked?;
    assert_eq!(asks_to_remove(&runner), [false; 0]);
    Ok(())
}

/// Two workers ask, and the slower one hears its answer after another change was lost.
#[laravel::test]
async fn a_late_answer_says_nothing_about_a_newer_doubt(app: Application) -> laravel::Result<()> {
    let (_, site) = live().await?;
    for there in [false, true] {
        let mut redis = create!(SiteRedis {
            site_id: site.id,
            limit_mb: 64,
            unsure: true,
            version: None::<String>,
        })
        .await?;
        let mut remote = support::FakeRemote::new();
        let paused = remote.pause("redis.status");
        let runner = remote.install(&app);
        if there {
            with(&runner)
        } else {
            without(&runner)
        }
        let newer = async {
            paused.started.notified().await;
            update!(redis {
                limit_mb: 256,
                updated_at: laravel::now().plus(1.seconds()),
            })
            .await
            .unwrap();
            paused.resume.notify_one();
        };
        let (asked, ()) = tokio::join!(Box::pin(site_redis::move_along()), newer);
        asked?;
        let has = SiteRedis::of(site.id).await?.expect("the newer doubt");
        assert_eq!((has.limit_mb, has.unsure), (256, true), "{there}");
        has.delete().await?;
    }
    Ok(())
}
