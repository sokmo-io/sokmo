use crate::support;

use app::models::{Runtime, Site, SiteDatabase, TeamRole};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

#[laravel::test]
async fn the_page_gets_the_encoding_only_when_it_is_not_utf8(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    // An agent before 0.17.0 on a database server does not say it, and makes the next one like the cluster.
    for (says, shown, agent) in [
        (json!("SQL_ASCII"), true, Some("0.17.0")),
        (json!("SQL_ASCII"), true, Some("0.16.0")),
        (json!("SQL_ASCII"), true, None),
        (json!("UTF8"), false, Some("0.17.0")),
        (json!(null), false, Some("0.16.0")),
    ] {
        let (mut site, _) = support::site_with_releases(&team, 1).await?;
        // A Secret with the same text does not hide it.
        update!(site {
            environment: "DB_CHARSET=SQL_ASCII\n"
        })
        .await?;
        let mut server = site.server().first_or_fail().await?;
        update!(server {
            ssh_user: sokmo_engine::agent::USER,
            agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: agent,
        })
        .await?;
        let name = site.database_name();
        create!(SiteDatabase {
            site: &site,
            name: &name,
            username: &name
        })
        .await?;
        let url = format!("/sites/{}", site.public_id);
        let report = json!({"version": 18, "bytes": 1, "connections": 1, "tables": 0, "largest": [], "encoding": says});
        runner
            .forget_answers()
            .on_key("site.database.status", FakeResponse::ok().stdout(report.to_string()));
        let page = app.get(&url).acting_as(&user).await;
        let page = page.assert_inertia().reload_only(&["database"]).await;
        if shown {
            page.equals("database.facts.encoding", says)
                .equals("database.new_in_utf8", agent == Some("0.17.0"));
        } else {
            page.equals("database.facts.version", 18)
                .missing("database.facts.encoding")
                .missing("database.new_in_utf8");
        }
    }
    Ok(())
}

#[laravel::test]
async fn after_a_restart_the_page_reads_the_workers_again(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let url = format!("/sites/{}", site.public_id);
    let worker = async || {
        let page = app.get(&url).acting_as(&owner).await.assert_inertia();
        page.reload_only(&["worker_states"]).await.page().props["worker_states"][0].clone()
    };
    let states = |worker: &str| FakeResponse::ok().stdout("active").stdout(worker).stdout("active");
    runner.on_key("site.status", states("failed"));
    assert_eq!(worker().await, json!("failed"));

    runner
        .forget_answers()
        .on_key("site.status", states("active"))
        .on_key("site.restart", FakeResponse::ok().stdout("active"));
    // Until then, the answer of a few seconds ago is enough.
    assert_eq!(worker().await, json!("failed"));
    app.post(format!("{url}/restart"))
        .acting_as(&owner)
        .json(json!({"daemon": "worker"}))
        .await
        .assert_redirect();
    assert_eq!(worker().await, json!("active"));
    Ok(())
}

#[laravel::test]
async fn a_poll_that_finishes_after_a_restart_does_not_supply_the_next_reading(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let url = format!("/sites/{}", site.public_id);
    let page = app.get(&url).acting_as(&owner).await.assert_inertia();
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.status");
    let states = |worker: &str| FakeResponse::ok().stdout("active").stdout(worker).stdout("active");
    remote.install(&app).on_key("site.status", states("failed"));
    let mut poll = Box::pin(page.reload_only(&["worker_states"]));
    tokio::select! {
        _ = &mut poll => panic!("the first poll did not pause"),
        () = pause.started.notified() => {}
    }
    let runner = support::FakeRemote::new().install(&app);
    runner
        .on_key("site.restart", FakeResponse::ok().stdout("active"))
        .on_key("site.status", states("active"));
    app.post(format!("{url}/restart"))
        .acting_as(&owner)
        .json(json!({"daemon": "worker"}))
        .await
        .assert_redirect();
    pause.resume.notify_one();
    poll.await.equals("worker_states.0", "failed");
    page.reload_only(&["worker_states"])
        .await
        .equals("worker_states.0", "active");
    Ok(())
}

#[laravel::test]
async fn a_viewer_loads_cached_site_facts_and_redacted_queue_details_on_demand(
    app: Application,
) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let name = site.database_name();
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    update!(site {
        environment: "QUEUE_CONNECTION=\"database\"\nDATABASE_URL=postgres://site:sensitive@localhost/site\n"
    })
    .await?;
    runner.on_key("site.database.status", FakeResponse::ok().stdout(json!({
        "bytes": 40960, "connections": 3, "tables": 1, "version": 18, "largest": [{"name":"public.jobs","bytes":4096}]
    }).to_string()));
    runner.on_key(
        "site.status",
        FakeResponse::ok().stdout("active").stdout("failed").stdout("active"),
    );
    let report = json!({
        "state":"ready",
        "queues":[{"queue":"default","pending":7,"reserved":2,"oldest_seconds":90,"failed":1}],
        "failed":[{"job_id":"42","name":"SendMail","queue":"default","failed_at":"2026-12-01T00:00:00Z",
            "error":format!("sensitive\n{}", "🐈".repeat(1500)), "payload":"secret payload"}]
    })
    .to_string();
    runner.on_key(
        "site.queue.status",
        FakeResponse::ok().stdout(&report[..40]).stdout(&report[40..]),
    );
    let url = format!("/sites/{}", site.public_id);
    let page = app.get(&url).acting_as(&user).await.assert_inertia();
    page.missing("database")
        .missing("queue_status")
        .equals("ssh_access.can_connect", false);
    assert!(runner.keys().is_empty());
    for _ in 0..2 {
        let data = page.reload_only(&["database", "queue_status", "worker_states"]).await;
        data.equals("database.role", &name)
            .equals("database.facts.connections", 3)
            .equals("database.facts.largest.0.name", "public.jobs")
            .equals("worker_states.0", "failed")
            .equals("queue_status.queues.0.pending", 7)
            .equals("queue_status.queues.0.reserved", 2)
            .equals("queue_status.failed.0.name", "SendMail")
            .missing("queue_status.failed.0.payload")
            .equals(
                "queue_status.failed.0.error",
                format!("[redacted]\n{}", "🐈".repeat((4096 - 11) / 4)),
            );
    }
    assert_eq!(runner.keys().len(), 3);
    app.get(&url)
        .acting_as(&user)
        .header("x-sokmo-refresh", "database")
        .await
        .assert_inertia()
        .reload_only(&["database"])
        .await
        .equals("database.facts.version", 18);
    assert_eq!(runner.keys().len(), 4);
    app.post(format!("{url}/queue"))
        .acting_as(&user)
        .json(json!({"action":"retry","job_id":"42"}))
        .await
        .assert_forbidden();
    assert_eq!(runner.keys().len(), 4);
    Ok(())
}

#[laravel::test]
async fn a_table_that_a_migration_holds_is_named(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let name = site.database_name();
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    update!(site {
        environment: "QUEUE_CONNECTION=database\n"
    })
    .await?;
    let held = "psql:<stdin>:3: ERROR:  canceling statement due to lock timeout";
    runner.on_key("site.database.status", FakeResponse::exit(3).stderr(held));
    runner.on_key("site.queue.status", FakeResponse::exit(3).stderr(held));
    let page = app
        .get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia();
    page.reload_only(&["database", "queue_status"])
        .await
        .equals("database", "locked")
        .equals("queue_status", "locked");
    // Every other reason stays unknown.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.database.status", FakeResponse::exit(2).stderr("no server"));
    runner.on_key("site.queue.status", FakeResponse::exit(2).stderr("no server"));
    page.reload_only(&["database", "queue_status"])
        .await
        .equals("database", json!(null))
        .equals("queue_status", json!(null));
    Ok(())
}

#[laravel::test]
async fn deployers_manage_failures_with_the_current_binary_and_a_diary_entry(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::member(TeamRole::Deployer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: support::own_environment(&site, "").await?
    })
    .await?;
    let url = format!("/sites/{}/queue", site.public_id);
    for id in ["all", "2;exit", "--hours=3"] {
        app.post(&url)
            .acting_as(&user)
            .json(json!({"action":"retry","job_id":id}))
            .await
            .assert_invalid(&["job_id"]);
    }
    let other = Site::factory().create().await?;
    app.post(format!("/sites/{}/queue", other.public_id))
        .acting_as(&user)
        .json(json!({"action":"flush"}))
        .await
        .assert_not_found();
    assert!(runner.keys().is_empty());
    for (action, id, key, args) in [
        ("retry", Some("12345"), "site.queue.retry", "queue:retry \"$id\""),
        ("forget", Some("12345"), "site.queue.forget", "queue:forget \"$id\""),
        ("retry_all", None, "site.queue.retry", "queue:retry all"),
        ("flush", None, "site.queue.flush", "queue:flush"),
    ] {
        app.post(&url)
            .acting_as(&user)
            .json(json!({"action":action,"job_id":id}))
            .await
            .assert_redirect();
        let command = runner.history().pop().unwrap();
        assert_eq!(command.key, key);
        assert!(command.script.contains(&site.base_dir()));
        assert!(command.script.contains("/current"));
        assert!(command.script.contains(args));
        assert_eq!(command.stdin, id.map(|id| format!("{id}\n").into_bytes()));
        app.assert_database_has(
            "audit_logs",
            json!({"team_id":team.id,"action":key,"target":site.domain,"result":"succeeded"}),
        )
        .await;
    }
    Ok(())
}

/// Laravel records the failed jobs of every worker in the database of the site, wherever the jobs wait.
#[laravel::test]
async fn failed_jobs_are_found_with_every_queue_connection(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let report = json!({"state":"ready","queues":[{"queue":"mail","pending":0,"reserved":0,"oldest_seconds":null,"failed":1}],
        "failed":[{"job_id":"42","name":"SendMail","connection":"sqs","queue":"mail",
            "failed_at":"2026-12-01T00:00:00Z","error":"No route"}]});
    let php = Runtime::Php;
    let rust = Runtime::Rust;
    for (runtime, environment, connection, driver) in [
        (rust, "QUEUE_CONNECTION=sqs", json!("sqs"), "sqs"),
        (php, "QUEUE_CONNECTION='redis'", json!("redis"), "redis"),
        (php, "APP_ENV=production", json!("database"), "database"),
        (php, "QUEUE_CONNECTION=orders", json!("orders"), "other"),
        (php, "QUEUE_CONNECTION=failover", json!("failover"), "failover"),
        (php, "QUEUE_CONNECTION=beanstalkd", json!("beanstalkd"), "beanstalkd"),
        (php, "QUEUE_CONNECTION=deferred", json!("deferred"), "deferred"),
        (php, "QUEUE_CONNECTION=background", json!("background"), "background"),
        (rust, "QUEUE_CONNECTION=discard", json!("discard"), "discard"),
        (rust, "QUEUE_CONNECTION=sync", json!("sync"), "sync"),
        // Only Laravel on PHP has such a connection. In another app it is one of its own.
        (rust, "QUEUE_CONNECTION=deferred", json!("deferred"), "other"),
        // Only the app can read this one.
        (php, "QUEUE_CONNECTION=\"${KIND}\"", json!(null), "other"),
        // Rust and Go take these for no value, and PHP has a connection that throws the jobs away.
        (rust, "QUEUE_CONNECTION=null", json!("database"), "database"),
        (
            Runtime::Go,
            "QUEUE_CONNECTION=\"(Empty)\"",
            json!("database"),
            "database",
        ),
        (rust, "QUEUE_CONNECTION=", json!("database"), "database"),
        (php, "QUEUE_CONNECTION=null", json!("null"), "discard"),
    ] {
        let site = queue_site(&team, runtime, environment).await?;
        runner
            .forget_answers()
            .on_key("site.queue.status", FakeResponse::ok().stdout(report.to_string()));
        let url = format!("/sites/{}", site.public_id);
        let page = app.get(&url).acting_as(&user).await.assert_inertia();
        page.equals("queue.connection", &connection)
            .equals("queue.driver", driver);
        // The second one comes from the cache.
        for _ in 0..2 {
            let status = page.reload_only(&["queue_status"]).await.page().props["queue_status"].clone();
            assert_eq!(status["connection"], connection, "{environment}");
            assert_eq!(status["driver"], driver, "{environment}");
            assert_eq!(status["failed_store"], "here", "{environment}");
            assert_eq!(status["failed"][0]["connection"], "sqs", "{environment}");
        }
        app.post(format!("{url}/queue"))
            .acting_as(&user)
            .json(json!({"action":"retry","job_id":"42"}))
            .await
            .assert_redirect();
        assert_eq!(
            runner.keys().last().map(String::as_str),
            Some("site.queue.retry"),
            "{environment}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn the_queue_page_checks_the_jobs_table_separately_from_failures(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let report = json!({"state":"ready","queues":[],"failed":[]});
    for (settings, counted, failures) in [
        ("", true, "here"),
        ("DB_QUEUE_TABLE=mails", false, "here"),
        ("DB_QUEUE_CONNECTION=another", false, "here"),
        ("DB_QUEUE_TABLE=${TABLE}", false, "here"),
        ("DATABASE_URL=postgres://a:b@db.example.com/shop", false, "elsewhere"),
        ("DB_QUEUE_FAILED_TABLE=errors", true, "elsewhere"),
    ] {
        let site = queue_site(&team, Runtime::Rust, settings).await?;
        runner
            .forget_answers()
            .on_key("site.queue.status", FakeResponse::ok().stdout(report.to_string()));
        let page = app
            .get(format!("/sites/{}", site.public_id))
            .acting_as(&user)
            .await
            .assert_inertia();
        page.reload_only(&["queue_status"])
            .await
            .equals("queue_status.counts_jobs", counted)
            .equals("queue_status.failed_store", failures);
    }
    Ok(())
}

#[laravel::test]
async fn the_page_gets_only_a_known_default_queue(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    for (setting, name) in [
        ("", json!("default")),
        ("DB_QUEUE=emails", json!("emails")),
        ("DB_QUEUE=${NAME}", json!(null)),
        ("DB_QUEUE=invalid/name", json!(null)),
    ] {
        let mut site = queue_site(&team, Runtime::Rust, setting).await?;
        update!(site {
            environment_config_keys: vec!["DB_QUEUE".to_owned()]
        })
        .await?;
        let url = format!("/sites/{}", site.public_id);
        app.get(&url)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("queue.default_queue", name);
        update!(site {
            environment_changes: vec!["DB_QUEUE".to_owned()]
        })
        .await?;
        app.get(&url)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("queue.default_queue", json!(null));
    }
    let site = queue_site(&team, Runtime::Rust, "DB_QUEUE=hiddenname").await?;
    let page = app
        .get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .await
        .assert_inertia();
    assert!(!page.page().props["queue"].to_string().contains("hiddenname"));
    Ok(())
}

/// A deployed site whose environment leads to the database that Sokmo made for it.
/// `{own}` in `more` is the address of that database.
async fn queue_site(team: &app::models::Team, runtime: Runtime, more: &str) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    let name = site.database_name();
    let own = support::own_environment(&site, "").await?;
    let own = own.lines().next().and_then(|line| line.strip_prefix("DATABASE_URL="));
    let more = more.replace("{own}", own.expect("the address stands first"));
    let environment = support::own_environment(&site, &more).await?;
    // The address of the test comes in place of the usual one: an app on Rust reads the first line.
    let environment = match environment.split_once('\n') {
        Some((_, rest)) if more.starts_with("DATABASE_URL=") => rest.to_owned(),
        _ => environment,
    };
    update!(site {
        runtime: runtime,
        php_version: (runtime == Runtime::Php).then(|| "8.4".to_owned()),
        environment: environment
    })
    .await?;
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    Ok(site)
}

/// `queue:flush` empties the place that the app uses. The page shows the table `failed_jobs` of the site's database,
/// so both have to be the same before anything is changed.
#[laravel::test]
async fn failures_change_only_when_the_app_keeps_them_in_the_table_that_the_page_shows(
    app: Application,
) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let report = json!({"state":"ready","queues":[],"failed":[{"job_id":"42","name":"SendMail","connection":"redis",
        "queue":"mail","failed_at":"2026-12-01T00:00:00Z","error":"No route"}]});
    let (php, rust, go) = (Runtime::Php, Runtime::Rust, Runtime::Go);
    for (runtime, environment, store) in [
        (rust, "DB_QUEUE_FAILED_TABLE=dead_jobs", "elsewhere"),
        (go, "DB_QUEUE_FAILED_TABLE=\"dead_jobs\"", "elsewhere"),
        (rust, "DB_QUEUE_FAILED_TABLE=failed_jobs", "here"),
        (rust, "DB_QUEUE_FAILED_TABLE=\"${TABLE}\"", "unknown"),
        (go, "DB_QUEUE_FAILED_CONNECTION=reports", "unknown"),
        (rust, "DB_QUEUE_FAILED_CONNECTION=", "here"),
        // Rust and Go take these words for no value.
        (rust, "DB_QUEUE_FAILED_CONNECTION=null", "here"),
        (go, "DB_QUEUE_FAILED_TABLE=(empty)", "here"),
        // Writes and reads can go to another database than the one in the address.
        (rust, "DB_WRITE_URL=postgres://a:b@db.example.com/shop", "unknown"),
        (go, "DB_READ_HOSTS=db.example.com", "unknown"),
        (rust, "DB_WRITE_URL=", "here"),
        (php, "DB_READ_HOST=db.example.com", "unknown"),
        // Go takes another connection of the app for it.
        (go, "DB_CONNECTION=reports", "unknown"),
        (rust, "DB_CONNECTION=postgres", "here"),
        // The drivers read these beside the address, and `failed_jobs` can be another table then.
        (rust, "PGOPTIONS=-c search_path=orders", "unknown"),
        (php, "PGHOSTADDR=203.0.113.9", "unknown"),
        (go, "PGSERVICE=orders", "unknown"),
        (php, "DB_SCHEMA=orders", "unknown"),
        (php, "DB_SCHEMA=public", "here"),
        (php, "DB_PREFIX=shop_", "unknown"),
        // An older Laravel on PHP reads this address and not DB_URL.
        (
            php,
            "DB_URL={own}\nDATABASE_URL=postgres://a:b@db.example.com/shop",
            "unknown",
        ),
        (rust, "DATABASE_URL={own}?options=-c%20search_path%3Dorders", "unknown"),
        (rust, "DATABASE_URL={own}?options[search_path]=orders", "unknown"),
        (go, "DATABASE_URL={own}?search_path=orders", "unknown"),
        (rust, "DATABASE_URL={own}?hostaddr=203.0.113.9", "unknown"),
        (php, "DB_URL={own}?search_path=orders", "unknown"),
        (php, "DB_URL={own}?prefix=shop_", "unknown"),
        (rust, "DATABASE_URL={own}?sslmode=require&application_name=shop", "here"),
        (
            go,
            "DATABASE_URL={own}?sslmode=disable&connect_timeout=5&pool_max_conns=4",
            "here",
        ),
        (php, "DB_URL={own}?sslmode=prefer&charset=utf8", "here"),
        (php, "QUEUE_FAILED_DRIVER=database-uuids", "here"),
        (php, "QUEUE_FAILED_DRIVER=database", "here"),
        (php, "QUEUE_FAILED_DRIVER=dynamodb", "elsewhere"),
        (php, "QUEUE_FAILED_DRIVER=file", "elsewhere"),
        (php, "QUEUE_FAILED_DRIVER=null", "elsewhere"),
        (php, "QUEUE_FAILED_DRIVER=database-archive", "unknown"),
        (php, "FAILURES=dynamodb\nQUEUE_FAILED_DRIVER=\"${FAILURES}\"", "unknown"),
        // An app can read this in its own config/queue.php.
        (php, "DB_QUEUE_FAILED_TABLE=dead_jobs", "elsewhere"),
        // Rust and Go have no such setting.
        (rust, "QUEUE_FAILED_DRIVER=dynamodb", "here"),
        // The app works in another database than the one on the page.
        (rust, "DATABASE_URL=postgres://a:b@db.example.com/shop", "elsewhere"),
        (rust, "DATABASE_URL=\"${ADDRESS}\"", "unknown"),
        (php, "DB_URL=mysql://a:b@db.example.com/shop", "elsewhere"),
    ] {
        let site = queue_site(&team, runtime, environment).await?;
        runner
            .forget_answers()
            .on_key("site.queue.status", FakeResponse::ok().stdout(report.to_string()));
        let url = format!("/sites/{}", site.public_id);
        let page = app.get(&url).acting_as(&user).await.assert_inertia();
        let status = page.reload_only(&["queue_status"]).await.page().props["queue_status"].clone();
        assert_eq!(status["failed_store"], store, "{environment}");
        // What is there can still be read.
        assert_eq!(status["failed"][0]["job_id"], "42", "{environment}");
        for (action, job) in [
            ("flush", None),
            ("retry_all", None),
            ("retry", Some("42")),
            ("forget", Some("42")),
        ] {
            let before = runner.keys().len();
            let answer = app
                .post(format!("{url}/queue"))
                .acting_as(&user)
                .json(json!({"action":action,"job_id":job}))
                .await;
            if store == "here" {
                answer.assert_redirect();
                assert_eq!(runner.keys().len(), before + 1, "{environment} {action}");
            } else {
                let said = answer.assert_invalid(&["queue"]).json()["errors"]["queue"].to_string();
                assert!(said.contains("may keep its failed jobs elsewhere"), "{said}");
                assert_eq!(runner.keys().len(), before, "{environment} {action}");
            }
        }
    }
    Ok(())
}

/// Saved without a restart: the workers still read the old values.
#[laravel::test]
async fn a_setting_that_waits_for_a_restart_is_not_told_as_the_one_in_use(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    for (key, waits, store) in [
        ("QUEUE_CONNECTION", true, "here"),
        ("QUEUE_FAILED_DRIVER", false, "unknown"),
        ("DB_HOST", false, "unknown"),
        ("DB_WRITE_URL", false, "unknown"),
        ("DB_READ_HOSTS", false, "unknown"),
        ("PGOPTIONS", false, "unknown"),
        ("APP_NAME", false, "here"),
    ] {
        let mut site = queue_site(&team, Runtime::Php, "QUEUE_CONNECTION=sync").await?;
        update!(site {
            environment_changes: vec![key.to_owned()]
        })
        .await?;
        runner.forget_answers().on_key(
            "site.queue.status",
            FakeResponse::ok().stdout(json!({"state":"ready","queues":[],"failed":[]}).to_string()),
        );
        let page = app
            .get(format!("/sites/{}", site.public_id))
            .acting_as(&user)
            .await
            .assert_inertia();
        page.equals("queue.waits_for_restart", waits);
        page.reload_only(&["queue_status"])
            .await
            .equals("queue_status.waits_for_restart", waits)
            .equals("queue_status.failed_store", store);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Change {
    Move(u64),
    Table,
    Environment,
    Setup,
    Deploy,
}

impl Change {
    async fn make(self, site: u64) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(site).await?;
        match self {
            Self::Move(server_id) => {
                update!(site { server_id }).await?;
            }
            Self::Table => {
                let environment = support::own_environment(&site, "DB_QUEUE_FAILED_TABLE=dead_jobs").await?;
                update!(site {
                    environment: environment
                })
                .await?;
            }
            Self::Environment => {
                update!(site {
                    environment_pending_at: laravel::now()
                })
                .await?;
            }
            Self::Setup => {
                update!(site {
                    setup_status: app::models::SetupStatus::Running
                })
                .await?;
            }
            Self::Deploy => {
                update!(site {
                    status: app::models::SiteStatus::Deploying
                })
                .await?;
            }
        }
        Ok(())
    }
}

/// Another person changes the site while the command waits for the server.
struct SavesMeanwhile {
    remote: support::FakeRemote,
    site: u64,
    change: Change,
}

#[async_trait::async_trait]
impl app::services::remote::Remote for SavesMeanwhile {
    async fn scan_host_key(&self, _: &app::models::Server) -> Option<String> {
        None
    }

    async fn connect_with_timeout(
        &self,
        server: &app::models::Server,
        timeout: Option<std::time::Duration>,
    ) -> laravel::Result<app::services::remote::Connection> {
        self.change.make(self.site).await?;
        self.remote.connect_with_timeout(server, timeout).await
    }

    fn health(&self) -> std::sync::Arc<dyn sokmo_engine::HealthChecker> {
        self.remote.health()
    }

    async fn panel_online(&self) -> bool {
        true
    }

    async fn answers_outside(&self, address: std::net::IpAddr) -> Option<bool> {
        self.remote.answers_outside(address).await
    }

    async fn reaches(&self, address: std::net::SocketAddr) -> bool {
        self.remote.reaches(address).await
    }
}

#[laravel::test]
async fn a_setting_that_changes_while_the_server_is_called_stops_the_command(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    for (change, words) in [
        (Change::Table, "may keep its failed jobs elsewhere"),
        (Change::Environment, "in progress for this site"),
        (Change::Setup, "in progress for this site"),
        (Change::Deploy, "in progress for this site"),
    ] {
        let site = queue_site(&team, Runtime::Rust, "QUEUE_CONNECTION=redis").await?;
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        let remote = SavesMeanwhile {
            remote,
            site: site.id,
            change,
        };
        app.swap_as(std::sync::Arc::new(remote) as std::sync::Arc<dyn app::services::remote::Remote>);
        // The first one meets the change on its way. The second one finds it at once.
        for _ in 0..2 {
            let answer = app
                .post(format!("/sites/{}/queue", site.public_id))
                .acting_as(&user)
                .json(json!({"action":"flush"}))
                .await;
            let said = answer.assert_invalid(&["queue"]).json()["errors"]["queue"].to_string();
            assert!(said.contains(words), "{said}");
            assert!(runner.keys().is_empty(), "{words}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn without_a_database_program_there_is_nothing_to_look_into(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: "QUEUE_CONNECTION=redis\n",
        database: "none"
    })
    .await?;
    let url = format!("/sites/{}", site.public_id);
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["queue_status"])
        .await
        .equals("queue_status.state", "unsupported")
        .equals("queue_status.driver", "redis")
        .equals("queue_status.failed_store", "unknown");
    app.post(format!("{url}/queue"))
        .acting_as(&user)
        .json(json!({"action":"flush"}))
        .await
        .assert_invalid(&["queue"]);
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_queue_command_stops_when_the_site_moved_while_connecting(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = queue_site(&team, Runtime::Rust, "QUEUE_CONNECTION=redis").await?;
    let to = app::models::Server::factory().recycle(&team).create().await?;
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    let meanwhile = SavesMeanwhile {
        remote,
        site: site.id,
        change: Change::Move(to.id),
    };
    app.swap_as(std::sync::Arc::new(meanwhile) as std::sync::Arc<dyn app::services::remote::Remote>);
    app.post(format!("/sites/{}/queue", site.public_id))
        .acting_as(&user)
        .json(json!({"action":"flush"}))
        .await
        .assert_invalid(&["queue"]);
    assert_eq!(Site::find_or_fail(site.id).await?.server_id, to.id);
    assert!(runner.keys().is_empty());
    Ok(())
}
