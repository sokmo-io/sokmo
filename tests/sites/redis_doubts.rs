//! A change of a Redis while something is not sure: an old page, an unknown release, a queue that may be elsewhere, or
//! a server that did not say how it ended.

use crate::site_redis::{
    NOWHERE, add, agent, at_time, database_jobs, env, in_redis, job, left, limit, live, place, refused, remove, steps,
    willing, with_redis, work,
};
use crate::support::{self, SignsIn as _};

use app::actions::site_redis;
use app::models::{
    AppFacts, AuditLog, Membership, RedisChangeKind, RedisChangeState, RedisPlaces, RedisStep, Release, Runtime, Site,
    SiteAppReading, SiteRedis, SiteRedisChange, SiteStatus, Team, TeamRole,
};
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner};

const CACHE: RedisPlaces = RedisPlaces { cache: true, ..NOWHERE };

/// A Laravel for Rust site, whose address of Redis is one line.
async fn rust(mut site: Site, lines: &str) -> laravel::Result<Site> {
    create!(SiteRedis {
        site_id: site.id,
        limit_mb: 64,
        version: Some("9.0.1"),
    })
    .await?;
    let name = site.database_name();
    update!(site {
        runtime: Runtime::Rust,
        environment: format!("DATABASE_URL=postgres://{name}:x@127.0.0.1:5432/{name}\n{lines}"),
    })
    .await?;
    Ok(site)
}

fn removes(runner: &FakeRunner) {
    agent(runner);
    in_redis(runner, 0);
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("remove_redis", "succeeded", json!({ "step": "removing" })));
    }
}

/// Alice looks at a page, and Bob removes that Redis and adds another one.
#[laravel::test]
async fn an_old_page_does_not_reach_another_redis(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    support::FakeRemote::new().install(&app);
    let old = SiteRedis::of(site.id).await?.unwrap();
    let id = old.id;
    let seen = app
        .get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await;
    seen.assert_inertia().equals("redis.redis.id", id);
    old.delete().await?;
    create!(SiteRedis {
        site_id: site.id,
        limit_mb: 64,
        version: Some("9.0.1"),
    })
    .await?;

    let address = format!("/sites/{}/redis", site.public_id);
    let answers = [
        app.delete(&address)
            .signed_in_as(&user)
            .json(json!({ "data_goes": true, "redis": id }))
            .await,
        app.put(&address)
            .signed_in_as(&user)
            .json(json!({ "limit_mb": 32, "redis": id }))
            .await,
        app.put(format!("{address}/places"))
            .signed_in_as(&user)
            .json(json!({ "cache": true, "queue": false, "sessions": false, "redis": id }))
            .await,
    ];
    for answer in answers {
        let text = refused(&answer);
        assert!(text.starts_with("This is another Redis than the one"), "{text}");
    }
    // A page that does not say which one it means is an old page too.
    app.delete(&address)
        .signed_in_as(&user)
        .json(json!({ "data_goes": true }))
        .await
        .assert_status(422);
    assert_eq!(SiteRedisChange::query().count().await?, 0);
    remove(&app, &user, &site).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_value_marked_secret_is_never_shown(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let secrets = ["quiet-user", "quiet-cache", "98765", "quiet-client"];
    let environment = site
        .environment
        .as_deref()
        .unwrap()
        .replace("CACHE_STORE=database", "CACHE_STORE=quiet-cache")
        .replace("REDIS_CLIENT=phpredis", "REDIS_CLIENT=quiet-client");
    let config: Vec<String> = site
        .environment_config_keys
        .iter()
        .filter(|key| !["CACHE_STORE", "REDIS_CLIENT"].contains(&key.as_str()))
        .cloned()
        .collect();
    update!(site {
        environment: format!("{environment}REDIS_USERNAME=quiet-user\nDB_QUEUE_RETRY_AFTER=98765\n"),
        environment_config_keys: config,
    })
    .await?;
    let (mut viewer, _) = support::member(TeamRole::Viewer).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let role = TeamRole::Viewer;
    viewer.teams().attach((team.id, joined!(Membership { role }))).await?;
    update!(viewer {
        current_team_id: team.id
    })
    .await?;
    let hides = async |site: &Site| {
        let page = app
            .get(format!("/sites/{}/redis", site.public_id))
            .acting_as(&viewer)
            .await;
        page.assert_ok();
        let text = page.text();
        for secret in secrets {
            assert!(!text.contains(secret), "{secret} is on the page");
        }
        page
    };
    hides(&site)
        .await
        .assert_inertia()
        .equals("redis.settings.cache.0.hidden", true);

    let yes = json!({ "replaces": ["CACHE_STORE", "REDIS_CLIENT"] });
    add(&app, &user, &site, yes).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    let site = Site::find_or_fail(site.id).await?;
    hides(&site).await;
    let logs = AuditLog::query().get().await?;
    let kept = format!(
        "{:?} {:?}",
        done.wrote.0,
        logs.iter().map(|log| &log.meta).collect::<Vec<_>>()
    );
    for secret in secrets {
        assert!(!kept.contains(secret), "{secret} is in {kept}");
    }
    // The long jobs keep their time, and the copy is as secret as the first one.
    assert_eq!(env(&site, "REDIS_QUEUE_RETRY_AFTER").as_deref(), Some("98765"));
    assert!(
        !site
            .environment_config_keys
            .iter()
            .any(|key| key == "REDIS_QUEUE_RETRY_AFTER")
    );
    Ok(())
}

#[laravel::test]
async fn a_removal_leaves_no_address_of_the_redis_behind(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let socket = format!("/run/{}-redis/redis.sock", site.slug);
    let site = rust(
        site,
        &format!("QUEUE_CONNECTION=sync\nCACHE_STORE=redis\nREDIS_URL=redis+unix://{socket}?db=2\n"),
    )
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    removes(&runner);
    assert!(site_redis::is_connected(&site), "another number is the same Redis");
    remove(&app, &user, &site).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert_eq!(steps(&runner), ["site.env", "site.restart", "job.start"]);
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(env(&now, "REDIS_URL"), None);
    assert_ne!(env(&now, "CACHE_STORE").as_deref(), Some("redis"));

    // Only the app can say where these lead, or they are not from Sokmo.
    for lines in [
        format!("REDIS_URL=redis+unix://{socket}\nNAME=redis\nSESSION_DRIVER=${{NAME}}\n"),
        "REDIS_URL=${CACHE_ADDRESS}\n".to_owned(),
        format!("REDIS_URL=redis://localhost?path={socket}\n"),
        format!("REPORTS_CACHE=redis+unix://{socket}\n"),
        format!("REDIS_URL=redis+unix://{socket}\nREPORTS_CACHE=${{REDIS_URL}}\n"),
    ] {
        let site = rust(now.clone(), &format!("QUEUE_CONNECTION=sync\n{lines}")).await?;
        let text = refused(&remove(&app, &user, &site).await);
        assert!(text.contains("may still lead to this Redis"), "{lines}: {text}");
        SiteRedis::of(site.id).await?.unwrap().delete().await?;
    }
    Ok(())
}

/// A deploy was cut off, so an app can run although no release is known.
#[laravel::test]
async fn nothing_moves_while_nobody_knows_what_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let mut site = with_redis(site, CACHE).await?;
    let runner = support::FakeRemote::new().install(&app);
    removes(&runner);
    let release = site.current_release_id;
    update!(site {
        current_release_id: None::<u64>,
        status: SiteStatus::Down,
    })
    .await?;
    let tries = async |site: &Site| {
        for answer in [remove(&app, &user, site).await, place(&app, &user, site, NOWHERE).await] {
            let text = refused(&answer);
            assert!(text.starts_with("Sokmo does not know now which release"), "{text}");
        }
    };
    tries(&site).await;
    // The files are the new ones, and the app that runs is still the one from before.
    update!(site {
        current_release_id: release,
        status: SiteStatus::Up,
        running_release: Some("releases/1".to_owned()),
    })
    .await?;
    tries(&site).await;
    assert!(steps(&runner).is_empty());

    // It can become unknown after the press too.
    update!(site {
        running_release: None::<String>
    })
    .await?;
    remove(&app, &user, &site).await.assert_redirect();
    update!(site {
        current_release_id: None::<u64>,
        status: SiteStatus::Down,
    })
    .await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    assert!(steps(&runner).is_empty());
    assert!(SiteRedis::of(site.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn a_queue_that_may_be_elsewhere_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let plain = site.environment.as_deref().unwrap().clone();
    for line in [
        "DB_WRITE_URL=postgres://a:b@10.0.0.9:5432/other",
        "DB_HOST_WRITE=10.0.0.9",
        "DB_PREFIX=shop_",
        "DB_QUEUE_TABLE=mails",
        "DATABASE_URL=postgres://a:b@10.0.0.9:5432/other",
    ] {
        let mut site = site.clone();
        update!(site {
            environment: format!("{plain}{line}\n")
        })
        .await?;
        let text = refused(&add(&app, &user, &site, json!({})).await);
        assert!(text.contains("another database than its own one"), "{line}: {text}");
    }
    Ok(())
}

/// The server did it, and the panel never heard so.
#[laravel::test]
async fn the_server_says_which_limit_redis_has(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    let status = |limit: u64| {
        let limit = limit << 20;
        json!({ "running": true, "version": "9.0.1", "used_bytes": 1000, "limit_bytes": limit, "jobs": 0 }).to_string()
    };
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("set_redis", "failed", json!({ "problem": "interrupted" })));
    }
    limit(&app, &user, &site, 32).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Failed);
    let has = async || SiteRedis::of(site.id).await.unwrap().unwrap();
    // Until the server says it, the larger one counts.
    assert_eq!(has().await.limit_mb, 64);

    // It does not answer, so nobody can say what a new limit would be.
    runner.on_key("redis.status", FakeResponse::exit(255).stderr("no server"));
    site_redis::move_along().await?;
    let text = refused(&limit(&app, &user, &site, 64).await);
    assert!(text.contains("does not know yet"), "{text}");

    runner.forget_answers();
    agent(&runner);
    runner.on_key("redis.status", FakeResponse::ok().stdout(status(32)));
    let ready = json!({ "redis": { "version": "9.0.1", "limit_mb": 64, "socket": "/run/shop-redis/redis.sock" } });
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("set_redis", "succeeded", ready.clone()));
    }
    site_redis::move_along().await?;
    assert_eq!(has().await.limit_mb, 32);
    limit(&app, &user, &site, 64).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    assert_eq!(has().await.limit_mb, 64);
    Ok(())
}

/// The first press asks too, when the minute's look did not come yet.
#[laravel::test]
async fn a_press_asks_for_the_limit_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    // The look right after the change gets no answer.
    at_time(&runner, "redis.status", 1, FakeResponse::exit(255).stderr("no server"));
    in_redis(&runner, 0);
    runner.on_key(
        "job.start",
        job("set_redis", "failed", json!({ "problem": "interrupted" })),
    );
    runner.on_key(
        "job.status",
        job("set_redis", "failed", json!({ "problem": "interrupted" })),
    );
    limit(&app, &user, &site, 128).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Failed);
    assert_eq!(SiteRedis::of(site.id).await?.unwrap().limit_mb, 128);
    let text = refused(&limit(&app, &user, &site, 64).await);
    assert_eq!(text, "Redis has this limit already: 64 MB.");
    assert_eq!(SiteRedis::of(site.id).await?.unwrap().limit_mb, 64);
    Ok(())
}

#[laravel::test]
async fn a_last_count_without_an_answer_is_said(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        "site.queue.status",
        3,
        FakeResponse::exit(2).stderr("no server"),
    );
    willing(&runner, 64);
    add(&app, &user, &site, json!({})).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done);
    let told = serde_json::to_string(&done.note)?;
    assert!(told.contains("could not count once more"), "{told}");
    Ok(())
}

/// Laravel for Rust uses the database without a word about it.
#[laravel::test]
async fn jobs_in_a_queue_that_no_line_names_are_told_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let name = site.database_name();
    update!(site {
        runtime: Runtime::Rust,
        environment: format!("DATABASE_URL=postgres://{name}:x@127.0.0.1:5432/{name}\n"),
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        "site.queue.status",
        3,
        FakeResponse::ok().stdout(database_jobs(2)),
    );
    willing(&runner, 64);
    add(&app, &user, &site, json!({})).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done);
    let told = serde_json::to_string(&done.note)?;
    assert!(told.contains("2 jobs came in while the queue moved"), "{told}");
    Ok(())
}

#[laravel::test]
async fn a_site_without_a_deploy_can_change_its_redis_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    update!(site {
        current_release_id: None::<u64>,
        status: SiteStatus::Waiting,
    })
    .await?;
    add(&app, &user, &site, json!({ "queue": false }))
        .await
        .assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert_eq!(steps(&runner), ["job.start", "site.env"]);
    assert!(!Site::find_or_fail(site.id).await?.environment_changes.0.is_empty());

    place(&app, &user, &site, NOWHERE).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    // A write that has not ended still comes first.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    refused(&place(&app, &user, &site, CACHE).await);
    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>
    })
    .await?;
    remove(&app, &user, &site).await.assert_redirect();
    Ok(())
}

/// The last deploy failed, and the site runs the release from before.
#[laravel::test]
async fn a_failed_deploy_says_nothing_about_the_live_app(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    update!(site {
        runtime: Runtime::Rust,
        environment: "QUEUE_CONNECTION=sync\n"
    })
    .await?;
    let failed = Release::factory().for_(Release::site, &site).create().await?;
    create!(SiteAppReading {
        site_id: site.id,
        release_id: failed.id,
        facts: Json(AppFacts {
            built_with_redis: Some(false),
            horizon: true,
            ..AppFacts::default()
        }),
    })
    .await?;
    app.get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("redis.unfit", Value::Null)
        .equals("redis.horizon", false);
    add(&app, &user, &site, json!({ "queue": false }))
        .await
        .assert_redirect();
    Ok(())
}

/// The settings were written, and the worker died before the old ones were back.
#[laravel::test]
async fn the_old_settings_come_back_around_a_new_app_key(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    at_time(
        &runner,
        "site.restart",
        1,
        FakeResponse::exit(1).stderr("the app did not start"),
    );
    update!(site {
        environment: "REDIS_PASSWORD=not-real\n# For the reports\nREPORTS=${REDIS_PASSWORD}\nQUEUE_CONNECTION=sync\n"
    })
    .await?;
    add(&app, &user, &site, json!({ "queue": false }))
        .await
        .assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    let now = Site::find_or_fail(site.id).await?;
    let lines = now.environment.as_deref().unwrap().clone();
    assert!(
        lines.starts_with("REDIS_PASSWORD=not-real\n# For the reports\nREPORTS=${REDIS_PASSWORD}\n"),
        "{lines}"
    );
    Ok(())
}

/// Only the config of the app says where a connection with a name of its own leads.
#[laravel::test]
async fn a_queue_in_a_named_connection_is_not_counted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let mut site = with_redis(site, RedisPlaces { queue: true, ..NOWHERE }).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_redis(&runner, 0);
    let plain = site.environment.as_deref().unwrap().clone();
    for name in ["jobs", "${QUEUES}"] {
        update!(site {
            environment: format!("{plain}REDIS_QUEUE_CONNECTION={name}\n")
        })
        .await?;
        for answer in [
            place(&app, &user, &site, NOWHERE).await,
            remove(&app, &user, &site).await,
        ] {
            let text = refused(&answer);
            assert!(text.contains("in a Redis that Sokmo did not make"), "{name}: {text}");
        }
    }
    update!(site {
        environment: format!("{plain}REDIS_QUEUE_CONNECTION=default\n")
    })
    .await?;
    place(&app, &user, &site, NOWHERE).await.assert_redirect();
    Ok(())
}

/// Only the app knows where its own connection leads, so nobody could count the jobs there or move them back.
#[laravel::test]
async fn a_queue_does_not_move_into_a_named_connection(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let mut site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let plain = site.environment.as_deref().unwrap().clone();
    update!(site {
        environment: format!("{plain}REDIS_QUEUE_CONNECTION=jobs\n")
    })
    .await?;
    let queue = RedisPlaces { queue: true, ..NOWHERE };
    let text = refused(&place(&app, &user, &site, queue).await);
    assert!(text.contains("REDIS_QUEUE_CONNECTION"), "{text}");
    let address = format!("/sites/{}/redis", site.public_id);
    let page = app.get(&address).acting_as(&user).await;
    page.assert_inertia().equals("redis.queue_elsewhere", true);
    // The others may go.
    place(&app, &user, &site, CACHE).await.assert_redirect();
    Ok(())
}

/// The panel took these changes before it knew that rule, and was updated before it wrote the settings.
#[laravel::test]
async fn a_change_from_before_an_update_keeps_the_rules_of_now(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let queue = RedisPlaces { queue: true, ..NOWHERE };
    for kind in [RedisChangeKind::Add, RedisChangeKind::Move] {
        for (line, reason) in [
            ("TIME=600\nDB_QUEUE_RETRY_AFTER=${TIME}", "DB_QUEUE_RETRY_AFTER"),
            ("REDIS_QUEUE_CONNECTION=jobs", "REDIS_QUEUE_CONNECTION"),
            ("REDIS_CACHE_CONNECTION=default", "clearing the cache would delete"),
        ] {
            let (_, site) = live().await?;
            let mut site = with_redis(site, NOWHERE).await?;
            let plain = site.environment.as_deref().unwrap().clone();
            update!(site {
                environment: format!("{plain}{line}\n")
            })
            .await?;
            let mut change = left(&site, kind, RedisStep::Environment).await?;
            update!(change { places: Json(queue) }).await?;
            let done = work(&app, &site).await?;
            assert_eq!(done.state, RedisChangeState::Failed, "{kind:?} {line}");
            let error = done.error.unwrap();
            assert!(error.contains(reason), "{kind:?} {line}: {error}");
            assert_eq!(Site::find_or_fail(site.id).await?.environment, site.environment);
        }
    }
    assert_eq!(steps(&runner), Vec::<String>::new());
    Ok(())
}

/// The names of the queues go along for an app in Rust too, and the page says when no worker looks there.
#[laravel::test]
async fn the_queue_of_a_rust_app_keeps_its_name(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let address = format!("REDIS_URL=redis+unix:///run/{}-redis/redis.sock\n", site.slug);
    let site = rust(site, &format!("{address}QUEUE_CONNECTION=database\nDB_QUEUE=emails\n")).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let queue = RedisPlaces { queue: true, ..NOWHERE };
    place(&app, &user, &site, queue).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(env(&now, "QUEUE_CONNECTION").as_deref(), Some("redis"));
    assert_eq!(env(&now, "REDIS_QUEUE").as_deref(), Some("emails"));
    Ok(())
}

/// Bob moved the sign-ins, and the page of Alice still shows them in the database.
#[laravel::test]
async fn a_move_changes_only_what_somebody_asked_for(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let seen = RedisPlaces {
        cache: true,
        sessions: true,
        ..NOWHERE
    };
    let site = with_redis(site, seen).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let redis = SiteRedis::of(site.id).await?.unwrap().id;
    app.put(format!("/sites/{}/redis/places", site.public_id))
        .signed_in_as(&user)
        .json(json!({ "redis": redis, "cache": false }))
        .await
        .assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(env(&site, "CACHE_STORE").as_deref(), Some("database"));
    assert_eq!(env(&site, "SESSION_DRIVER").as_deref(), Some("redis"));
    Ok(())
}

/// The old settings are saved, and the worker died before it looked for jobs in the place that was tried.
#[laravel::test]
async fn jobs_in_the_place_that_was_tried_are_told_after_a_stop(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = live().await?;
    let mut site = with_redis(site, NOWHERE).await?;
    let old = site.environment.as_deref().unwrap().clone();
    let id = laravel::str::uuid();
    create!(SiteRedisChange {
        site_id: site.id,
        actor: "Aina",
        kind: RedisChangeKind::Move,
        places: Json(RedisPlaces { queue: true, ..NOWHERE }),
        replaces: Json(Vec::new()),
        step: RedisStep::Undo,
        state: RedisChangeState::Running,
        environment_id: Some(id),
        error: Some("The app did not start."),
        before: Some(json!({ "keys": ["QUEUE_CONNECTION"], "text": old }).to_string()),
        was_up: true,
    })
    .await?;
    update!(site {
        environment_id: id,
        environment_pending_at: laravel::now(),
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_redis(&runner, 1);
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    let error = done.error.unwrap();
    assert!(
        error.contains("1 job came in while the queue moved") && error.contains("in Redis"),
        "{error}"
    );
    Ok(())
}

#[laravel::test]
async fn clearing_the_cache_never_signs_people_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let mut site = with_redis(site, CACHE).await?;
    support::FakeRemote::new().install(&app);
    let text = format!("{}SESSION_CONNECTION=cache\n", &**site.environment.as_deref().unwrap());
    update!(site { environment: text }).await?;
    let signs_in = RedisPlaces {
        sessions: true,
        ..CACHE
    };
    let text = refused(&place(&app, &user, &site, signs_in).await);
    assert!(text.contains("SESSION_CONNECTION"), "{text}");
    // Without the sign-ins in Redis it is a connection of the database.
    place(&app, &user, &site, NOWHERE).await.assert_redirect();
    Ok(())
}

/// The workers look only at the queues that somebody named.
#[laravel::test]
async fn a_queue_that_no_worker_looks_at_is_named_before_the_move(app: Application) -> laravel::Result<()> {
    let (user, site) = live().await?;
    let mut site = with_redis(site, CACHE).await?;
    support::FakeRemote::new().install(&app);
    let plain = site.environment.as_deref().unwrap().clone();
    for (lines, queues, told) in [
        ("", vec![], Value::Null),
        ("REDIS_QUEUE=mails\n", vec![], Value::Null),
        ("REDIS_QUEUE=mails\n", vec!["mails", "default"], Value::Null),
        // The name goes along, so the workers find it.
        ("DB_QUEUE=emails\n", vec!["emails"], Value::Null),
        ("DB_QUEUE=emails\nREDIS_QUEUE=mails\n", vec!["emails"], json!("mails")),
        ("", vec!["emails"], json!("default")),
    ] {
        update!(site {
            environment: format!("{plain}{lines}"),
            environment_config_keys: vec!["REDIS_QUEUE".to_owned(), "DB_QUEUE".to_owned()],
            queues: queues.into_iter().map(str::to_owned).collect::<Vec<_>>(),
        })
        .await?;
        app.get(format!("/sites/{}/redis", site.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("redis.unwatched", told);
    }
    // A secret stays one.
    update!(site {
        environment: format!("{plain}REDIS_QUEUE=quiet-name\n"),
        environment_config_keys: Vec::<String>::new(),
    })
    .await?;
    let page = app
        .get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await;
    page.assert_inertia().equals("redis.unwatched", "REDIS_QUEUE");
    assert!(!page.text().contains("quiet-name"));
    Ok(())
}

#[laravel::test]
async fn a_queue_name_from_another_setting_stops_the_move_before_it_is_saved(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let address = format!("REDIS_URL=redis+unix:///run/{}-redis/redis.sock\n", site.slug);
    let site = rust(
        site,
        &format!("{address}QUEUE_CONNECTION=database\nNAME=emails\nDB_QUEUE=$NAME\n"),
    )
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let page = app
        .get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await;
    let reason = "DB_QUEUE has a $ in its line, so Sokmo cannot tell the name of your queue. Enter the plain name on the \
                  Environment page first.";
    page.assert_inertia().equals("redis.queue_blocked", reason);
    assert!(!page.text().contains("$NAME"));
    let queue = RedisPlaces { queue: true, ..NOWHERE };
    assert_eq!(refused(&place(&app, &user, &site, queue).await), reason);
    assert_eq!(SiteRedisChange::query().count().await?, 0);
    assert_eq!(Site::find_or_fail(site.id).await?.environment, site.environment);
    place(&app, &user, &site, CACHE).await.assert_redirect();
    Ok(())
}

/// Jobs would go to the usual queue of the database, where nobody expects them.
#[laravel::test]
async fn a_removal_stops_when_nobody_knows_the_name_of_the_queue(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let address = format!("REDIS_URL=redis+unix:///run/{}-redis/redis.sock\n", site.slug);
    let site = rust(site, &format!("{address}QUEUE_CONNECTION=redis\nREDIS_QUEUE=$NAME\n")).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let text = refused(&remove(&app, &user, &site).await);
    assert!(text.starts_with("REDIS_QUEUE has a $"), "{text}");
    assert_eq!(SiteRedisChange::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_removal_checks_the_retry_time_again_before_writing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    removes(&runner);
    let (_, site) = live().await?;
    let mut site = with_redis(site, RedisPlaces { queue: true, ..NOWHERE }).await?;
    let plain = site.environment.as_deref().unwrap().clone();
    update!(site {
        environment: format!("{plain}TIME=600\nREDIS_QUEUE_RETRY_AFTER=${{TIME}}\n")
    })
    .await?;
    left(&site, RedisChangeKind::Remove, RedisStep::Environment).await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    assert!(done.error.unwrap().contains("REDIS_QUEUE_RETRY_AFTER"));
    assert_eq!(Site::find_or_fail(site.id).await?.environment, site.environment);
    assert!(steps(&runner).is_empty());
    Ok(())
}
