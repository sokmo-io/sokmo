//! Laravel Horizon in the place of a site's queue workers.

use crate::php_sites::versions;
use crate::site_redis::{NOWHERE, agent, live, place, refused, remove, willing, with_redis};
use crate::support::{self, SignsIn as _};

use std::sync::Arc;

use app::jobs::{ReadLiveCode, ReadRelease, SetUpSite};
use app::models::{
    AppFacts, RedisPlaces, Release, Server, SetupStatus, Site, SiteAppReading, SiteRedis, SiteRedisChange, Team,
    TeamRole, User,
};
use app::services::github::GitHub;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::redis::REDIS_AGENT;
use sokmo_engine::{FakeResponse, FakeRunner};
use sokmo_github::FakeHttpClient;

const QUEUE: RedisPlaces = RedisPlaces { queue: true, ..NOWHERE };

/// The release that is live has `laravel/horizon`.
async fn in_app(site: &Site) -> laravel::Result<()> {
    create!(SiteAppReading {
        site_id: site.id,
        release_id: site.current_release_id.unwrap(),
        facts: Json(AppFacts {
            horizon: true,
            ..AppFacts::default()
        }),
    })
    .await?;
    Ok(())
}

/// A site that can have Horizon.
async fn ready() -> laravel::Result<(User, Site)> {
    let (user, site) = live().await?;
    let site = with_redis(site, QUEUE).await?;
    in_app(&site).await?;
    Ok((user, site))
}

/// The same with Horizon in the place of the workers.
async fn on() -> laravel::Result<(User, Site)> {
    let (user, mut site) = ready().await?;
    update!(site {
        horizon: true,
        horizon_there: true,
    })
    .await?;
    Ok((user, site))
}

async fn choose(app: &Application, user: &User, site: &Site, horizon: bool) -> TestResponse {
    app.put(format!("/sites/{}", site.public_id))
        .signed_in_as(user)
        .json(json!({ "horizon": horizon }))
        .await
}

fn why(response: &TestResponse) -> String {
    response.assert_status(422);
    let errors = &response.json()["errors"];
    errors["horizon"][0].as_str().unwrap_or_default().to_owned()
}

async fn seen(app: &Application, user: &User, site: &Site, tab: &str) -> Value {
    let page = app
        .get(format!("/sites/{}/{tab}", site.public_id))
        .acting_as(user)
        .await;
    page.assert_inertia().prop("horizon").cloned().unwrap_or_default()
}

async fn again(site: &Site) -> laravel::Result<Site> {
    Site::find_or_fail(site.id).await
}

#[laravel::test]
async fn only_an_app_with_horizon_hears_of_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, site) = live().await?;
    let site = with_redis(site, QUEUE).await?;
    for tab in ["settings", "queue"] {
        assert_eq!(seen(&app, &user, &site, tab).await, Value::Null, "{tab}");
    }
    // Nobody read its release yet.
    assert!(why(&choose(&app, &user, &site, true).await).contains("has not read the code"));
    in_app(&site).await?;
    for tab in ["settings", "queue"] {
        let expected = json!({ "in_app": true, "missing": null });
        assert_eq!(seen(&app, &user, &site, tab).await, expected, "{tab}");
    }
    // No other page asks.
    assert_eq!(seen(&app, &user, &site, "logs").await, Value::Null);
    assert!(!again(&site).await?.horizon);
    Ok(())
}

/// A roll back to an older release leaves the choice on, and somebody has to be able to take it back.
#[laravel::test]
async fn the_choice_stays_when_the_release_has_none(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, mut site) = live().await?;
    update!(site { horizon: true }).await?;
    // Nobody read that release yet, and that is not the same as a release without it.
    let expected = json!({ "in_app": null, "missing": "redis" });
    assert_eq!(seen(&app, &user, &site, "settings").await, expected);
    create!(SiteAppReading {
        site_id: site.id,
        release_id: site.current_release_id.unwrap(),
        facts: Json(AppFacts::default()),
    })
    .await?;
    let expected = json!({ "in_app": false, "missing": "redis" });
    assert_eq!(seen(&app, &user, &site, "settings").await, expected);
    choose(&app, &user, &site, false).await.assert_redirect();
    assert!(!again(&site).await?.horizon);
    assert_eq!(seen(&app, &user, &site, "settings").await, Value::Null);
    assert!(why(&choose(&app, &user, &site, true).await).contains("no laravel/horizon"));
    Ok(())
}

#[laravel::test]
async fn it_says_which_part_is_missing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, site) = live().await?;
    in_app(&site).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;

    update!(server {
        agent_version: Some("0.18.0")
    })
    .await?;
    assert_eq!(seen(&app, &user, &site, "settings").await["missing"], "agent");
    assert!(why(&choose(&app, &user, &site, true).await).contains("0.19.0"));

    update!(server {
        agent_version: Some("0.19.0")
    })
    .await?;
    assert_eq!(seen(&app, &user, &site, "settings").await["missing"], "redis");
    assert!(why(&choose(&app, &user, &site, true).await).contains("no Redis"));

    // It is there, and the jobs go to the database.
    let site = with_redis(site, NOWHERE).await?;
    assert_eq!(seen(&app, &user, &site, "settings").await["missing"], "queue");
    assert!(why(&choose(&app, &user, &site, true).await).contains("Move the queue"));

    // The settings lead there, and the server never had it.
    let mut site = with_queue_in(site, "redis").await?;
    let mut redis = SiteRedis::of(site.id).await?.unwrap();
    update!(redis {
        version: None::<String>
    })
    .await?;
    assert_eq!(seen(&app, &user, &site, "settings").await["missing"], "redis");
    update!(redis { version: Some("9.0.1") }).await?;

    // The app has a Redis of its own for its jobs.
    let own = format!(
        "{}REDIS_QUEUE_CONNECTION=reports\n",
        site.environment.as_deref().unwrap()
    );
    let ours = site.environment.clone();
    update!(site { environment: own }).await?;
    assert_eq!(seen(&app, &user, &site, "settings").await["missing"], "queue");
    assert!(!why(&choose(&app, &user, &site, true).await).is_empty());
    update!(site { environment: ours }).await?;

    assert_eq!(seen(&app, &user, &site, "settings").await["missing"], Value::Null);
    queue.assert_not_pushed::<SetUpSite>();
    assert!(!again(&site).await?.horizon);
    Ok(())
}

async fn with_queue_in(mut site: Site, place: &str) -> laravel::Result<Site> {
    let environment = site
        .environment
        .as_deref()
        .unwrap()
        .replace("QUEUE_CONNECTION=database", &format!("QUEUE_CONNECTION={place}"));
    update!(site { environment }).await?;
    Ok(site)
}

#[laravel::test]
async fn the_server_hears_of_the_choice(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, mut site) = ready().await?;
    update!(site { workers: 3 }).await?;
    assert!(!site.target()?.workers.horizon);
    assert_eq!(site.target()?.worker_units().len(), 3);
    choose(&app, &user, &site, true).await.assert_redirect();
    let saved = again(&site).await?;
    assert!(saved.horizon && saved.setup_waiting_at.is_some());
    assert!(saved.target()?.workers.horizon);
    // One unit has Horizon, however many workers there were.
    assert_eq!(saved.target()?.worker_units().len(), 1);
    queue.assert_pushed::<SetUpSite>();
    // The number stays for the way back.
    choose(&app, &user, &site, false).await.assert_redirect();
    assert_eq!(again(&site).await?.target()?.worker_units().len(), 3);
    Ok(())
}

/// Nothing may keep somebody from the usual workers, also when Redis is gone or the server is too old.
#[laravel::test]
async fn the_usual_workers_are_always_possible(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, site) = on().await?;
    SiteRedis::of(site.id).await?.unwrap().delete().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        agent_version: Some("0.18.0")
    })
    .await?;
    choose(&app, &user, &site, false).await.assert_redirect();
    assert!(!again(&site).await?.horizon);
    Ok(())
}

#[laravel::test]
async fn who_only_deploys_cannot_choose(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (_, site) = ready().await?;
    let member = User::factory()
        .with_role(TeamRole::Deployer)
        .recycle(&Team::find_or_fail(site.team_id).await?)
        .create()
        .await?;
    choose(&app, &member, &site, true).await.assert_forbidden();
    assert!(!again(&site).await?.horizon);
    Ok(())
}

/// Horizon would fail and start again without end, and nobody would do the jobs.
#[laravel::test]
async fn the_queue_stays_while_horizon_needs_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = on().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    empty(&runner);
    let none = SiteRedisChange::query().filter(SiteRedisChange::site_id.eq(site.id));
    for answer in [
        remove(&app, &user, &site).await,
        place(&app, &user, &site, NOWHERE).await,
    ] {
        let said = refused(&answer);
        assert!(said.contains("Choose the usual workers in Settings first"), "{said}");
    }
    // The cache has nothing to do with it.
    let cache = RedisPlaces { cache: true, ..QUEUE };
    place(&app, &user, &site, cache).await.assert_redirect();
    none.clone().delete().await?;

    // Somebody chose the usual workers, and the server still has Horizon.
    update!(site { horizon: false }).await?;
    for answer in [
        remove(&app, &user, &site).await,
        place(&app, &user, &site, NOWHERE).await,
    ] {
        assert!(refused(&answer).contains("not there yet"), "{}", refused(&answer));
    }
    assert!(!none.clone().exists().await?);

    update!(site { horizon_there: false }).await?;
    remove(&app, &user, &site).await.assert_redirect();
    assert!(none.exists().await?);
    Ok(())
}

/// The other way round: Redis goes already, and Horizon would come after it.
#[laravel::test]
async fn horizon_waits_for_the_end_of_a_change_of_redis(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = ready().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    empty(&runner);
    remove(&app, &user, &site).await.assert_redirect();
    choose(&app, &user, &site, true).await.assert_status(422);
    assert!(!again(&site).await?.horizon);
    Ok(())
}

/// A server whose Redis has no job.
fn empty(runner: &FakeRunner) {
    says(runner, json!(null));
}

fn says(runner: &FakeRunner, horizon: Value) {
    let status = json!({
        "running": true, "version": "9.0.1", "used_bytes": 1, "limit_bytes": 67_108_864, "jobs": 0, "queues": []
    });
    says_all(runner, status, horizon);
}

fn says_all(runner: &FakeRunner, mut status: Value, horizon: Value) {
    if !horizon.is_null() {
        status["horizon"] = horizon;
    }
    runner.on_key("redis.status", FakeResponse::ok().stdout(status.to_string()));
}

async fn now(app: &Application, user: &User, site: &Site) -> Value {
    let page = app
        .get(format!("/sites/{}/queue", site.public_id))
        .signed_in_as(user)
        .await
        .assert_inertia()
        .reload_only(&["horizon_now"])
        .await;
    page.prop("horizon_now").cloned().unwrap_or_default()
}

#[laravel::test]
async fn the_page_says_after_a_minute_that_nothing_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = on().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);

    let works = json!({ "runs": "horizon", "processes": 3, "queues": ["default", "mail"] });
    says(&runner, works.clone());
    let seen = now(&app, &user, &site).await;
    assert_eq!(
        (&seen["runs"], &seen["processes"]),
        (&works["runs"], &works["processes"])
    );
    assert_eq!(seen["queues"], works["queues"]);
    assert_eq!((&seen["redis"], &seen["quiet"]), (&json!("answers"), &json!(false)));

    // Horizon runs, and has no process for this site. Then nothing runs at all. Both do no job.
    for quiet in [
        json!({ "runs": "horizon", "processes": 0, "queues": [] }),
        json!({ "runs": "nothing", "processes": 0, "queues": [] }),
    ] {
        runner.forget_answers();
        says(&runner, quiet);
        app.travel(20.seconds());
        assert_eq!(now(&app, &user, &site).await["quiet"], false);
        app.travel(40.seconds());
        assert_eq!(now(&app, &user, &site).await["quiet"], false);
        app.travel(30.seconds());
        assert_eq!(now(&app, &user, &site).await["quiet"], true);
        // It works again, so the next minute begins from the start.
        runner.forget_answers();
        says(&runner, works.clone());
        app.travel(20.seconds());
        assert_eq!(now(&app, &user, &site).await["quiet"], false);
    }

    // Nobody looked for an hour. What was seen before that says nothing about the time between.
    runner.forget_answers();
    says(&runner, json!({ "runs": "nothing", "processes": 0, "queues": [] }));
    app.travel(20.seconds());
    now(&app, &user, &site).await;
    app.travel(1.hours());
    assert_eq!(now(&app, &user, &site).await["quiet"], false);

    // The usual worker of a release without Horizon is no trouble.
    runner.forget_answers();
    says(&runner, json!({ "runs": "usual_worker", "processes": 0, "queues": [] }));
    app.travel(90.seconds());
    let seen = now(&app, &user, &site).await;
    assert_eq!((&seen["runs"], &seen["quiet"]), (&json!("usual_worker"), &json!(false)));
    Ok(())
}

#[laravel::test]
async fn only_a_site_with_horizon_asks_its_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = ready().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    says(&runner, json!(null));
    assert_eq!(now(&app, &user, &site).await, Value::Null);
    assert!(!runner.keys().iter().any(|key| key == "redis.status"));
    // The choice is not on the server yet.
    update!(site { horizon: true }).await?;
    let seen = now(&app, &user, &site).await;
    assert_eq!((&seen["there"], &seen["quiet"]), (&json!(false), &json!(false)));
    assert!(runner.keys().iter().any(|key| key == "redis.status"));
    Ok(())
}

/// It is one service, and starts as many processes as the app says.
#[laravel::test]
async fn a_server_counts_one_process_for_a_site_with_horizon(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, mut site) = on().await?;
    update!(site {
        workers: 5,
        setup_status: SetupStatus::Ok,
    })
    .await?;
    create!(app::models::Daemon {
        site_id: site.id,
        kind: app::models::DaemonKind::Worker,
        unit_name: format!("{}-worker@.service", site.slug),
        status: app::models::DaemonStatus::Active,
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: Some("ssh-ed25519 AAAA"),
    })
    .await?;
    let counted = async || {
        app.get(format!("/servers/{}", server.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .prop("contents")
            .map(|contents| contents["workers"].clone())
    };
    assert_eq!(counted().await, Some(json!(1)));
    update!(site { horizon: false }).await?;
    assert_eq!(counted().await, Some(json!(5)));
    Ok(())
}

async fn write(app: &Application, user: &User, site: &Site, change: Value) -> TestResponse {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(user)
        .json(change)
        .await
}

/// Each way to save the environment ends in the same transaction.
#[laravel::test]
async fn no_change_of_the_environment_takes_the_queue_from_horizon(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let (user, mut site) = on().await?;
    let set = |key: &str, value: &str| json!({ "key": key, "value": value });
    let leaving = [
        set("QUEUE_CONNECTION", "database"),
        set("REDIS_QUEUE_CONNECTION", "reports"),
        set("REDIS_HOST", "10.0.0.7"),
        set("REDIS_URL", "redis://10.0.0.7:6379"),
        set("REDIS_PASSWORD", "another"),
        json!({ "key": "REDIS_HOST", "remove": true }),
        json!({ "key": "QUEUE_CONNECTION", "remove": true }),
    ];
    let before = again(&site).await?.environment;
    for change in &leaving {
        let answer = write(&app, &user, &site, change.clone()).await;
        answer.assert_status(422);
        let said = answer.json()["errors"]["key"][0].to_string();
        assert!(
            said.contains("Choose the usual workers in Settings first"),
            "{change}: {said}"
        );
    }
    let import = |entries: Value| {
        app.post(format!("/sites/{}/environment/import", site.public_id))
            .signed_in_as(&user)
            .json(json!({ "entries": entries }))
    };
    let entry = |key: &str, value: &str| json!({ "key": key, "value": value, "expand": false });
    let pasted = import(json!([
        entry("MAIL_FROM", "a@example.com"),
        entry("QUEUE_CONNECTION", "sync")
    ]))
    .await;
    pasted.assert_status(422);
    assert!(pasted.json()["errors"].to_string().contains("usual workers"));
    let kept = again(&site).await?;
    assert_eq!(kept.environment, before, "all of a change or nothing");
    assert!(kept.environment_changes.0.is_empty());

    // The usual workers are chosen, and their setup did not work yet.
    update!(site {
        horizon: false,
        setup_status: SetupStatus::Failed,
    })
    .await?;
    let answer = write(&app, &user, &site, leaving[0].clone()).await;
    answer.assert_status(422);
    assert!(answer.json()["errors"]["key"][0].to_string().contains("not there yet"));

    // The server has them now, so the queue may go wherever a person wants.
    update!(site {
        horizon_there: false,
        setup_status: SetupStatus::Ok,
    })
    .await?;
    write(&app, &user, &site, leaving[0].clone()).await.assert_redirect();
    assert!(again(&site).await?.environment != before);
    Ok(())
}

#[laravel::test]
async fn every_other_change_of_the_environment_stays_possible(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    for (key, value) in [
        ("APP_ENV", "staging"),
        ("CACHE_STORE", "redis"),
        ("REDIS_QUEUE", "orders"),
    ] {
        let (user, site) = on().await?;
        let answer = write(&app, &user, &site, json!({ "key": key, "value": value })).await;
        answer.assert_redirect();
        assert_eq!(again(&site).await?.environment_changes.0, [key]);
    }
    Ok(())
}

/// The agent of a server whose setup works, or fails at the step that writes the units.
fn set_up(app: &Application, version: &str, works: bool) -> FakeRunner {
    let runner = support::FakeRemote::new().install(app);
    let version = format!("sokmo-agent {version} protocol 1 configured");
    runner.on_key("agent.version", FakeResponse::ok().stdout(version));
    runner.on_key("php.status", versions(&["8.4"], None));
    runner.on_key("site.database.sign_in", FakeResponse::ok().stdout("1"));
    if !works {
        runner.on_key("site.apply", FakeResponse::exit(1).stderr("The connection was lost"));
    }
    runner
}

async fn after_setup(app: &Application, site: &Site) -> laravel::Result<Site> {
    let site = again(site).await?;
    Box::pin(app.job(SetUpSite { site: site.clone() }).into_future())
        .await
        .assert_succeeded();
    again(&site).await
}

/// A setup that failed may have left it, and only one that worked says that it is gone.
#[laravel::test]
async fn horizon_counts_as_there_until_a_setup_worked_without_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = ready().await?;
    set_up(&app, "0.19.0", false);
    choose(&app, &user, &site, true).await.assert_redirect();
    // Already now: a panel that is cut off in the middle of the setup writes nothing at its end.
    assert!(again(&site).await?.horizon_there);
    let site = after_setup(&app, &site).await?;
    assert_eq!((site.setup_status, site.horizon_there), (SetupStatus::Failed, true));
    choose(&app, &user, &site, false).await.assert_redirect();
    let site = after_setup(&app, &site).await?;
    assert_eq!((site.setup_status, site.horizon_there), (SetupStatus::Failed, true));

    set_up(&app, "0.19.0", true);
    let site = after_setup(&app, &site).await?;
    assert_eq!(site.setup_error, None);
    assert_eq!((site.setup_status, site.horizon_there), (SetupStatus::Ok, false));
    Ok(())
}

/// The copy of the panel is from before somebody chose Horizon.
#[laravel::test]
async fn a_restored_panel_finds_the_horizon_that_it_does_not_know(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = ready().await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    app.command("sokmo:after-restore").await.assert_successful();
    agent(&runner);
    says(
        &runner,
        json!({ "runs": "horizon", "processes": 3, "queues": ["default"] }),
    );
    app::actions::site_redis::move_along().await?;
    let site = again(&site).await?;
    assert!(site.horizon_there && !site.horizon);
    assert!(site.setup_waiting_at.is_some(), "a setup brings the usual workers back");
    let reason = refused(&remove(&app, &user, &site).await);
    assert!(reason.contains("Horizon can still run"), "{reason}");
    Ok(())
}

/// An older agent refuses the whole site when it reads a word that it does not know.
#[laravel::test]
async fn an_old_agent_never_gets_horizon_and_the_way_back_works(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = on().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    assert!(server.required_agent().await? >= REDIS_AGENT);
    update!(server {
        agent_version: Some("0.18.0")
    })
    .await?;
    let runner = set_up(&app, "0.18.0", true);
    site = after_setup(&app, &site).await?;
    assert_eq!(site.setup_status, SetupStatus::Failed);
    let error = site.setup_error.clone().unwrap_or_default();
    assert!(
        error.contains("Sites with Laravel Horizon need sokmo-agent 0.19.0 or later"),
        "{error}"
    );
    assert!(!runner.keys().iter().any(|key| key == "site.apply"));

    choose(&app, &user, &site, false).await.assert_redirect();
    assert!(server.required_agent().await? < REDIS_AGENT);
    site = after_setup(&app, &site).await?;
    assert_eq!((site.setup_error, site.setup_status), (None, SetupStatus::Ok));
    assert!(runner.keys().iter().any(|key| key == "site.apply"));
    Ok(())
}

/// What GitHub says about the next release that Sokmo reads.
fn github(http: &FakeHttpClient, package: &str) {
    let composer = json!({ "require": { "php": "^8.3", "laravel/framework": "^13.0", package: "*" } }).to_string();
    let lock = json!({ "packages": [{ "name": package, "version": "1.0.0" }] }).to_string();
    let blob = |text: String| json!({ "__typename": "Blob", "text": text, "isTruncated": false });
    let body = json!({ "data": { "repository": { "p0": blob(composer), "p1": blob(lock) } } });
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-29T12:00:00Z"}"#)
        .respond(200, body.to_string());
}

/// Sokmo reads the release of a failed deploy too, and that is not the one that runs.
#[laravel::test]
async fn a_failed_deploy_does_not_take_the_choice_away(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(Arc::clone(&http)));
    let (user, site) = live().await?;
    let mut site = with_redis(site, QUEUE).await?;
    support::github_app(&Team::find_or_fail(site.team_id).await?).await?;
    let runs = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let other = Release::factory().for_(Release::site, &site).create().await?;
    for (release, package) in [(&runs, "laravel/horizon"), (&other, "laravel/tinker")] {
        github(&http, package);
        let job = ReadRelease {
            site: again(&site).await?,
            release: release.clone(),
        };
        app.job(job).await.assert_succeeded();
        let expected = json!({ "in_app": true, "missing": null });
        assert_eq!(seen(&app, &user, &site, "settings").await, expected, "{package}");
    }
    choose(&app, &user, &site, true).await.assert_redirect();

    // A release that nobody has read goes live. A site that can have Horizon asks for it, without any protection.
    let third = Release::factory().for_(Release::site, &site).create().await?;
    site = again(&site).await?;
    update!(site {
        current_release: &third
    })
    .await?;
    assert_eq!(seen(&app, &user, &site, "settings").await["in_app"], Value::Null);
    app::actions::site_protection::read_code(&site).await?;
    queue.assert_pushed_times::<ReadLiveCode>(1);
    github(&http, "laravel/horizon");
    app.job(ReadLiveCode { site: site.clone() }).await.assert_succeeded();
    assert_eq!(seen(&app, &user, &site, "settings").await["in_app"], true);
    Ok(())
}

#[laravel::test]
async fn a_new_app_env_that_waits_is_not_named(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = on().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    says(&runner, json!({ "runs": "horizon", "processes": 0, "queues": [] }));
    let environment = format!("{}APP_ENV=production\n", site.environment.as_deref().unwrap());
    update!(site {
        environment,
        environment_config_keys: vec!["APP_ENV".to_owned()],
    })
    .await?;
    let seen = now(&app, &user, &site).await;
    assert_eq!(
        (&seen["app_env"], &seen["app_env_waits"]),
        (&json!("production"), &json!(false))
    );
    update!(site {
        environment_changes: vec!["APP_ENV".to_owned()]
    })
    .await?;
    let seen = now(&app, &user, &site).await;
    assert_eq!((&seen["app_env"], &seen["app_env_waits"]), (&Value::Null, &json!(true)));
    Ok(())
}

#[laravel::test]
async fn a_silent_redis_is_not_a_stopped_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = on().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    let works = json!({ "runs": "horizon", "processes": 3, "queues": ["default"] });
    for (status, expected) in [
        (json!({ "running": false, "limit_bytes": 67_108_864 }), "silent"),
        (
            json!({ "running": false, "stopped": true, "limit_bytes": 67_108_864 }),
            "stopped",
        ),
    ] {
        runner.forget_answers();
        says_all(&runner, status, works.clone());
        assert_eq!(now(&app, &user, &site).await["redis"], expected);
    }
    Ok(())
}
