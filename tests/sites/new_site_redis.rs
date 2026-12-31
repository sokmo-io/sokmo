//! A Redis that somebody chose together with a new site.

use crate::php_sites::versions;
use crate::site_redis::{at_time, change, database_jobs, env, live_in, memory, willing, work};
use crate::support::{self, SignsIn as _};

use app::actions::{recovery, site_changes, site_redis};
use app::jobs::{ChangeSiteRedis, SetUpSite};
use app::models::{
    AuditLog, RedisChangeState, RedisNote, RedisStep, Server, SetupStatus, Site, SiteRedis, SiteRedisChange,
    SiteStatus, Team, User,
};
use app::services::ssh_keys;
use laravel::model::update;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner};

async fn server(team: &Team, agent: &str, megabytes: i64) -> laravel::Result<Server> {
    let server = unread(team, agent).await?;
    memory(&server, megabytes).await?;
    Ok(server)
}

/// A server whose memory nobody has read yet.
async fn unread(team: &Team, agent: &str) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: Some(agent),
    })
    .await?;
    Ok(server)
}

async fn create(app: &Application, user: &User, server: &Server, redis: Option<u32>) -> TestResponse {
    let form = json!({
        "server_id": server.public_id, "name": "shop", "domain": "shop.example.com", "repository": "acme/shop",
        "branch": "main", "runtime": "php", "php_version": "8.4", "database_kind": "postgresql", "redis": redis
    });
    app.post("/sites")
        .acting_as(user)
        .from("/sites/create")
        .json(form)
        .await
}

async fn the_site() -> laravel::Result<Site> {
    Site::query().first_or_fail().await
}

/// A new site with a Redis that still waits.
async fn chosen(app: &Application) -> laravel::Result<(User, Site)> {
    let (user, team) = support::owner().await?;
    let server = server(&team, "0.19.0", 1962).await?;
    create(app, &user, &server, Some(64)).await.assert_redirect();
    Ok((user, the_site().await?))
}

async fn set_up(app: &Application, runner: &FakeRunner, site: Site) -> laravel::Result<Site> {
    runner.on_key("php.status", versions(&["8.4"], None));
    runner.on_key("site.database.sign_in", FakeResponse::ok().stdout("1"));
    Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
        .await
        .assert_succeeded();
    the_site().await
}

async fn offer(app: &Application, user: &User) -> Value {
    let page = app.get("/sites/create").acting_as(user).await;
    page.assert_ok().assert_inertia().page().props["servers"][0]["redis"].clone()
}

#[laravel::test]
async fn a_new_site_gets_redis_after_its_setup(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, site) = chosen(&app).await?;
    let waits = change(&site).await?;
    assert_eq!(
        (waits.step, waits.state, waits.limit_mb),
        (RedisStep::Setup, RedisChangeState::Queued, Some(64))
    );
    assert!(waits.places.cache && waits.places.queue && !waits.places.sessions);
    let logged = AuditLog::query()
        .filter(AuditLog::action.eq("site.redis.add"))
        .first_or_fail()
        .await?;
    assert_eq!(
        (logged.actor_name.as_str(), logged.result.as_str()),
        (user.name.as_str(), "started")
    );

    // It holds its room from the start, and never stands in the way of the setup.
    assert_eq!(site_redis::kept_free(site.server_id).await?, 134);
    assert!(!site_changes::running(site.id).await?);
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    assert_eq!(work(&app, &site).await?.step, RedisStep::Setup);
    assert!(!runner.keys().iter().any(|key| key == "job.start"));

    queue.assert_not_pushed::<ChangeSiteRedis>();
    let site = set_up(&app, &runner, site).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    queue.assert_pushed_times::<ChangeSiteRedis>(1);

    let done = work(&app, &site).await?;
    assert_eq!(
        (done.state, done.error, done.note),
        (RedisChangeState::Done, None, None)
    );
    assert_eq!(SiteRedis::of(site.id).await?.map(|redis| redis.limit_mb), Some(64));
    let site = the_site().await?;
    assert_eq!(env(&site, "CACHE_STORE").as_deref(), Some("redis"));
    assert_eq!(env(&site, "QUEUE_CONNECTION").as_deref(), Some("redis"));
    assert_ne!(env(&site, "SESSION_DRIVER").as_deref(), Some("redis"));
    let socket = format!("/run/{}-redis/redis.sock", site.slug);
    assert_eq!(env(&site, "REDIS_HOST").as_deref(), Some(&*socket));
    // The step "Environment" before the first deploy says where they are.
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals(
            "first_deploy.in_redis",
            json!({ "cache": true, "queue": true, "sessions": false }),
        );
    Ok(())
}

#[laravel::test]
async fn a_site_without_the_choice_gets_none(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = server(&team, "0.19.0", 1962).await?;
    create(&app, &user, &server, None).await.assert_redirect();
    assert_eq!(SiteRedisChange::query().count().await?, 0);
    Ok(())
}

/// The site is not saved without the Redis that the form showed.
#[laravel::test]
async fn a_server_that_cannot_have_redis_refuses_the_new_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let mut server = server(&team, "0.18.0", 1962).await?;
    let refused = async |server: &Server| {
        let response = create(&app, &user, server, Some(16)).await;
        response.assert_status(422);
        response.json()["errors"]["redis"][0]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let text = refused(&server).await;
    assert!(text.starts_with("Redis needs sokmo-agent 0.19.0 or later"), "{text}");
    assert_eq!(offer(&app, &user).await["refusal"], json!(text));

    update!(server {
        agent_version: Some("0.19.0")
    })
    .await?;
    assert_eq!(
        offer(&app, &user).await,
        json!({ "limit_mb": 64, "memory": "enough", "kept_mb": 134 })
    );
    // On 1 GB it is possible, and not suggested.
    memory(&server, 957).await?;
    assert_eq!(
        offer(&app, &user).await,
        json!({ "limit_mb": 32, "memory": "small", "kept_mb": 70 })
    );
    // Another site has all of the room there.
    let other = Site::factory().recycle(&team).recycle(&server).create().await?;
    laravel::model::create!(SiteRedis {
        site_id: other.id,
        limit_mb: 64,
        version: Some("9.0.1"),
    })
    .await?;
    let text = refused(&server).await;
    assert!(text.contains("One more needs at least 16 MB."), "{text}");
    assert_eq!(offer(&app, &user).await["refusal"], json!(text));
    assert_eq!(Site::query().count().await?, 1);
    Ok(())
}

/// What somebody pasted before the setup ended stays theirs.
#[laravel::test]
async fn a_pasted_setting_stays_out_of_redis_and_the_page_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    for (line, cache, queue, state) in [
        ("CACHE_STORE=memcached", "memcached", "redis", RedisChangeState::Done),
        (
            "REDIS_HOST=redis.example.com",
            "database",
            "database",
            RedisChangeState::Failed,
        ),
    ] {
        let mut site = live_in(&team).await?;
        let old = env(&site, line.split('=').next().unwrap()).unwrap();
        let text = site
            .environment
            .as_deref()
            .unwrap()
            .replace(&format!("{}={old}", line.split('=').next().unwrap()), line);
        update!(site { environment: text }).await?;
        planned(&site).await?;
        let runner = support::FakeRemote::new().install(&app);
        willing(&runner, 64);
        let end = work(&app, &site).await?;
        assert_eq!(end.state, state, "{line}: {:?}", end.error);
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(env(&site, "CACHE_STORE").as_deref(), Some(cache));
        assert_eq!(env(&site, "QUEUE_CONNECTION").as_deref(), Some(queue));
        if state == RedisChangeState::Done {
            let note = end.note.unwrap_or_default();
            assert!(note.starts_with("You set CACHE_STORE yourself"), "{note}");
            assert_eq!(end.note_about, Some(RedisNote::KeptYours));
        } else {
            assert!(!runner.keys().iter().any(|key| key == "job.start"));
            assert_eq!(env(&site, "REDIS_HOST").as_deref(), Some("redis.example.com"));
        }
    }
    Ok(())
}

async fn planned(site: &Site) -> laravel::Result<()> {
    let user = User::query().first_or_fail().await?;
    let server = Server::find_or_fail(site.server_id).await?;
    site_redis::plan(&user, site, &server, 64).await
}

#[laravel::test]
async fn a_failed_setup_keeps_the_choice_and_the_page_waits_for_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mut site) = chosen(&app).await?;
    update!(site {
        setup_status: SetupStatus::Failed
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    // Longer than a change waits for a busy server. The setup has as long as it needs.
    let mut old = change(&site).await?;
    update!(old {
        created_at: laravel::now().minus(1.days()).timestamp()
    })
    .await?;
    assert_eq!(work(&app, &site).await?.step, RedisStep::Setup);
    assert!(runner.history().is_empty());
    app.get(format!("/sites/{}/redis", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("redis_change.step", "setup")
        .equals("redis_change.state", "queued");

    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    // Nobody adds a second one meanwhile, also between the setup and the minute's check.
    let twice = app
        .post(format!("/sites/{}/redis", site.public_id))
        .signed_in_as(&user)
        .json(json!({ "limit_mb": 64, "cache": true }))
        .await;
    twice.assert_status(422);
    let said = twice.json()["errors"]["redis"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(said.contains("Sokmo adds the Redis"), "{said}");
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    Ok(())
}

/// The hourly look for lost work must see a site whose Redis has not begun.
#[laravel::test]
async fn a_waiting_redis_hides_no_lost_work(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, mut site) = chosen(&app).await?;
    update!(site {
        environment_id: laravel::str::uuid(),
        environment_pending_at: laravel::now().minus((recovery::ENVIRONMENT_LOST_AFTER_MINUTES + 1).minutes()),
        environment_claimed: true,
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.environments, 1);
    Ok(())
}

/// A site that is set up and was never deployed. `lines` were pasted while its Redis waited.
async fn pasted(app: &Application, runner: &FakeRunner, lines: &[(&str, &str)]) -> laravel::Result<Site> {
    let (_, site) = chosen(app).await?;
    let mut site = set_up(app, runner, site).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let mut text = site.environment.as_deref().unwrap().clone();
    for (key, value) in lines {
        let old: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with(&format!("{key}=")))
            .collect();
        text = format!("{}\n{key}={value}\n", old.join("\n"));
    }
    update!(site { environment: text }).await?;
    Ok(site)
}

/// The database of a new site can come from another server, with its jobs.
#[laravel::test]
async fn a_queue_that_is_not_surely_empty_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let site = pasted(
        &app,
        &runner,
        &[
            ("DB_URL", "pgsql://a:b@db.example.com:5432/shop"),
            ("QUEUE_CONNECTION", "database"),
        ],
    )
    .await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert!(!done.places.queue && done.places.cache);
    assert_eq!(done.note_about, Some(RedisNote::QueueStays));
    let note = done.note.unwrap_or_default();
    assert!(note.contains("another database than its own one"), "{note}");
    let site = the_site().await?;
    assert_eq!(env(&site, "QUEUE_CONNECTION").as_deref(), Some("database"));
    assert_eq!(env(&site, "CACHE_STORE").as_deref(), Some("redis"));
    Ok(())
}

#[laravel::test]
async fn a_new_site_with_jobs_keeps_its_queue(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (answer, words) in [
        (FakeResponse::ok().stdout(database_jobs(20)), "20 jobs are not done yet"),
        (FakeResponse::exit(2).stderr("no server"), "could not count the jobs"),
    ] {
        let team = support::owner().await?.1;
        let mut site = live_in(&team).await?;
        update!(site {
            current_release_id: None::<u64>,
            status: SiteStatus::Waiting,
        })
        .await?;
        planned(&site).await?;
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("site.queue.status", answer);
        willing(&runner, 64);
        let done = work(&app, &site).await?;
        assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
        assert_eq!(done.note_about, Some(RedisNote::QueueStays));
        let note = done.note.unwrap_or_default();
        assert!(note.contains(words), "{note}");
        let site = Site::find_or_fail(site.id).await?;
        assert_eq!(env(&site, "QUEUE_CONNECTION").as_deref(), Some("database"));
    }
    Ok(())
}

/// Without an app nothing uses the old settings, so nobody has to restart it.
#[laravel::test]
async fn a_setting_saved_before_the_first_deploy_does_not_hold_redis(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let mut site = pasted(&app, &runner, &[("MAIL_FROM_NAME", "Shop")]).await?;
    update!(site {
        environment_changes: vec!["MAIL_FROM_NAME".to_owned()],
        environment_pending_at: laravel::now(),
    })
    .await?;
    // Its write comes first.
    assert_eq!(work(&app, &site).await?.step, RedisStep::Setup);
    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>
    })
    .await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    let site = the_site().await?;
    assert!(site.environment_changes.contains(&"MAIL_FROM_NAME".to_owned()));
    Ok(())
}

/// The first deploy was cut off. The wish waits until Sokmo knows what runs.
#[laravel::test]
async fn redis_waits_while_nobody_knows_what_runs(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let team = support::owner().await?.1;
    let mut site = live_in(&team).await?;
    planned(&site).await?;
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    update!(site {
        running_release: Some("releases/1".to_owned())
    })
    .await?;
    let waits = work(&app, &site).await?;
    assert_eq!((waits.step, waits.state), (RedisStep::Setup, RedisChangeState::Queued));
    assert!(
        waits
            .error
            .unwrap_or_default()
            .contains("which release of this site runs")
    );
    update!(site {
        running_release: None::<String>
    })
    .await?;
    assert_eq!(work(&app, &site).await?.state, RedisChangeState::Done);
    Ok(())
}

/// Laravel's own examples can be the choice of a person too, when this site had another value.
#[laravel::test]
async fn every_value_that_somebody_pasted_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let lines = [
        ("QUEUE_CONNECTION", "sync"),
        ("CACHE_STORE", "file"),
        ("SESSION_DRIVER", "redis"),
    ];
    let site = pasted(&app, &runner, &lines).await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    let site = the_site().await?;
    for (key, value) in lines {
        assert_eq!(env(&site, key).as_deref(), Some(value), "{key}");
    }
    assert!(site_redis::is_connected(&site));
    let note = done.note.unwrap_or_default();
    assert!(
        note.starts_with("You set CACHE_STORE and QUEUE_CONNECTION yourself"),
        "{note}"
    );
    Ok(())
}

/// Jobs that were left behind are more urgent than a setting that stayed.
#[laravel::test]
async fn a_note_about_jobs_comes_before_a_kept_setting(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let team = support::owner().await?.1;
    let mut site = live_in(&team).await?;
    let text = site
        .environment
        .as_deref()
        .unwrap()
        .replace("CACHE_STORE=database", "CACHE_STORE=memcached");
    update!(site { environment: text }).await?;
    planned(&site).await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        "site.queue.status",
        3,
        FakeResponse::ok().stdout(database_jobs(2)),
    );
    willing(&runner, 64);
    let done = work(&app, &site).await?;
    assert_eq!(
        (done.state, done.note_about),
        (RedisChangeState::Done, Some(RedisNote::JobsLeft))
    );
    let note = done.note.unwrap_or_default();
    assert!(note.contains("2 jobs came in while the queue moved"), "{note}");
    assert!(note.contains("You set CACHE_STORE yourself"), "{note}");
    Ok(())
}

/// The room can change between the form and its answer.
#[laravel::test]
async fn a_new_site_never_gets_more_than_its_form_showed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = server(&team, "0.19.0", 1962).await?;
    let other = Site::factory().recycle(&team).recycle(&server).create().await?;
    let mut others = laravel::model::create!(SiteRedis {
        site_id: other.id,
        limit_mb: 224,
        version: Some("9.0.1"),
    })
    .await?;
    let response = create(&app, &user, &server, Some(64)).await;
    response.assert_status(422);
    let text = response.json()["errors"]["redis"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(text.contains("32 MB now, and not 64 MB"), "{text}");
    assert_eq!(Site::query().count().await?, 1);

    update!(others { limit_mb: 32 }).await?;
    create(&app, &user, &server, Some(32)).await.assert_redirect();
    let site = Site::query().filter(Site::name.eq("shop")).first_or_fail().await?;
    assert_eq!(change(&site).await?.limit_mb, Some(32));
    Ok(())
}

/// A new server has no reading yet, and one can lack its memory.
#[laravel::test]
async fn a_server_with_an_unknown_memory_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let server = unread(&team, "0.19.0").await?;
    assert_eq!(
        offer(&app, &user).await,
        json!({ "limit_mb": 64, "memory": "unknown", "kept_mb": 134 })
    );
    create(&app, &user, &server, Some(64)).await.assert_redirect();
    Ok(())
}

/// An import can end while the settings are written. No app is needed for that.
#[laravel::test]
async fn jobs_that_an_import_brings_during_the_change_are_named(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let team = support::owner().await?.1;
    let mut site = live_in(&team).await?;
    update!(site {
        current_release_id: None::<u64>,
        status: SiteStatus::Waiting,
    })
    .await?;
    planned(&site).await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        "site.queue.status",
        3,
        FakeResponse::ok().stdout(database_jobs(50)),
    );
    willing(&runner, 64);
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert_eq!(done.note_about, Some(RedisNote::JobsLeft));
    let note = done.note.unwrap_or_default();
    assert!(note.contains("50 jobs came in while the queue moved"), "{note}");
    Ok(())
}

/// Without a host, Laravel looks at this machine, and the port says that it is another Redis there.
#[laravel::test]
async fn a_port_of_a_person_is_a_redis_of_their_own(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let mut site = pasted(&app, &runner, &[("REDIS_PORT", "6380")]).await?;
    let text = site.environment.as_deref().unwrap();
    let text: String = text
        .lines()
        .filter(|line| !line.starts_with("REDIS_HOST="))
        .map(|line| format!("{line}\n"))
        .collect();
    update!(site { environment: text }).await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Failed);
    let error = done.error.unwrap_or_default();
    assert!(error.contains("REDIS_PORT"), "{error}");
    assert_eq!(env(&the_site().await?, "REDIS_PORT").as_deref(), Some("6380"));
    assert!(!runner.keys().iter().any(|key| key == "job.start"));
    Ok(())
}

/// The page has no button for a queue that nobody can count.
#[laravel::test]
async fn a_pasted_queue_that_nobody_can_count_says_the_true_way(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let site = pasted(
        &app,
        &runner,
        &[("QUEUE_CONNECTION", "sqs"), ("CACHE_STORE", "memcached")],
    )
    .await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert_eq!(done.note_about, Some(RedisNote::KeptYours));
    let note = done.note.unwrap_or_default();
    assert!(note.contains("You set CACHE_STORE yourself"), "{note}");
    assert!(!note.contains("QUEUE_CONNECTION yourself"), "{note}");
    assert!(
        note.contains("set QUEUE_CONNECTION to another place on the page Environment"),
        "{note}"
    );
    Ok(())
}

/// The rest of the app uses Redis all the same.
#[laravel::test]
async fn a_pasted_connection_for_the_queue_keeps_only_the_queue_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let site = pasted(&app, &runner, &[("REDIS_QUEUE_CONNECTION", "jobs")]).await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert_eq!(done.note_about, Some(RedisNote::QueueStays));
    let note = done.note.unwrap_or_default();
    assert!(note.contains("REDIS_QUEUE_CONNECTION"), "{note}");
    let now = the_site().await?;
    assert_eq!(env(&now, "CACHE_STORE").as_deref(), Some("redis"));
    assert_ne!(env(&now, "QUEUE_CONNECTION").as_deref(), Some("redis"));
    Ok(())
}

#[laravel::test]
async fn a_queue_name_from_another_setting_keeps_only_the_queue_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    willing(&runner, 64);
    let site = pasted(&app, &runner, &[("DB_QUEUE", "${NAME}")]).await?;
    let done = work(&app, &site).await?;
    assert_eq!(done.state, RedisChangeState::Done, "{:?}", done.error);
    assert_eq!(done.note_about, Some(RedisNote::QueueStays));
    let note = done.note.unwrap_or_default();
    assert!(note.contains("DB_QUEUE has a $"), "{note}");
    let now = the_site().await?;
    assert_eq!(env(&now, "CACHE_STORE").as_deref(), Some("redis"));
    assert_ne!(env(&now, "QUEUE_CONNECTION").as_deref(), Some("redis"));
    Ok(())
}

/// Six PHP sites fit on 1 GB, and five beside a Redis.
#[laravel::test]
async fn the_form_warns_about_the_memory_with_and_without_redis(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = server(&team, "0.19.0", 957).await?;
    for _ in 0..5 {
        let mut site = Site::factory().recycle(&team).recycle(&server).create().await?;
        update!(site {
            runtime: app::models::Runtime::Php,
            php_version: "8.4"
        })
        .await?;
    }
    let page = app.get("/sites/create").acting_as(&user).await;
    let page = page.assert_inertia();
    let server = &page.page().props["servers"][0];
    assert_eq!(server["php_full"], Value::Null);
    assert!(server["redis"]["php_full"].is_string(), "{}", server["redis"]);
    assert_eq!(server["redis"]["kept_mb"], 70);
    Ok(())
}
