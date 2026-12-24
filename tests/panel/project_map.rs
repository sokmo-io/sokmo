//! The picture on a project's page: which servers belong together, and when the line between them says that
//! it works.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support;

use app::models::{
    DatabaseMonitor, Project, Server, ServerDatabase, ServerDatabaseReport, ServerMetric, ServerRole, ServerStatus,
    SetupStatus, Site, SiteDatabase, SiteStatus, Team, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::Value;

const GIB: i64 = 1024 * 1024 * 1024;

struct Shop {
    app: Application,
    owner: User,
    team: Team,
    project: Project,
}

impl Shop {
    async fn new(app: Application) -> laravel::Result<Self> {
        let (owner, team) = support::owner().await?;
        let project = create!(Project {
            team: &team,
            name: "Shop"
        })
        .await?;
        Ok(Self {
            app,
            owner,
            team,
            project,
        })
    }

    async fn server(&self, name: &str, role: ServerRole) -> laravel::Result<Server> {
        Server::factory()
            .recycle(&self.team)
            .create()
            .name(name)
            .role(role)
            .status(ServerStatus::Ready)
            .project_id(self.project.id)
            .await
    }

    /// A site whose database is on `keeper`, or on its own server when that is the same one.
    async fn site(&self, name: &str, on: &Server, keeper: &Server, bytes: Option<i64>) -> laravel::Result<Site> {
        let remote = on.id != keeper.id;
        let mut site = Site::factory()
            .recycle(&self.team)
            .for_(Site::server, on)
            .create()
            .name(name)
            .domain(format!("{name}.example.com"))
            .status(SiteStatus::Up)
            .setup_status(SetupStatus::Ok)
            .project_id(self.project.id)
            .await?;
        if remote {
            update!(site {
                database: "server",
                database_server_id: Some(keeper.id),
                database_network: Some("private"),
            })
            .await?;
        }
        create!(SiteDatabase {
            site: &site,
            name,
            username: name,
            bytes,
            measured_at: bytes.map(|_| laravel::now().timestamp()),
        })
        .await?;
        Ok(site)
    }

    async fn page(&self) -> Value {
        let response = self
            .app
            .get(format!("/projects/{}", self.project.public_id))
            .acting_as(&self.owner)
            .await;
        response.assert_ok();
        let inertia = response.assert_inertia();
        serde_json::to_value(&inertia.page().props).unwrap()
    }

    /// The states of the lines, with the names of their two ends.
    async fn links(&self) -> Vec<(String, String, String)> {
        let page = self.page().await;
        let name = |id: &Value| {
            let servers = page["servers"].as_array().unwrap();
            let server = servers.iter().find(|server| server["id"] == *id).unwrap();
            server["name"].as_str().unwrap().to_owned()
        };
        let links = page["links"].as_array().unwrap();
        links
            .iter()
            .map(|link| {
                (
                    name(&link["server_id"]),
                    name(&link["database_server_id"]),
                    link["state"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    async fn state(&self) -> String {
        self.links().await.remove(0).2
    }
}

async fn silence(server: &mut Server, failures: i32) -> laravel::Result<()> {
    update!(server {
        metrics_failures: failures,
        metrics_failed_at: laravel::now()
    })
    .await
}

#[laravel::test]
async fn an_app_server_stands_beside_the_server_of_its_databases(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let web = shop.server("app-1", ServerRole::App).await?;
    let db = shop.server("db-1", ServerRole::Database).await?;
    create!(ServerDatabase {
        server_id: db.id,
        kind: "mysql",
        version: "9.7",
        state: app::models::ProgramState::Ready,
        actor: "Alex",
    })
    .await?;
    create!(ServerMetric {
        server_id: db.id,
        captured_at: laravel::now(),
        mem_total_bytes: Some(8 * GIB),
        mem_used_bytes: Some(5 * GIB),
        root_total_bytes: Some(160 * GIB),
        root_used_bytes: Some(38 * GIB),
        root_used_percent: Some(23),
    })
    .await?;
    let mut store = shop.site("store", &web, &db, Some(1_200_000_000)).await?;
    update!(store { database_kind: "mysql" }).await?;
    shop.site("blog", &web, &db, None).await?;

    let page = shop.page().await;
    let (one, other) = (&page["servers"][0], &page["servers"][1]);
    assert_eq!((&one["name"], &one["sites"]), (&json!("app-1"), &json!(2)));
    // Nothing was measured, so nothing is said: never a zero.
    assert_eq!((&one["memory"], &one["storage"]), (&Value::Null, &Value::Null));
    assert_eq!(one["databases"], json!([]));
    assert_eq!(other["memory"], json!([5 * GIB, 8 * GIB]));
    assert_eq!(other["storage"], json!([38 * GIB, 160 * GIB]));
    assert_eq!(
        other["databases"],
        json!([
            { "kind": "postgresql", "version": "18", "count": 1, "bytes": null },
            { "kind": "mysql", "version": "9.7", "count": 1, "bytes": 1_200_000_000 },
        ])
    );
    let link = &page["links"][0];
    assert_eq!((&link["state"], &link["network"]), (&json!("works"), &json!("private")));
    assert_eq!((&link["sites"], &link["up"]), (&json!(2), &json!(2)));
    let sites = page["sites"].as_array().unwrap();
    assert_eq!(sites[0]["name"], "blog");
    assert_eq!(sites[0]["database"]["bytes"], Value::Null);
    assert_eq!(sites[1]["database"]["kind"], "mysql");
    assert_eq!(sites[1]["database"]["server_id"], db.public_id.to_string());
    Ok(())
}

#[laravel::test]
async fn one_server_that_does_both_has_no_line(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let web = shop.server("web-1", ServerRole::AppDatabase).await?;
    for name in ["shop", "admin"] {
        shop.site(name, &web, &web, Some(1_000)).await?;
    }
    let page = shop.page().await;
    assert_eq!(page["links"], json!([]));
    assert_eq!(page["servers"].as_array().unwrap().len(), 1);
    assert_eq!(page["sites"][0]["database"]["server_id"], web.public_id.to_string());
    assert_eq!(
        page["servers"][0]["databases"],
        json!([{ "kind": "postgresql", "version": "18", "count": 2, "bytes": 2_000 }])
    );
    Ok(())
}

#[laravel::test]
async fn the_line_works_only_as_long_as_the_facts_say_so(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let mut web = shop.server("app-1", ServerRole::App).await?;
    let mut db = shop.server("db-1", ServerRole::Database).await?;
    // Both servers are there, and nothing uses the second one yet.
    assert_eq!(shop.state().await, "waiting");

    let mut site = shop.site("store", &web, &db, None).await?;
    update!(site {
        database_network: None::<String>
    })
    .await?;
    assert_eq!(shop.state().await, "waiting");
    update!(site {
        database_network: Some("public")
    })
    .await?;
    assert_eq!(shop.state().await, "works");

    // One failed check is not a server that does not answer.
    silence(&mut db, 1).await?;
    assert_eq!(shop.state().await, "works");
    silence(&mut db, 2).await?;
    assert_eq!(shop.state().await, "broken");
    silence(&mut db, 0).await?;

    // A site that is down says nothing about the database.
    update!(site {
        status: SiteStatus::Down
    })
    .await?;
    let page = shop.page().await;
    assert_eq!(page["links"][0]["state"], "unknown");
    assert_eq!(page["site_problems_total"], 1);
    update!(site { status: SiteStatus::Up }).await?;
    silence(&mut web, 2).await?;
    assert_eq!(shop.state().await, "unknown");
    silence(&mut web, 0).await?;

    // The server answers, but its PostgreSQL does not run. That it says about MySQL does not matter here.
    let program = |kind: &str, running: bool| {
        json!({ "kind": kind, "version": "18.1", "running": running, "memory_bytes": null, "memory_limit_bytes": null,
            "connections": null, "max_connections": null })
    };
    let mut report = create!(ServerDatabaseReport {
        server_id: db.id,
        programs: laravel::db::Json(serde_json::from_value(json!([
            program("postgresql", true),
            program("mysql", false)
        ]))?),
        answered_at: laravel::now().timestamp(),
    })
    .await?;
    assert_eq!(shop.state().await, "works");
    update!(report {
        programs: laravel::db::Json(serde_json::from_value(json!([program("postgresql", false)]))?)
    })
    .await?;
    assert_eq!(shop.state().await, "broken");
    assert_eq!(shop.page().await["servers"][1]["stopped"], json!(["postgresql"]));
    // An old answer is no answer.
    shop.app.travel(31.minutes());
    assert_eq!(shop.state().await, "works");
    Ok(())
}

/// An agent that answers every minute knows better than the reading of five minutes ago.
#[laravel::test]
async fn a_database_that_is_asked_every_minute_breaks_the_line(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let web = shop.server("app-1", ServerRole::App).await?;
    let mut db = shop.server("db-1", ServerRole::Database).await?;
    shop.site("shop", &web, &db, None).await?;
    let now = laravel::now().timestamp();
    let stopped = json!([{ "kind": "postgresql", "version": "18.1", "running": false }]);
    create!(ServerDatabaseReport {
        server_id: db.id,
        programs: laravel::db::Json(serde_json::from_value(stopped)?),
        answered_at: now,
    })
    .await?;
    assert_eq!(shop.state().await, "broken");
    update!(db {
        ssh_user: "sokmo",
        agent_version: Some("0.15.0"),
    })
    .await?;
    assert_eq!(shop.state().await, "works");

    let mut monitor = create!(DatabaseMonitor {
        server_id: db.id,
        kind: "postgresql",
        consecutive_failures: 2,
        failing_since: now,
        checked_at: now,
    })
    .await?;
    assert_eq!(shop.state().await, "works");
    update!(monitor { down_since: now }).await?;
    assert_eq!(shop.state().await, "broken");
    let page = shop.page().await;
    assert_eq!(page["servers"][1]["stopped"], json!(["postgresql"]));
    assert_eq!(page["servers"][1]["stopped_for"], json!([1, 0]));
    assert_eq!(page["servers"][0].get("stopped_for"), None);
    Ok(())
}

#[laravel::test]
async fn sites_that_are_down_with_their_database_server_are_one_problem(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let web = shop.server("app-1", ServerRole::App).await?;
    let mut db = shop.server("db-1", ServerRole::Database).await?;
    for name in ["shop", "admin"] {
        let mut site = shop.site(name, &web, &db, None).await?;
        update!(site {
            status: SiteStatus::Down
        })
        .await?;
    }
    assert_eq!(shop.page().await["site_problems_total"], 2);
    silence(&mut db, 2).await?;
    let page = shop.page().await;
    assert_eq!(page["site_problems_total"], 0);
    let link = &page["links"][0];
    assert_eq!((&link["sites"], &link["down"]), (&json!(2), &json!(2)));
    Ok(())
}

#[laravel::test]
async fn the_database_server_of_most_sites_comes_first(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let web = shop.server("app-1", ServerRole::App).await?;
    let few = shop.server("db-1", ServerRole::Database).await?;
    let most = shop.server("db-2", ServerRole::Database).await?;
    shop.site("one", &web, &few, None).await?;
    shop.site("two", &web, &most, None).await?;
    shop.site("three", &web, &most, None).await?;
    // With two database servers nobody can tell where a new app server belongs.
    shop.server("app-2", ServerRole::App).await?;
    let works = |keeper: &str| ("app-1".to_owned(), keeper.to_owned(), "works".to_owned());
    assert_eq!(shop.links().await, [works("db-2"), works("db-1")]);
    Ok(())
}

#[laravel::test]
async fn many_servers_ask_as_many_questions_as_a_few(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app).await?;
    let db = shop.server("db-1", ServerRole::Database).await?;
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    laravel::db::listen(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let mut questions = Vec::new();
    for number in 1..=19 {
        let web = shop.server(&format!("app-{number:02}"), ServerRole::App).await?;
        for site in 0..3 {
            let bytes = Some(i64::from(number * 10 + site));
            shop.site(&format!("site-{number}-{site}"), &web, &db, bytes).await?;
        }
        if [1, 4, 19].contains(&number) {
            asked.store(0, Ordering::Relaxed);
            let page = shop.page().await;
            questions.push(asked.load(Ordering::Relaxed));
            // Up to three app servers have a row for each site. After that the biggest databases say enough.
            assert_eq!(page["sites"].is_null(), number > 3);
            if number == 19 {
                let largest = json!([
                    { "name": "site-19-2", "bytes": 192 },
                    { "name": "site-19-1", "bytes": 191 },
                    { "name": "site-19-0", "bytes": 190 },
                ]);
                assert_eq!(page["servers"][19]["largest"], largest);
                assert_eq!(page["servers"][19]["databases"][0]["count"], 57);
            }
        }
    }
    println!("questions for 2, 5 and 20 servers: {questions:?}");
    assert_eq!(questions[1], questions[2]);
    assert!(questions[0] <= questions[2] + 4, "{questions:?}");
    Ok(())
}
