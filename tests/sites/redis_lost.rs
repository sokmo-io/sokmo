//! The server worked on a Redis, and the panel never heard how it ended. It asks what is there, and until it knows,
//! the room stays held and nobody changes anything.

use crate::site_redis::{
    NOWHERE, add, agent, in_redis, in_the_database, left, live, live_in, place, refused, remove, with_redis, work,
};
use crate::support;

use app::actions::site_redis;
use app::models::{
    RedisChangeKind, RedisChangeState, RedisPlaces, RedisStep, Server, ServerStatus, Site, SiteRedis, SiteRedisChange,
    Team,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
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
    runner.forget_answers();
    agent(runner);
    in_the_database(runner, 0);
    let nothing = json!({ "running": false, "version": null, "used_bytes": null, "limit_bytes": null, "jobs": null });
    runner.on_key("redis.status", FakeResponse::ok().stdout(nothing.to_string()));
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
        runner.on_key(
            key,
            crate::site_redis::job("set_redis", "failed", json!({ "problem": "interrupted" })),
        );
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
    // Nobody sent this one yet.
    assert!(SiteRedis::of(new.id).await?.is_none());
    without(&runner);
    site_redis::move_along().await?;
    assert!(SiteRedis::of(site.id).await?.is_none());
    Ok(())
}
