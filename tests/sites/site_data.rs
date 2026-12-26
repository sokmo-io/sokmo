use crate::support;

use app::models::{Site, SiteDatabase, TeamRole};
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
    let (site, _) = support::site_with_releases(&team, 1).await?;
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

#[laravel::test]
async fn a_non_database_driver_skips_sql_and_refuses_mutations(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: "QUEUE_CONNECTION=redis\n"
    })
    .await?;
    let url = format!("/sites/{}", site.public_id);
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .reload_only(&["queue_status"])
        .await
        .equals("queue_status.state", "unsupported");
    app.post(format!("{url}/queue"))
        .acting_as(&user)
        .json(json!({"action":"flush"}))
        .await
        .assert_invalid(&["queue"]);
    assert!(runner.keys().is_empty());
    Ok(())
}
