//! The message when the Redis of a site is nearly full, and the one when there is room again.

use crate::site_redis::{NOWHERE, live, live_in, remove, with_redis};
use crate::support::FakeRemote;

use app::actions::site_redis;
use app::jobs::CollectServerMetrics;
use app::models::{RedisPlaces, Server, Site, SiteRedis, Team};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, EventType, MinSeverity};
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner};

const MIB: u64 = 1024 * 1024;

/// It wants warnings only, so it must hear the good news that ends one too.
async fn channel(site: &Site) -> laravel::Result<()> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T/B/x".into(),
    };
    create!(Channel {
        team_id: site.team_id,
        kind: ChannelKind::Slack,
        name: "ops",
        target: "hooks.slack.com/…",
        secrets,
        events: vec![EventType::RedisFull],
        min_severity: MinSeverity::Warning,
    })
    .await?;
    Ok(())
}

async fn told() -> laravel::Result<Vec<(String, String)>> {
    laravel::db::query!("SELECT message ->> 'title', message ->> 'text' FROM notification_deliveries ORDER BY id")
        .select_as::<(String, String)>()
        .await
}

async fn titles() -> laravel::Result<Vec<String>> {
    Ok(told().await?.into_iter().map(|(title, _)| title).collect())
}

fn holds(runner: &FakeRunner, percent: u64, limit_mb: u64) {
    says(
        runner,
        json!({
            "running": true, "version": "9.0.1", "used_bytes": (limit_mb * MIB * percent).div_ceil(100),
            "limit_bytes": limit_mb * MIB, "jobs": 0
        }),
    );
}

fn says(runner: &FakeRunner, status: Value) {
    runner.forget_answers();
    runner.on_key("redis.status", FakeResponse::ok().stdout(status.to_string()));
}

/// The readings of the server five minutes later.
async fn measure(app: &Application, site: &Site) -> laravel::Result<()> {
    app.travel(5.minutes());
    let server = Server::find_or_fail(site.server_id).await?;
    app.job(CollectServerMetrics { server }).await.assert_succeeded();
    Ok(())
}

async fn named(name: &str) -> laravel::Result<(app::models::User, Site)> {
    let (user, site) = live().await?;
    let mut site = with_redis(site, NOWHERE).await?;
    update!(site { name: name }).await?;
    channel(&site).await?;
    Ok((user, site))
}

#[laravel::test]
async fn no_second_message_while_it_stays_above_80_percent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = named("Shop").await?;
    let runner = FakeRemote::new().install(&app);

    holds(&runner, 79, 64);
    measure(&app, &site).await?;
    assert_eq!(told().await?, []);

    // Around the border and at the limit it is still the same.
    for percent in [80, 92, 100, 79, 81, 76, 80] {
        holds(&runner, percent, 64);
        measure(&app, &site).await?;
        assert_eq!(told().await?.len(), 1, "{percent}");
    }
    assert_eq!(
        told().await?[0],
        (
            "Redis of Shop is 80% full".to_owned(),
            "It uses 51 MB of its 64 MB limit. When it is full, Redis first drops items with an end time, like saved \
             answers, locks, and sign-ins if you keep them there. Jobs and items without an end time stay. If nothing \
             can go, Redis refuses new jobs and new data, and your app gets errors. You can raise the limit on the \
             site's Redis tab, up to 256 MB. Sokmo tells you when there is room again."
                .to_owned()
        )
    );

    for percent in [75, 40, 79] {
        holds(&runner, percent, 64);
        measure(&app, &site).await?;
        assert_eq!(told().await?.len(), 2, "{percent}");
    }
    assert_eq!(
        told().await?[1],
        (
            "Redis of Shop has room again".to_owned(),
            "It uses 48 MB of its 64 MB limit, which is 75%. There is nothing to do.".to_owned()
        )
    );

    holds(&runner, 85, 64);
    measure(&app, &site).await?;
    assert_eq!(titles().await?[2..], ["Redis of Shop is 85% full"]);
    Ok(())
}

#[laravel::test]
async fn without_an_answer_nothing_is_told(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = named("Shop").await?;
    let runner = FakeRemote::new().install(&app);
    let limit = 64 * MIB;
    let silent = [
        json!({ "running": false, "limit_bytes": limit }),
        json!({ "running": false, "stopped": true, "limit_bytes": limit }),
        json!({ "running": true, "limit_bytes": limit }),
        json!({ "running": true, "used_bytes": 0 }),
        json!({ "running": true, "removing": true, "used_bytes": 0, "limit_bytes": limit }),
        json!({ "running": false }),
        json!("a newer agent"),
    ];
    let mut seen = 0;
    for full in [false, true] {
        if full {
            holds(&runner, 90, 64);
            measure(&app, &site).await?;
            seen = 1;
        }
        for status in &silent {
            says(&runner, status.clone());
            measure(&app, &site).await?;
            assert_eq!(told().await?.len(), seen, "{status}");
        }
        runner.forget_answers();
        runner.on_key("redis.status", FakeResponse::exit(255).stderr("no route to host"));
        measure(&app, &site).await?;
        assert_eq!(told().await?.len(), seen);
    }

    // The same Redis answers again after a long time, and it is over.
    app.travel(3.hours());
    holds(&runner, 10, 64);
    measure(&app, &site).await?;
    assert_eq!(titles().await?[1..], ["Redis of Shop has room again"]);
    Ok(())
}

#[laravel::test]
async fn a_higher_limit_ends_it_when_redis_has_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = named("Shop").await?;
    let runner = FakeRemote::new().install(&app);
    holds(&runner, 90, 64);
    measure(&app, &site).await?;

    // The panel does not have the end of the change yet.
    holds(&runner, 45, 128);
    measure(&app, &site).await?;
    assert_eq!(told().await?.len(), 1);

    let mut redis = SiteRedis::of(site.id).await?.unwrap();
    update!(redis { limit_mb: 128 }).await?;
    // An answer from before the change says nothing about the new limit.
    holds(&runner, 85, 64);
    measure(&app, &site).await?;
    assert_eq!(told().await?.len(), 1);
    holds(&runner, 45, 128);
    measure(&app, &site).await?;
    assert_eq!(titles().await?[1..], ["Redis of Shop has room again"]);
    Ok(())
}

#[laravel::test]
async fn a_removed_redis_leaves_no_message_open(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = named("Shop").await?;
    let runner = FakeRemote::new().install(&app);
    holds(&runner, 90, 64);
    measure(&app, &site).await?;

    // Nobody asks while it goes, or while nobody knows what is there.
    holds(&runner, 10, 64);
    remove(&app, &user, &site).await.assert_redirect();
    let asked = || runner.keys().iter().filter(|key| *key == "redis.status").count();
    let before = asked();
    measure(&app, &site).await?;
    app::models::SiteRedisChange::query().delete().await?;
    let mut redis = SiteRedis::of(site.id).await?.unwrap();
    update!(redis { unsure: true }).await?;
    measure(&app, &site).await?;
    assert_eq!((asked(), told().await?.len()), (before, 1));

    redis.delete().await?;
    measure(&app, &site).await?;
    assert_eq!(told().await?.len(), 1);

    // Another one begins from the start.
    site = with_redis(site, NOWHERE).await?;
    measure(&app, &site).await?;
    assert_eq!(told().await?.len(), 1);
    holds(&runner, 88, 64);
    measure(&app, &site).await?;
    assert_eq!(titles().await?[1..], ["Redis of Shop is 88% full"]);
    Ok(())
}

#[laravel::test]
async fn two_workers_tell_it_once_and_a_late_answer_changes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = named("Shop").await?;
    let remote = FakeRemote::new();
    let runner = remote.install(&app);
    let server = Server::find_or_fail(site.server_id).await?;
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect(&server).await?;
    let sites = [site];
    let start = laravel::now().timestamp();

    app.travel(5.minutes());
    holds(&runner, 90, 64);
    tokio::join!(
        site_redis::watch(&connection, &server, &sites),
        site_redis::watch(&connection, &server, &sites),
    );
    assert_eq!(told().await?.len(), 1);

    app.travel_to(start);
    holds(&runner, 10, 64);
    site_redis::watch(&connection, &server, &sites).await;
    assert_eq!(told().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn the_way_out_is_one_that_exists(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = named("Shop").await?;
    let runner = FakeRemote::new().install(&app);
    // The other site has the rest of what this server gives to Redis.
    let team = Team::find_or_fail(site.team_id).await?;
    let mut other = live_in(&team).await?;
    update!(other {
        server_id: site.server_id
    })
    .await?;
    create!(SiteRedis {
        site_id: other.id,
        limit_mb: 192,
        version: Some("9.0.1"),
    })
    .await?;
    holds(&runner, 90, 64);
    measure(&app, &site).await?;
    let (_, text) = told().await?.remove(0);
    let server = Server::find_or_fail(site.server_id).await?;
    let no_room = format!("{} has no room for a higher limit now.", server.name);
    assert!(text.contains(&no_room), "{text}");

    let mut redis = SiteRedis::of(other.id).await?.unwrap();
    update!(redis { limit_mb: 1024 }).await?;
    holds(&runner, 90, 1024);
    measure(&app, &site).await?;
    let (_, text) = told().await?.remove(1);
    assert!(text.contains("This is the highest limit that Redis can have"), "{text}");
    Ok(())
}

/// A cache takes what room there is, and nothing is wrong then. Settings that name a Redis elsewhere say nothing about
/// this one.
#[laravel::test]
async fn a_cache_that_fills_up_is_told_as_usual(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = FakeRemote::new().install(&app);
    for (elsewhere, usual) in [(false, true), (true, false)] {
        let (_, site) = live().await?;
        let mut site = with_redis(site, RedisPlaces { cache: true, ..NOWHERE }).await?;
        channel(&site).await?;
        if elsewhere {
            let environment = site
                .environment
                .as_deref()
                .unwrap()
                .replace("REDIS_HOST=/run/", "REDIS_HOST=redis.example.com #");
            update!(site {
                environment: environment
            })
            .await?;
        }
        holds(&runner, 85, 64);
        measure(&app, &site).await?;
        let (_, text) = told().await?.pop().unwrap();
        assert_eq!(text.contains("it is usual for a cache to fill up"), usual, "{text}");
        assert_eq!(text.contains("jobs"), !usual, "{text}");
    }
    Ok(())
}
