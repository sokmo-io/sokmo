use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::{self, SignsIn as _};

use app::actions::{recovery, site_redis};
use app::jobs::ChangeSiteRedis;
use app::models::{
    AppFacts, AuditLog, Membership, RedisChangeKind, RedisChangeState, RedisPlaces, RedisStep, Release, Runtime,
    Server, ServerMetric, SetupStatus, Site, SiteAppReading, SiteDatabase, SiteRedis, SiteRedisChange, Team, TeamRole,
    User,
};
use app::services::ssh_keys;
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::{FakeHealth, FakeHealthChecker, FakeResponse, FakeRunner};

/// What a Laravel app has from its example file.
const EXAMPLE: &str = "APP_NAME=Laravel\nCACHE_STORE=database\nQUEUE_CONNECTION=database\nSESSION_DRIVER=database\n\
                       REDIS_CLIENT=phpredis\nREDIS_HOST=127.0.0.1\nREDIS_PASSWORD=null\nREDIS_PORT=6379\n";
pub(crate) const NOWHERE: RedisPlaces = RedisPlaces {
    cache: false,
    queue: false,
    sessions: false,
};

/// A live Laravel PHP site on a server that can have Redis.
pub(crate) async fn live_in(team: &Team) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: Some("0.19.0"),
    })
    .await?;
    memory(&server, 1962).await?;
    let name = site.database_name();
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: app::models::PHP_PROGRAM,
        environment: format!(
            "APP_KEY=kept\nDATABASE_URL=postgres://{name}:x@127.0.0.1:5432/{name}\n\
                              {}{EXAMPLE}",
            database(&name)
        ),
        environment_config_keys: config(),
    })
    .await?;
    Ok(site)
}

/// What everybody who sees the site may read of its environment.
fn config() -> Vec<String> {
    EXAMPLE
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, _)| key.to_owned())
        .filter(|key| key != "REDIS_PASSWORD")
        .collect()
}

fn database(name: &str) -> String {
    format!("DB_CONNECTION=pgsql\nDB_HOST=127.0.0.1\nDB_PORT=5432\nDB_DATABASE={name}\n")
}

pub(crate) async fn live() -> laravel::Result<(User, Site)> {
    let (owner, team) = support::owner().await?;
    Ok((owner, live_in(&team).await?))
}

pub(crate) async fn memory(server: &Server, megabytes: i64) -> laravel::Result<()> {
    create!(ServerMetric {
        server_id: server.id,
        mem_total_bytes: Some(megabytes * 1024 * 1024),
        captured_at: laravel::now(),
    })
    .await?;
    Ok(())
}

/// The same site with Redis, and these places in it.
pub(crate) async fn with_redis(mut site: Site, places: RedisPlaces) -> laravel::Result<Site> {
    create!(SiteRedis {
        site_id: site.id,
        limit_mb: 64,
        version: Some("9.0.1"),
    })
    .await?;
    let place = |redis: bool| if redis { "redis" } else { "database" };
    let name = site.database_name();
    update!(site {
        environment: format!(
            "APP_NAME=Laravel\nDATABASE_URL=postgres://{name}:x@127.0.0.1:5432/{name}\n{}CACHE_STORE={}\nQUEUE_CONNECTION={}\nSESSION_DRIVER={}\nREDIS_HOST=/run/{}-redis/redis.sock\n\
             REDIS_PORT=0\nREDIS_CLIENT=phpredis\nREDIS_PREFIX={}-{}-\n",
            database(&name),
            place(places.cache),
            place(places.queue),
            place(places.sessions),
            site.slug,
            site.slug,
            site.id
        ),
    })
    .await?;
    Ok(site)
}

pub(crate) fn job(kind: &str, state: &str, more: Value) -> FakeResponse {
    let mut status = json!({
        "answer": "job", "id": "x", "kind": kind, "state": state, "step": "installing", "started_at": 1,
        "updated_at": 9, "finished_at": (state != "running").then_some(9), "bytes": 0, "problem": null
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        status[key] = value.clone();
    }
    FakeResponse::ok().stdout(status.to_string())
}

pub(crate) fn agent(runner: &FakeRunner) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.19.0 protocol 1 configured"),
    );
}

/// A server that does everything that it is asked for.
pub(crate) fn willing(runner: &FakeRunner, limit: u32) {
    agent(runner);
    in_the_database(runner, 0);
    in_redis(runner, 0);
    let ready = json!({ "redis": { "version": "9.0.1", "limit_mb": limit, "socket": "/run/shop-redis/redis.sock" } });
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("set_redis", "succeeded", ready.clone()));
    }
}

pub(crate) fn in_the_database(runner: &FakeRunner, jobs: u64) {
    runner.on_key("site.queue.status", FakeResponse::ok().stdout(database_jobs(jobs)));
}

pub(crate) fn database_jobs(jobs: u64) -> String {
    json!({
        "state": "ready", "failed": [],
        "queues": [{ "queue": "mail", "pending": jobs, "reserved": 0, "oldest_seconds": null, "failed": 0 }]
    })
    .to_string()
}

pub(crate) fn in_redis(runner: &FakeRunner, jobs: u64) {
    runner.on_key("redis.status", FakeResponse::ok().stdout(redis_status(jobs)));
}

fn redis_status(jobs: u64) -> String {
    json!({ "running": true, "version": "9.0.1", "used_bytes": 1_000_000, "limit_bytes": 67_108_864, "jobs": jobs })
        .to_string()
}

/// Another answer for only the `nth` command with this key.
pub(crate) fn at_time(runner: &FakeRunner, key: &'static str, nth: usize, answer: FakeResponse) {
    let count = AtomicUsize::new(0);
    runner.on(
        move |command| command.key == key && count.fetch_add(1, Ordering::Relaxed) + 1 == nth,
        answer,
    );
}

/// Presses "Add Redis".
pub(crate) async fn add(app: &Application, user: &User, site: &Site, more: Value) -> TestResponse {
    let mut body = json!({ "limit_mb": 64, "cache": true, "queue": true, "sessions": false, "replaces": [] });
    for (key, value) in more.as_object().into_iter().flatten() {
        body[key] = value.clone();
    }
    app.post(format!("/sites/{}/redis", site.public_id))
        .signed_in_as(user)
        .json(body)
        .await
}

pub(crate) async fn place(app: &Application, user: &User, site: &Site, places: RedisPlaces) -> TestResponse {
    app.put(format!("/sites/{}/redis/places", site.public_id))
        .signed_in_as(user)
        .json(json!({
            "cache": places.cache, "queue": places.queue, "sessions": places.sessions, "redis": shown(site).await
        }))
        .await
}

pub(crate) async fn limit(app: &Application, user: &User, site: &Site, limit: u32) -> TestResponse {
    app.put(format!("/sites/{}/redis", site.public_id))
        .signed_in_as(user)
        .json(json!({ "limit_mb": limit, "redis": shown(site).await }))
        .await
}

/// The Redis that the page of this site shows now.
async fn shown(site: &Site) -> Option<u64> {
    SiteRedis::of(site.id).await.unwrap().map(|redis| redis.id)
}

pub(crate) async fn remove(app: &Application, user: &User, site: &Site) -> TestResponse {
    app.delete(format!("/sites/{}/redis", site.public_id))
        .signed_in_as(user)
        .json(json!({ "data_goes": true, "redis": shown(site).await }))
        .await
}

pub(crate) fn refused(response: &TestResponse) -> String {
    response.assert_status(422);
    response.json()["errors"]["redis"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

pub(crate) async fn change(site: &Site) -> laravel::Result<SiteRedisChange> {
    Ok(SiteRedisChange::latest(site.id).await?.expect("a change"))
}

pub(crate) async fn work(app: &Application, site: &Site) -> laravel::Result<SiteRedisChange> {
    let change_id = change(site).await?.id;
    Box::pin(app.job(ChangeSiteRedis { change_id }).into_future())
        .await
        .assert_succeeded();
    change(site).await
}

pub(crate) fn env(site: &Site, key: &str) -> Option<String> {
    let text = site.environment.as_deref().map_or("", String::as_str);
    let line = text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
    line.map(str::to_owned)
}

/// The steps on the server that change something, in their order.
pub(crate) fn steps(runner: &FakeRunner) -> Vec<String> {
    runner
        .keys()
        .into_iter()
        .filter(|key| ["job.start", "site.env", "site.restart"].contains(&key.as_str()))
        .collect()
}

fn sent(runner: &FakeRunner) -> JobWork {
    let history = runner.history();
    let start = history.iter().find(|command| command.key == "job.start").unwrap();
    serde_json::from_slice::<JobRequest>(start.stdin.as_deref().unwrap())
        .unwrap()
        .work
}

/// The site is free again, and has what it had.
async fn assert_as_before(site: &Site) -> laravel::Result<Site> {
    let now = Site::find_or_fail(site.id).await?;
    // Also in the same order, because a line can use one above it.
    assert_eq!(now.environment.as_deref(), site.environment.as_deref());
    assert!(now.environment_pending_at.is_none() && now.environment_error.is_none());
    assert_eq!(now.environment_changes.0, Vec::<String>::new());
    Ok(now)
}

#[laravel::test]
async fn redis_is_there_before_the_app_looks_for_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);

    add(&app, &user, &site, json!({})).await.assert_redirect();
    assert_eq!(steps(&runner), Vec::<String>::new());
    let done = work(&app, &site).await?;

    assert_eq!(
        (done.state, done.error, done.note),
        (RedisChangeState::Done, None, None)
    );
    assert_eq!(steps(&runner)[..2], ["job.start", "site.env"]);
    assert!(matches!(sent(&runner), JobWork::SetRedis { limit_mb: 64, .. }));
    let now = Site::find_or_fail(site.id).await?;
    let socket = format!("/run/{}-redis/redis.sock", site.slug);
    for (key, value) in [
        ("REDIS_HOST", Some(&*socket)),
        ("REDIS_PORT", Some("0")),
        ("REDIS_PASSWORD", None),
        ("REDIS_PREFIX", Some(&*format!("{}-{}-", site.slug, site.id))),
        ("CACHE_STORE", Some("redis")),
        ("QUEUE_CONNECTION", Some("redis")),
        ("SESSION_DRIVER", Some("database")),
        ("APP_KEY", Some("kept")),
    ] {
        assert_eq!(env(&now, key).as_deref(), value, "{key}");
    }
    assert!(now.environment_error.is_none() && now.environment_changes.0.is_empty());
    let has = SiteRedis::of(site.id).await?.unwrap();
    assert_eq!((has.limit_mb, has.version.as_deref()), (64, Some("9.0.1")));
    // What it replaced is told, and the lines themselves are gone.
    assert!(done.before.is_none());
    let wrote = site_redis::wrote(&now).await?;
    let host = wrote.iter().find(|line| line.key == "REDIS_HOST").unwrap();
    assert_eq!(
        (host.was.as_deref(), host.value.as_deref()),
        (Some("127.0.0.1"), Some(&*socket))
    );
    assert!(
        wrote
            .iter()
            .any(|line| line.key == "REDIS_PASSWORD" && line.value.is_none())
    );
    for result in ["started", "succeeded"] {
        app.assert_database_has("audit_logs", json!({ "action": "site.redis.add", "result": result }))
            .await;
    }
    Ok(())
}

#[laravel::test]
async fn redis_is_useful_without_the_cache_and_the_queue(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    // Jobs may wait in the database, because the queue stays there.
    runner.forget_answers();
    willing(&runner, 64);
    at_time(
        &runner,
        "site.queue.status",
        1,
        FakeResponse::ok().stdout(database_jobs(5)),
    );

    add(&app, &user, &site, json!({ "cache": false, "queue": false }))
        .await
        .assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(site_redis::places(&now), NOWHERE);
    assert!(site_redis::is_connected(&now));
    Ok(())
}

#[laravel::test]
async fn the_queue_moves_only_when_it_is_empty(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_the_database(&runner, 3);
    let text = refused(&add(&app, &user, &site, json!({})).await);
    assert!(text.starts_with("3 jobs are not done yet"), "{text}");
    assert_eq!(SiteRedisChange::query().count().await?, 0);

    // A server that does not say it is no yes.
    runner.forget_answers();
    agent(&runner);
    runner.on_key("site.queue.status", FakeResponse::exit(2).stderr("no server"));
    let text = refused(&add(&app, &user, &site, json!({})).await);
    assert!(text.contains("did not say just now how many jobs wait"), "{text}");

    // The cache alone moves at once.
    add(&app, &user, &site, json!({ "queue": false }))
        .await
        .assert_redirect();
    Ok(())
}

/// The page of an unfinished setup leaves such a queue out. This one was open while somebody changed the workers.
#[laravel::test]
async fn an_unfinished_setup_moves_no_queue_away_from_the_workers(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_the_database(&runner, 0);
    let down =
        json!({ "running": false, "version": null, "used_bytes": null, "limit_bytes": 67_108_864, "jobs": null });
    runner.on_key("redis.status", FakeResponse::ok().stdout(down.to_string()));
    let redis = create!(SiteRedis {
        site_id: site.id,
        limit_mb: 64,
    })
    .await?;
    let environment = format!("{}REDIS_QUEUE=emails\n", site.environment.as_ref().unwrap().as_str());
    update!(site {
        environment,
        queues: vec!["default".to_owned()]
    })
    .await?;
    let text = refused(&add(&app, &user, &site, json!({ "redis": redis.id })).await);
    assert!(text.contains("do not look at the queue"), "{text}");
    assert_eq!(SiteRedisChange::query().count().await?, 0);

    update!(site {
        queues: vec!["default".to_owned(), "emails".to_owned()]
    })
    .await?;
    add(&app, &user, &site, json!({ "redis": redis.id }))
        .await
        .assert_redirect();
    assert!(change(&site).await?.places.queue);
    Ok(())
}

#[laravel::test]
async fn a_job_that_comes_in_before_the_change_keeps_the_queue(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        "site.queue.status",
        2,
        FakeResponse::ok().stdout(database_jobs(1)),
    );
    willing(&runner, 64);

    add(&app, &user, &site, json!({})).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    assert!(done.error.unwrap().starts_with("1 job is not done yet"));
    assert_as_before(&site).await?;
    assert_eq!(steps(&runner), ["job.start"]);
    // Redis itself is there, and the page can go on from here.
    assert!(SiteRedis::of(site.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn a_job_that_comes_in_during_the_change_is_named(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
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
    let note = done.note.unwrap_or_default();
    assert!(note.starts_with("2 jobs came in while the queue moved"), "{note}");
    Ok(())
}

#[laravel::test]
async fn an_app_that_does_not_work_with_redis_gets_its_old_settings_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    at_time(
        &runner,
        "site.restart",
        1,
        FakeResponse::exit(1).stderr("the app did not start"),
    );

    add(&app, &user, &site, json!({})).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    let error = done.error.unwrap();
    assert!(error.contains("The old settings are back"), "{error}");
    assert_as_before(&site).await?;
    assert_eq!(
        steps(&runner),
        ["job.start", "site.env", "site.restart", "site.env", "site.restart"]
    );
    Ok(())
}

#[laravel::test]
async fn a_site_that_does_not_answer_is_not_changed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let health = FakeHealthChecker::new([FakeHealth::Status(500)]);
    let runner = support::FakeRemote::new().with_health(health).install(&app);
    willing(&runner, 64);

    add(&app, &user, &site, json!({})).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert!(done.error.unwrap().contains("does not answer with 200 now"));
    assert_as_before(&site).await?;
    assert_eq!(steps(&runner), ["job.start"]);
    Ok(())
}

#[laravel::test]
async fn the_app_leaves_redis_before_the_server_removes_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let everywhere = RedisPlaces {
        cache: true,
        queue: true,
        sessions: true,
    };
    let site = with_redis(site, everywhere).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_redis(&runner, 0);
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("remove_redis", "succeeded", json!({ "step": "removing" })));
    }

    remove(&app, &user, &site).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!((done.state, done.error), (RedisChangeState::Done, None));
    let order = steps(&runner);
    assert_eq!(
        (order[0].as_str(), order.last().unwrap().as_str()),
        ("site.env", "job.start")
    );
    assert!(matches!(sent(&runner), JobWork::RemoveRedis { .. }));
    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(site_redis::places(&now), NOWHERE);
    assert_eq!((env(&now, "REDIS_HOST"), env(&now, "REDIS_PORT")), (None, None));
    assert!(SiteRedis::of(site.id).await?.is_none());
    Ok(())
}

#[laravel::test]
async fn a_removal_deletes_no_job_and_asks_about_the_data(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let queue = RedisPlaces { queue: true, ..NOWHERE };
    let site = with_redis(site, queue).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_redis(&runner, 12);
    let address = format!("/sites/{}/redis", site.public_id);
    for body in [json!({}), json!({ "data_goes": false })] {
        let response = app.delete(&address).signed_in_as(&user).json(body).await;
        response.assert_status(422);
        let text = response.json()["errors"]["data_goes"][0]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(text.contains("no backup has it"), "{text}");
    }
    let text = refused(&remove(&app, &user, &site).await);
    assert!(text.starts_with("12 jobs are not done yet"), "{text}");

    // The last word has the server, which stops Redis first.
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    in_redis(&runner, 0);
    let more = json!({ "problem": "redis_in_use", "redis_jobs": 2 });
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("remove_redis", "failed", more.clone()));
    }
    remove(&app, &user, &site).await.assert_redirect();
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    let error = done.error.unwrap();
    assert!(
        error.contains("Redis is still there. 2 jobs came in at the last moment"),
        "{error}"
    );
    assert!(SiteRedis::of(site.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn a_removal_asks_to_confirm_and_only_managers_change_redis(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    support::FakeRemote::new().install(&app);
    let address = format!("/sites/{}/redis", site.public_id);
    app.delete(&address)
        .acting_as(&user)
        .json(json!({ "data_goes": true }))
        .await
        .assert_status(423);
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let other = user.clone();
        let team = Team::find_or_fail(site.team_id).await?;
        other.teams().detach(team.id).await?;
        other.teams().attach((team.id, joined!(Membership { role }))).await?;
        app.delete(&address)
            .signed_in_as(&other)
            .json(json!({ "data_goes": true }))
            .await
            .assert_status(403);
        add(&app, &other, &site, json!({})).await.assert_status(403);
        place(&app, &other, &site, NOWHERE).await.assert_status(403);
        app.put(&address)
            .signed_in_as(&other)
            .json(json!({ "limit_mb": 128 }))
            .await
            .assert_status(403);
    }
    assert_eq!(SiteRedisChange::query().count().await?, 0);
    Ok(())
}

/// A change as a dead worker left it.
pub(crate) async fn left(site: &Site, kind: RedisChangeKind, step: RedisStep) -> laravel::Result<SiteRedisChange> {
    let places = RedisPlaces { cache: true, ..NOWHERE };
    create!(SiteRedisChange {
        site_id: site.id,
        actor: "Aina",
        kind,
        limit_mb: (kind == RedisChangeKind::Add).then_some(64),
        places: Json(if kind == RedisChangeKind::Remove {
            NOWHERE
        } else {
            places
        }),
        replaces: Json(Vec::new()),
        step,
    })
    .await
}

/// What a change of the cache keeps to put it back.
fn before(environment: &str) -> String {
    json!({ "keys": ["CACHE_STORE"], "text": environment }).to_string()
}

#[laravel::test]
async fn another_worker_goes_on_after_each_step(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;

    // The job was sent, and the server has finished it since.
    let site = live_in(&team).await?;
    let mut change = left(&site, RedisChangeKind::Add, RedisStep::Server).await?;
    update!(change {
        state: RedisChangeState::Running,
        job_id: Some(laravel::str::uuid7()),
        sent_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    assert!(!runner.keys().contains(&"job.start".to_owned()), "it was sent twice");

    // The server has Redis, and nothing was written for the site.
    let site = live_in(&team).await?;
    left(&site, RedisChangeKind::Add, RedisStep::Environment).await?;
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    assert_eq!(
        env(&Site::find_or_fail(site.id).await?, "CACHE_STORE").as_deref(),
        Some("redis")
    );

    // The new settings were saved, and nobody knows whether the server has them.
    let site = live_in(&team).await?;
    let old = site.environment.as_deref().unwrap().clone();
    let id = laravel::str::uuid();
    let mut change = left(&site, RedisChangeKind::Add, RedisStep::Environment).await?;
    update!(change {
        environment_id: Some(id),
        was_up: true,
        before: Some(before(&old)),
    })
    .await?;
    let mut half = Site::find_or_fail(site.id).await?;
    update!(half {
        environment: old.replace("CACHE_STORE=database", "CACHE_STORE=redis"),
        environment_id: id,
        environment_pending_at: laravel::now(),
        environment_claimed: true,
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    assert_eq!(steps(&runner), ["site.env", "site.restart"]);
    let now = Site::find_or_fail(site.id).await?;
    assert!(now.environment_pending_at.is_none() && !now.environment_claimed);

    // It did not work, and the old settings were not back yet.
    let site = live_in(&team).await?;
    let old = site.environment.as_deref().unwrap().clone();
    let mut change = left(&site, RedisChangeKind::Add, RedisStep::Undo).await?;
    update!(change {
        error: Some("The app did not start."),
        before: Some(before(&old)),
    })
    .await?;
    let mut half = Site::find_or_fail(site.id).await?;
    update!(half {
        environment: old.replace("CACHE_STORE=database", "CACHE_STORE=redis"),
        environment_error: "The app did not start.",
    })
    .await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    assert!(
        done.error
            .unwrap()
            .starts_with("The app did not start. The old settings are back")
    );
    assert_as_before(&site).await?;

    // The site left Redis, and the server still has it.
    let site = with_redis(live_in(&team).await?, NOWHERE).await?;
    left(&site, RedisChangeKind::Remove, RedisStep::Server).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner);
    for key in ["job.start", "job.status"] {
        runner.on_key(key, job("remove_redis", "succeeded", json!({ "step": "removing" })));
    }
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    assert!(SiteRedis::of(site.id).await?.is_none());
    Ok(())
}

#[laravel::test]
async fn a_busy_server_gets_the_job_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        "job.start",
        1,
        FakeResponse::ok().stdout(r#"{"answer":"busy","running":"other"}"#),
    );
    willing(&runner, 64);
    add(&app, &user, &site, json!({ "queue": false }))
        .await
        .assert_redirect();

    let waits = work(&app, &site).await?;
    assert_eq!((waits.state, waits.job_id), (RedisChangeState::Queued, None));
    assert!(waits.error.unwrap().contains("works on something else now"));
    let done = work(&app, &site).await?;
    assert_eq!((done.state, done.error), (RedisChangeState::Done, None));
    Ok(())
}

#[laravel::test]
async fn one_change_at_a_time_and_the_site_waits_for_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    support::FakeRemote::new().install(&app);
    limit(&app, &user, &site, 128).await.assert_redirect();
    refused(&limit(&app, &user, &site, 96).await);
    assert!(app::actions::site_changes::running(site.id).await?);
    assert_eq!(SiteRedisChange::query().count().await?, 1);
    // Another save of the environment would be written over the one of the change.
    let response = app
        .post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&user)
        .json(json!({ "key": "NEW", "value": "1" }))
        .await;
    assert!(response.status().is_client_error(), "{}", response.status());
    Ok(())
}

#[laravel::test]
async fn a_smaller_limit_asks_no_room_and_a_larger_one_does(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 32);
    // The server lost memory since: all Redis together may have 64 MB now.
    app.travel(1.minutes());
    memory(&Server::find_or_fail(site.server_id).await?, 480).await?;
    let text = refused(&limit(&app, &user, &site, 256).await);
    assert!(text.contains("together may have"), "{text}");
    limit(&app, &user, &site, 32).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    assert_eq!(SiteRedis::of(site.id).await?.unwrap().limit_mb, 32);
    // The limit is nothing that the app has to know.
    assert_eq!(steps(&runner), ["job.start"]);
    Ok(())
}

#[laravel::test]
async fn a_server_without_room_or_with_an_old_agent_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let text = refused(&add(&app, &user, &site, json!({ "limit_mb": 1024 })).await);
    assert!(
        text.contains("together may have") && text.contains("MB or less."),
        "{text}"
    );

    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        agent_version: Some("0.18.0")
    })
    .await?;
    let text = refused(&add(&app, &user, &site, json!({ "queue": false })).await);
    assert!(text.starts_with("Redis needs sokmo-agent 0.19.0 or later"), "{text}");
    app.get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("redis.agent.has", "0.18.0")
        .equals("redis.agent.needs", "0.19.0");
    Ok(())
}

#[laravel::test]
async fn nothing_of_a_person_is_replaced_without_a_yes(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    update!(site {
        environment: "CACHE_STORE=memcached\nQUEUE_CONNECTION=sync\nREDIS_CLIENT=predis\n"
    })
    .await?;
    let text = refused(&add(&app, &user, &site, json!({ "queue": false })).await);
    assert!(text.contains("You set REDIS_CLIENT, CACHE_STORE yourself"), "{text}");
    let yes = json!({ "queue": false, "replaces": ["REDIS_CLIENT", "CACHE_STORE"] });
    add(&app, &user, &site, yes).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);

    let mut site = live_in(&Team::find_or_fail(site.team_id).await?).await?;
    update!(site {
        environment: "REDIS_HOST=redis.example.com\nQUEUE_CONNECTION=sync\n"
    })
    .await?;
    let text = refused(&add(&app, &user, &site, json!({ "queue": false })).await);
    assert!(text.starts_with("This site uses its own Redis already."), "{text}");
    Ok(())
}

#[laravel::test]
async fn two_sites_with_one_app_name_have_two_prefixes(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let mut prefixes = Vec::new();
    for _ in 0..2 {
        let site = live_in(&team).await?;
        assert_eq!(env(&site, "APP_NAME").as_deref(), Some("Laravel"));
        add(&app, &user, &site, json!({})).await.assert_redirect();
        assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
        prefixes.push(env(&Site::find_or_fail(site.id).await?, "REDIS_PREFIX").unwrap());
    }
    assert_ne!(prefixes[0], prefixes[1]);
    Ok(())
}

#[laravel::test]
async fn a_rust_app_without_the_feature_gets_no_redis(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    update!(site {
        runtime: Runtime::Rust,
        environment: "APP_NAME=Laravel\n"
    })
    .await?;
    let release = Release::query()
        .filter(Release::site_id.eq(site.id))
        .first_or_fail()
        .await?;
    let mut read = create!(SiteAppReading {
        site_id: site.id,
        release_id: release.id,
        facts: Json(AppFacts {
            built_with_redis: Some(false),
            ..AppFacts::default()
        }),
    })
    .await?;
    let text = refused(&add(&app, &user, &site, json!({ "queue": false })).await);
    assert!(text.starts_with("This app is built without Redis"), "{text}");

    update!(read {
        facts: Json(AppFacts {
            built_with_redis: Some(true),
            ..AppFacts::default()
        })
    })
    .await?;
    add(&app, &user, &site, json!({ "queue": false }))
        .await
        .assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    let address = env(&Site::find_or_fail(site.id).await?, "REDIS_URL").unwrap();
    assert_eq!(address, format!("redis+unix:///run/{}-redis/redis.sock", site.slug));
    Ok(())
}

#[laravel::test]
async fn a_pasted_file_does_not_quietly_lead_the_app_away(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, RedisPlaces { cache: true, ..NOWHERE }).await?;
    support::FakeRemote::new().install(&app);
    let entries: Vec<Value> = EXAMPLE
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| json!({ "key": key, "value": value }))
        .collect();
    let response = app
        .post(format!("/sites/{}/environment/import/preview", site.public_id))
        .signed_in_as(&user)
        .json(json!({ "entries": entries }))
        .await;
    response.assert_ok();
    let answer = response.json();
    let held: Vec<&str> = answer["keys"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["hold"].is_string())
        .filter_map(|entry| entry["key"].as_str())
        .collect();
    assert_eq!(held, ["CACHE_STORE", "REDIS_HOST", "REDIS_PASSWORD", "REDIS_PORT"]);
    Ok(())
}

#[laravel::test]
async fn the_page_gets_facts_and_no_secret(app: Application) -> laravel::Result<()> {
    let (user, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let environment = site
        .environment
        .as_deref()
        .unwrap()
        .replace("REDIS_PASSWORD=null", "REDIS_PASSWORD=not-real");
    update!(site {
        environment: environment.as_str()
    })
    .await?;
    let page = app
        .get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await;
    page.assert_ok()
        .assert_inertia()
        .equals("tab", "redis")
        .equals("redis.redis", Value::Null)
        .equals("redis.connected", false)
        .equals("redis.suggested", 64)
        .equals("redis.highest", 256)
        .equals("redis.settings.connection.0.key", "REDIS_HOST")
        .equals("redis.settings.connection.0.now", "127.0.0.1")
        .equals("redis.settings.connection.0.why", "example_address");
    assert!(!page.text().contains("not-real"));

    let site = with_redis(site, RedisPlaces { queue: true, ..NOWHERE }).await?;
    in_redis(&runner, 0);
    app.get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("redis.redis.limit_mb", 64)
        .equals("redis.connected", true)
        .equals("redis.places.queue", true)
        .equals("redis.horizon", false)
        .equals("redis.settings.connection", json!([]));
    // Its workers look at other queues than Horizon would, so the page has to say it.
    create!(SiteAppReading {
        site_id: site.id,
        release_id: site.current_release_id.unwrap(),
        facts: Json(AppFacts {
            horizon: true,
            ..AppFacts::default()
        }),
    })
    .await?;
    app.get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("redis.horizon", true);
    Ok(())
}

#[laravel::test]
async fn the_memory_of_redis_counts_for_the_php_sites(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let shows = async |start: &str, kept: u64, redis: bool| {
        app.get(format!("/sites/{}/php", site.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("php_values.usual.start", start)
            .equals("php_values.memory.kept", kept)
            .equals("php_values.memory.redis", redis);
    };
    let server = Server::find_or_fail(site.server_id).await?;
    memory(&server, 957).await?;
    // The processes of two sites can always run on 1 GB, but not beside a Redis.
    let mut other = Site::factory().recycle(&server).create().await?;
    update!(other {
        runtime: Runtime::Php,
        php_version: "8.4"
    })
    .await?;
    let kept = site_redis::kept_free(server.id).await?;
    assert_eq!(kept, 0);
    shows("ready", 512, false).await;
    with_redis(site.clone(), NOWHERE).await?;
    // Twice the limit, and what the program itself takes.
    assert_eq!(site_redis::kept_free(server.id).await?, 134);
    let mut servers = vec![server.clone()];
    Server::load_latest_metric(&mut servers).await?;
    let offers = site_redis::Offer::of_all(&servers).await?;
    assert_eq!(offers.get(&server.id).map(|offer| offer.kept_free), Some(134));
    shows("needed", 646, true).await;
    // A change that is not over counts with the larger limit.
    let mut change = left(&site, RedisChangeKind::Limit, RedisStep::Server).await?;
    update!(change { limit_mb: Some(128) }).await?;
    assert_eq!(site_redis::kept_free(server.id).await?, 262);
    Ok(())
}

#[laravel::test]
async fn the_diary_tells_who_changed_redis(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, site) = live().await?;
    let site = with_redis(site, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let cache = RedisPlaces { cache: true, ..NOWHERE };
    place(&app, &user, &site, cache).await.assert_redirect();
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    let logs = AuditLog::query()
        .filter(AuditLog::action.eq("site.redis.move"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    let told: Vec<_> = logs
        .iter()
        .map(|log| (log.actor_name.as_str(), log.result.as_str()))
        .collect();
    assert_eq!(told, [(user.name.as_str(), "started"), ("Sokmo", "succeeded")]);
    // Nothing to do twice.
    let text = refused(&place(&app, &user, &site, cache).await);
    assert!(text.contains("already"), "{text}");
    Ok(())
}

/// The hourly look for lost work would clear the ID that the change needs, and it could never go on.
#[laravel::test]
async fn the_recovery_leaves_the_settings_of_a_change_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut site = live_in(&team).await?;
    let mut change = left(&site, RedisChangeKind::Add, RedisStep::Environment).await?;
    let id = laravel::str::uuid();
    update!(change {
        state: RedisChangeState::Running,
        environment_id: Some(id),
        before: Some(before(site.environment.as_deref().unwrap())),
        was_up: true,
    })
    .await?;
    let long_ago = laravel::now().minus((recovery::ENVIRONMENT_LOST_AFTER_MINUTES + 1).minutes());
    update!(site {
        environment_id: id,
        environment_pending_at: long_ago.clone(),
        environment_claimed: true,
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.environments, 0);
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    // Without a change, the same site is lost work.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        environment_id: id,
        environment_pending_at: long_ago,
        environment_claimed: true,
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.environments, 1);
    Ok(())
}

/// Six sites fit on 1 GB. With a Redis there, five are enough for the warning.
#[laravel::test]
async fn a_server_is_full_earlier_with_a_redis_on_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let site = live_in(&team).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    memory(&server, 957).await?;
    for _ in 0..4 {
        let mut other = Site::factory().recycle(&team).recycle(&server).create().await?;
        update!(other {
            runtime: Runtime::Php,
            php_version: "8.4"
        })
        .await?;
    }
    let full = async || {
        let page = app.get("/sites/create").acting_as(&user).await;
        page.assert_inertia().page().props["servers"][0]["php_full"].clone()
    };
    assert_eq!(full().await, Value::Null);
    with_redis(site, NOWHERE).await?;
    assert!(full().await.is_string());
    Ok(())
}

/// The copy of the panel says that a change is open, and on the server it ended long ago.
#[laravel::test]
async fn a_restored_panel_does_not_go_on_with_a_change(app: Application) -> laravel::Result<()> {
    let (_, site) = live().await?;
    let mut change = left(&site, RedisChangeKind::Add, RedisStep::Environment).await?;
    update!(change {
        before: Some(before("CACHE_STORE=database\n"))
    })
    .await?;
    let other = with_redis(live_in(&Team::find_or_fail(site.team_id).await?).await?, NOWHERE).await?;
    let runner = support::FakeRemote::new().install(&app);
    app.command("sokmo:after-restore").await.assert_successful();
    let ended = SiteRedisChange::latest(site.id).await?.unwrap();
    assert_eq!(ended.state, RedisChangeState::Failed);
    assert!(ended.finished_at.is_some() && ended.before.is_none());
    assert!(ended.error.unwrap().contains("older copy of itself"));
    // The limit can be another one by now, so the panel asks for it, and does nothing else.
    assert!(SiteRedis::of(other.id).await?.unwrap().unsure);
    assert!(runner.history().is_empty());
    in_redis(&runner, 0);
    site_redis::move_along().await?;
    assert_eq!(runner.keys(), ["redis.status"; 2]);
    assert!(!SiteRedis::of(other.id).await?.unwrap().unsure);
    Ok(())
}

#[laravel::test]
async fn the_queue_page_knows_whether_the_jobs_wait_in_the_redis_of_the_site(app: Application) -> laravel::Result<()> {
    let (user, site) = live().await?;
    agent(&support::FakeRemote::new().install(&app));
    let site = with_redis(site, RedisPlaces { cache: true, ..NOWHERE }).await?;
    let elsewhere = site.environment.as_deref().cloned().unwrap_or_default();
    let ours = elsewhere.replace("QUEUE_CONNECTION=database", "QUEUE_CONNECTION=redis");
    let socket = format!("/run/{}-redis/redis.sock", site.slug);
    for (environment, there) in [
        (elsewhere, false),
        (ours.clone(), true),
        (ours.replace(&socket, "redis.example.com"), false),
    ] {
        update!(Site::query().filter(Site::id.eq(site.id)) {
            environment: environment
        })
        .await?;
        app.get(format!("/sites/{}/queue", site.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("queue.in_site_redis", there);
    }
    update!(Site::query().filter(Site::id.eq(site.id)) {
        environment: ours,
        environment_changes: vec!["REDIS_HOST".to_owned()],
    })
    .await?;
    app.get(format!("/sites/{}/queue", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("queue.in_site_redis", false);
    Ok(())
}
