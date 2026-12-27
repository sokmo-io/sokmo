//! The props the list and detail pages added for the UI: pulse strips, fleet counts, audit links
//! and explanations, and step timing. List pages must not run more queries as rows grow.

use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{
    AccessToken, ActorType, AuditLog, Deployment, DeploymentStatus, DeploymentStep, HealthCheck, Project, Server,
    ServerMetric, ServerStatus, SetupStatus, Site, SiteDatabase, SiteStatus, StepStatus, Team, TokenScope, User,
};
use app::notifications::SiteMonitor;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// Counts every query the app runs from now on.
fn query_counter() -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    count
}

fn prop(response: &TestResponse, path: &str) -> Value {
    response.assert_inertia().prop(path).cloned().unwrap_or(Value::Null)
}

/// `latest_of_many` can go through every triple of rows while PostgreSQL believes that a table is empty.
#[laravel::test]
async fn the_lists_find_the_last_check_of_each_site_by_the_index(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    let mut sites = add_sites(&team, &server, 2).await?;
    let (first, second) = (sites[0].id, sites[1].id);
    create!(SiteDatabase {
        site: &sites[0],
        name: "shop",
        username: "shop",
    })
    .await?;
    // The last check is the one with the latest time, not the one that was saved last.
    create!(HealthCheck {
        site_id: first,
        status_code: 200,
        response_ms: Some(900),
        checked_at: "2026-12-19T11:00:00Z".parse::<Timestamp>()?,
    })
    .await?;
    HealthCheck::query()
        .filter(HealthCheck::site_id.eq(second))
        .delete()
        .await?;
    Site::load_latest_check(&mut sites).await?;
    let times = sites
        .iter()
        .map(|site| site.latest_check.as_ref().and_then(|check| check.response_ms));
    assert_eq!(times.collect::<Vec<_>>(), [Some(101), None]);

    let old_way = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&old_way);
    db::listen(move |query| {
        if query.sql.contains("health_checks") && query.sql.contains("laravel_extreme") {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let databases = format!("/servers/{}/databases", server.public_id);
    // A list that reads every check would show the first one.
    let shown = json!(sites[0].public_id);
    for (path, list, id) in [
        ("/", "", ""),
        ("/sites", "sites", "id"),
        ("/servers", "sites", "id"),
        ("/search", "", ""),
        (databases.as_str(), "databases", "site_id"),
    ] {
        let response = app.get(path).acting_as(&user).await;
        response.assert_ok();
        if !list.is_empty() {
            let rows = prop(&response, list);
            let row = rows
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row[id] == shown));
            assert_eq!(row.map(|row| &row["response_ms"]), Some(&json!(101)), "{path}");
        }
    }
    assert_eq!(old_way.load(Ordering::SeqCst), 0);
    Ok(())
}

/// How many queries `GET path` runs for `user`.
async fn queries_for(app: &Application, user: &User, path: &str, counter: &AtomicUsize) -> usize {
    let before = counter.load(Ordering::SeqCst);
    app.get(path).acting_as(user).await.assert_ok();
    counter.load(Ordering::SeqCst) - before
}

/// Adds `count` sites on `server`, each with 26 health checks a minute apart, the newest a 500.
async fn add_sites(team: &Team, server: &Server, count: usize) -> laravel::Result<Vec<Site>> {
    let now: Timestamp = "2026-12-19T12:00:00Z".parse()?;
    let taken = Site::query().filter(Site::server_id.eq(server.id)).count().await?;
    let mut sites = Vec::new();

    for index in 0..count {
        let port = 9000 + i32::try_from(taken as usize + index).unwrap_or_default();
        let site = Site::factory()
            .recycle(team)
            .recycle(server)
            .create()
            .port(port)
            .await?;
        for minutes_ago in (1..=26_i64).rev() {
            create!(HealthCheck {
                site: &site,
                status_code: if minutes_ago == 1 { 500 } else { 200 },
                response_ms: Some(100 + minutes_ago as i32),
                checked_at: now.minus(minutes_ago.minutes()),
            })
            .await?;
        }
        sites.push(site);
    }

    Ok(sites)
}

#[laravel::test]
async fn the_sites_list_has_each_sites_last_24_checks_oldest_first(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    add_sites(&team, &server, 1).await?;

    app.get("/sites")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Index")
        .equals(
            "sites.0.pulse",
            json!({
                "at": "2026-12-19T11:59:00Z".parse::<Timestamp>()?.as_second() / 60,
                "ms": (101..=124).rev().collect::<Vec<_>>(),
                "codes": { "23": 500 },
            }),
        )
        .equals("sites.0.response_ms", 101);

    // A gap between checks and a check without an answer are said, too.
    let site = Site::query().first_or_fail().await?;
    create!(HealthCheck {
        site: &site,
        status_code: 502,
        response_ms: None,
        checked_at: "2026-12-19T12:04:00Z".parse::<Timestamp>()?,
    })
    .await?;
    let mut gaps = vec![1; 22];
    gaps.push(5);
    app.get("/sites")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("sites.0.pulse.ms.23", Value::Null)
        .equals("sites.0.pulse.codes", json!({ "22": 500, "23": 502 }))
        .equals("sites.0.pulse.gaps", gaps)
        .missing("sites.0.response_ms");

    Ok(())
}

/// A partial reload of `props`, as the page's poll sends it.
async fn poll(app: &Application, user: &User, path: &str, props: &str, since: &str) -> Value {
    let first = app.get(path).acting_as(user).await;
    let first = first.assert_inertia();
    let page = first.page();
    let response = app
        .get(path)
        .acting_as(user)
        .header("x-inertia", "true")
        .header("x-inertia-version", page.version.as_str())
        .header("x-inertia-partial-component", page.component.as_str())
        .header("x-inertia-partial-data", props)
        .header("x-sokmo-since", since)
        .await;
    response.assert_ok();
    response.json()
}

/// What the page needs to group the rows and to say what is wrong.
#[laravel::test]
async fn the_sites_list_says_what_is_wrong(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-19T12:00:00Z".parse::<Timestamp>()?);
    let since: Timestamp = "2026-12-19T11:20:00Z".parse()?;
    let (user, team) = support::owner().await?;
    let (_, other_team) = support::owner().await?;
    let shop = create!(Project {
        team: &team,
        name: "Shop"
    })
    .await?;
    let server = Server::factory().recycle(&team).create().name("web-1").await?;
    let silent = async |team: &Team, name: &str, failures: i32| {
        Server::factory()
            .recycle(team)
            .create()
            .name(name)
            .metrics_failures(failures)
            .metrics_failed_at(since)
            .await
    };
    let unreachable = silent(&team, "web-2", 2).await?;
    silent(&team, "web-3", 1).await?;
    silent(&other_team, "web-4", 2).await?;
    let site = |domain: &'static str, port: i32| {
        Site::factory()
            .recycle(&team)
            .recycle(&server)
            .create()
            .domain(domain)
            .port(port)
    };
    let down = site("a.example.com", 9001)
        .status(SiteStatus::Down)
        .project_id(shop.id)
        .await?;
    let up = site("b.example.com", 9002).status(SiteStatus::Up).await?;
    site("c.example.com", 9003)
        .status(SiteStatus::Waiting)
        .setup_status(SetupStatus::Failed)
        .await?;
    for site in [&down, &up] {
        create!(SiteMonitor {
            site_id: site.id,
            down_since: Some(since),
        })
        .await?;
    }

    let servers = json!([{ "id": unreachable.public_id, "name": "web-2", "since": "2026-12-19T11:20:00Z" }]);
    app.get("/sites")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("sites", 3)
        .equals("sites.0.project_id", shop.public_id)
        .equals("sites.0.down_since", "2026-12-19T11:20:00Z")
        .equals("sites.0.setup_failed", false)
        // An outage that ended is not one.
        .missing("sites.1.down_since")
        .equals("sites.2.setup_failed", true)
        .equals("unreachable_servers", servers.clone());

    // The page's poll asks for the servers too, because sites do not change when a server goes silent.
    let page = poll(
        &app,
        &user,
        "/sites",
        "sites,unreachable_servers",
        "2026-12-19T12:00:00Z",
    )
    .await;
    assert_eq!(page["props"]["unreachable_servers"], servers);

    Ok(())
}

#[laravel::test]
async fn a_poll_gets_the_sites_that_changed(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-19T12:00:00Z".parse::<Timestamp>()?);
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut sites = add_sites(&team, &server, 5).await?;
    let (deploying, releases) = support::site_with_releases(&team, 1).await?;
    app.travel_to("2026-12-19T12:10:00Z".parse::<Timestamp>()?);
    let since = "2026-12-19T12:09:00Z";

    for path in ["/sites", "/servers"] {
        let page = poll(&app, &user, path, "sites,sites_total,read_at", since).await;
        assert_eq!(page["props"]["sites"], json!([]), "{path}");
        assert_eq!(page["props"]["sites_total"], 6, "{path}");
        assert_eq!(page["props"]["read_at"], "2026-12-19T12:10:00Z", "{path}");
        assert_eq!(page["mergeProps"], json!(["sites"]), "{path}");
        assert_eq!(page["matchPropsOn"], json!(["sites.id"]), "{path}");
        assert!(page["props"].get("fleet").is_none(), "{path}");
    }

    update!(&mut sites[0] { status: SiteStatus::Down }).await?;
    create!(HealthCheck {
        site: &sites[1],
        status_code: 200,
        response_ms: Some(90),
        checked_at: laravel::now().timestamp(),
    })
    .await?;
    Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &deploying)
        .for_(Deployment::release, &releases[0])
        .create()
        .await?;
    let mut changed: Vec<String> = [&sites[0], &sites[1], &deploying]
        .iter()
        .map(|site| site.public_id.to_string())
        .collect();
    changed.sort();
    for path in ["/sites", "/servers"] {
        let page = poll(&app, &user, path, "sites", since).await;
        let mut sent: Vec<String> = page["props"]["sites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|site| site["id"].as_str().unwrap().to_owned())
            .collect();
        sent.sort();
        assert_eq!(sent, changed, "{path}");
    }

    // Changed rows cannot say that a site is gone, but the total does. Then the page asks for all.
    sites.remove(4).delete().await?;
    let page = poll(&app, &user, "/sites", "sites,sites_total", since).await;
    assert_eq!(page["props"]["sites_total"], 5);
    let page = poll(&app, &user, "/sites", "sites,sites_total", "").await;
    assert_eq!(page["props"]["sites"].as_array().unwrap().len(), 5);
    assert!(page.get("mergeProps").is_none_or(|props| *props == json!([])));

    Ok(())
}

#[laravel::test]
async fn the_lists_run_as_many_queries_for_30_sites_as_for_3(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let sites = add_sites(&team, &server, 3).await?;
    for site in &sites {
        create!(AuditLog {
            team_id: team.id,
            actor_type: ActorType::User,
            actor_name: "Asyraf",
            action: "site.create",
            target: &site.domain,
            result: "succeeded",
        })
        .await?;
    }
    let counter = query_counter();

    // The first visit also notes when they were last active.
    app.get("/sites").acting_as(&user).await.assert_ok();
    let few = [
        queries_for(&app, &user, "/sites", &counter).await,
        queries_for(&app, &user, "/", &counter).await,
        queries_for(&app, &user, "/servers", &counter).await,
        queries_for(&app, &user, "/audit", &counter).await,
        queries_for(&app, &user, "/search", &counter).await,
        queries_for(&app, &user, "/deployments", &counter).await,
    ];

    let more = add_sites(&team, &server, 27).await?;
    for site in &more {
        create!(AuditLog {
            team_id: team.id,
            actor_type: ActorType::User,
            actor_name: "Asyraf",
            action: "site.create",
            target: &site.domain,
            result: "succeeded",
        })
        .await?;
    }

    let many = [
        queries_for(&app, &user, "/sites", &counter).await,
        queries_for(&app, &user, "/", &counter).await,
        queries_for(&app, &user, "/servers", &counter).await,
        queries_for(&app, &user, "/audit", &counter).await,
        queries_for(&app, &user, "/search", &counter).await,
        queries_for(&app, &user, "/deployments", &counter).await,
    ];

    assert!(few.iter().all(|count| *count > 0), "{few:?}");
    assert_eq!(
        few, many,
        "queries for /sites, /, /servers, /audit, /search and /deployments with 3 sites, then 30"
    );

    Ok(())
}

#[laravel::test]
async fn the_counts_agree_with_the_fleets_overall_state(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    Server::factory().recycle(&team).provisioning(2).create().await?;
    let site = |status: SiteStatus, port: i32| {
        Site::factory()
            .recycle(&team)
            .recycle(&server)
            .create()
            .status(status)
            .port(port)
    };
    site(SiteStatus::Up, 9001).await?;
    let down = site(SiteStatus::Down, 9002).await?;
    site(SiteStatus::Waiting, 9003).await?;
    // Queued but not started: the site still says up, and counts as deploying.
    let (queued, releases) = support::site_with_releases(&team, 1).await?;
    let deployment = Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &queued)
        .for_(Deployment::release, &releases[0])
        .create()
        .await?;
    // Another team's trouble does not count.
    Site::factory().create().status(SiteStatus::Down).await?;

    let counts = json!({
        "sites_up": 1,
        "sites_down": 1,
        "sites_deploying": 1,
        "sites_waiting": 1,
        "sites_unchecked": 0,
        "servers_total": 3,
        "servers_waiting": 0,
        "servers_failed": 0,
        "servers_provisioning": 1,
        "servers_unreachable": 0,
    });
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("fleet.overall", "failing")
        .equals("fleet.counts", counts)
        .equals(
            "summary.sites",
            json!({ "down": 1, "slow": 0, "deploying": 1, "unchecked": 0, "waiting": 1, "up": 1 }),
        )
        .etc();

    let mut down = down;
    update!(down { status: SiteStatus::Up }).await?;
    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("fleet.overall", "deploying")
        .equals("summary.sites.down", 0)
        .equals("summary.sites.deploying", 1)
        .etc();

    let mut deployment = deployment;
    update!(deployment {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let mut server = server;
    update!(server {
        status: ServerStatus::Failed
    })
    .await?;
    let mut lost = Server::find_or_fail(queued.server_id).await?;
    update!(lost {
        metrics_failed_at: laravel::now().timestamp(),
        metrics_failures: 2,
    })
    .await?;
    app.get("/sites")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("fleet.overall", "failing")
        .equals(
            "fleet.counts",
            json!({
                "sites_up": 3,
                "sites_down": 0,
                "sites_deploying": 0,
                "sites_waiting": 1,
                "sites_unchecked": 0,
                "servers_total": 3,
                "servers_waiting": 0,
                "servers_failed": 1,
                "servers_provisioning": 1,
                "servers_unreachable": 1,
            }),
        )
        .etc();

    Ok(())
}

#[laravel::test]
async fn audit_rows_link_to_targets_that_still_exist_in_the_team(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let deployment = Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &site)
        .for_(Deployment::release, &releases[0])
        .create()
        .await?;
    let token = AccessToken::issue(&user, "claude", TokenScope::Read).await?;
    let elsewhere = Server::factory().create().await?;

    let log = |action: &'static str, target: String, meta: Option<Value>| {
        create!(AuditLog {
            team_id: team.id,
            actor_type: ActorType::User,
            actor_name: "Asyraf",
            action,
            target,
            result: "succeeded",
            meta,
        })
    };
    log(
        "deploy",
        site.domain.clone(),
        Some(json!({ "sha": "abc1234", "deployment_id": deployment.id })),
    )
    .await?;
    log("environment.update", site.domain.clone(), None).await?;
    log("server.create", server.name.clone(), None).await?;
    log("token.create", token.token.name.clone(), None).await?;
    // A server of another team with that name is not this entry's target.
    log("server.create", elsewhere.name.clone(), None).await?;
    log("site.create", "gone.example.com".to_owned(), None).await?;
    log("two_factor.enable", user.email.clone(), None).await?;

    let response = app.get("/audit").acting_as(&user).await;
    response.assert_ok();
    let entries = prop(&response, "entries");
    let link = |index: usize| {
        let entry = &entries[index];
        (
            entry["target_type"].clone(),
            entry["target_id"].clone(),
            entry["target_url"].clone(),
        )
    };

    // Newest first.
    assert_eq!(link(0), (json!("user"), Value::Null, Value::Null));
    assert_eq!(link(1), (json!("site"), Value::Null, Value::Null));
    assert_eq!(link(2), (json!("server"), Value::Null, Value::Null));
    assert_eq!(
        link(3),
        (json!("token"), json!(token.token.public_id), json!("/agents"))
    );
    assert_eq!(
        link(4),
        (
            json!("server"),
            json!(server.public_id),
            json!(format!("/servers/{}", server.public_id))
        )
    );
    assert_eq!(
        link(5),
        (
            json!("site"),
            json!(site.public_id),
            json!(format!("/sites/{}/environment", site.public_id))
        )
    );
    assert_eq!(
        link(6),
        (
            json!("deployment"),
            json!(deployment.public_id),
            json!(format!("/deployments/{}", deployment.public_id))
        )
    );

    // The overview's diary links the same way.
    app.get("/")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("diary.4.target_url", format!("/servers/{}", server.public_id))
        .equals("diary.0.target_type", "user")
        .etc();

    // Once the deployment is gone, its row has no id: only rows that exist have a public id, and
    // the row id stays inside the panel. The row still leads to the site that it names.
    db::query!("DELETE FROM deployments WHERE id = {deployment.id}")
        .delete()
        .await?;
    let response = app.get("/audit").acting_as(&user).await;
    let entry = &prop(&response, "entries")[6];
    assert_eq!(entry["target_id"], Value::Null);
    assert_eq!(entry["target_url"], json!(format!("/sites/{}", site.public_id)));

    // The diary keeps the domain. People also search for the name.
    let mut site = site;
    update!(site { name: "Corner shop" }).await?;
    app.get("/audit?q=corner")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("entries", 2);

    Ok(())
}

#[laravel::test]
async fn a_denied_mcp_call_explains_itself_on_the_audit_page(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "deploy_site", "arguments": { "site_id": site.id } },
    });
    app.post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(body.to_string())
        .await;

    let response = app.get("/audit").acting_as(&user).await;
    response.assert_ok();
    let entry = prop(&response, "entries")[0].clone();

    assert_eq!(entry["action"], "deploy_site");
    assert_eq!(entry["result"], "denied");
    assert_eq!(entry["target_type"], "site");
    assert_eq!(entry["target_id"], json!(site.public_id));
    assert_eq!(entry["target_url"], json!(format!("/sites/{}", site.public_id)));
    let meta = entry["meta"].as_object().cloned().unwrap_or_default();
    assert_eq!(meta.get("token_name"), Some(&json!("claude-read")), "{entry}");
    assert_eq!(meta.get("required_scope"), Some(&json!("deploy")), "{entry}");
    assert_eq!(meta.get("held_scope"), Some(&json!("read")), "{entry}");
    assert!(
        meta.get("ip").and_then(Value::as_str).is_some_and(|ip| !ip.is_empty()),
        "{entry}"
    );
    // Only names, scopes, the IP and reasons: never the token itself.
    let keys: Vec<&str> = meta.keys().map(String::as_str).collect();
    assert!(
        keys.iter().all(|key| [
            "token_name",
            "required_scope",
            "held_scope",
            "ip",
            "step",
            "reason",
            "words"
        ]
        .contains(key)),
        "{keys:?}"
    );
    assert!(!entry.to_string().contains(&token.plain_text));

    Ok(())
}

/// Adds a finished deployment of `site` with one step per `(key, status, duration_ms)`.
async fn past_deploy(site: &Site, steps: &[(&str, StepStatus, i32)]) -> laravel::Result<Deployment> {
    let deployment = Deployment::factory()
        .for_(Deployment::team, &Team::find_or_fail(site.team_id).await?)
        .for_(Deployment::site, site)
        .create()
        .status(DeploymentStatus::Succeeded)
        .await?;
    for (index, (key, status, duration_ms)) in steps.iter().enumerate() {
        create!(deployment.steps() {
            position: index as i16 + 1,
            key: *key,
            label: *key,
            command: format!("run {key}"),
            status: *status,
            output: "",
            duration_ms: Some(*duration_ms),
        })
        .await?;
    }
    Ok(deployment)
}

#[laravel::test]
async fn deploy_steps_have_times_and_a_typical_duration(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (other_site, _) = support::site_with_releases(&team, 1).await?;

    for duration in [100, 400, 200, 300] {
        past_deploy(
            &site,
            &[("build", StepStatus::Ok, duration), ("migrate", StepStatus::Ok, 50)],
        )
        .await?;
    }
    // Failed runs and other sites' runs are not typical.
    past_deploy(&site, &[("build", StepStatus::Failed, 9000)]).await?;
    past_deploy(&other_site, &[("build", StepStatus::Ok, 9000)]).await?;
    // `migrate` ran only twice more: below three runs there is no typical time...
    let mut few = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .order_by(Deployment::id)
        .get()
        .await?;
    for deployment in few.drain(..2) {
        DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.eq(deployment.id) & DeploymentStep::key.eq("migrate"))
            .delete()
            .await?;
    }

    let started: Timestamp = "2026-12-19T12:00:00Z".parse()?;
    let current = Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &site)
        .create()
        .status(DeploymentStatus::Running)
        .started_at(started)
        .await?;
    let step = |position: i16, key: &'static str, status: StepStatus, output: &'static str, ms: Option<i32>| {
        create!(current.steps() {
            position,
            key,
            label: key,
            command: format!("run {key}"),
            status,
            output,
            duration_ms: ms,
        })
    };
    step(1, "build", StepStatus::Ok, "compiling\nwarning: unused\n", Some(1500)).await?;
    let migrate = step(2, "migrate", StepStatus::Running, "", None).await?;
    step(3, "health_check", StepStatus::Pending, "", None).await?;
    // The running step has its recorded start.
    let migrate_started: Timestamp = "2026-12-19T12:00:02Z".parse()?;
    let mut migrate = migrate;
    update!(migrate {
        started_at: Some(migrate_started)
    })
    .await?;

    let response = app
        .get(format!("/deployments/{}", current.public_id))
        .acting_as(&user)
        .await;
    response.assert_ok();
    let steps = &prop(&response, "steps");

    assert!(
        steps
            .as_array()
            .unwrap()
            .iter()
            .all(|step| step.get("output").is_none())
    );
    assert_eq!(steps[0]["key"], "build");
    assert_eq!(steps[0]["started_at"], "2026-12-19T12:00:00Z");
    assert_eq!(steps[0]["finished_at"], "2026-12-19T12:00:01.5Z");
    assert_eq!(steps[0]["duration_ms"], 1500);
    assert_eq!(steps[0]["typical_duration_ms"], 250);

    assert_eq!(steps[1]["started_at"], "2026-12-19T12:00:02Z");
    assert_eq!(steps[1]["finished_at"], Value::Null);
    assert_eq!(steps[1]["duration_ms"], Value::Null);
    assert_eq!(steps[1]["typical_duration_ms"], Value::Null, "two runs are too few");

    assert_eq!(steps[2]["started_at"], Value::Null);
    assert_eq!(steps[2]["finished_at"], Value::Null);
    assert_eq!(steps[2]["typical_duration_ms"], Value::Null);

    let log = prop(&response, "log").as_array().cloned().unwrap_or_default();
    assert!(log.iter().all(|line| line.get("level").is_none()));
    let lines: Vec<(i64, &str, &str, &str)> = log
        .iter()
        .map(|line| {
            (
                line["n"].as_i64().unwrap_or_default(),
                line["step_key"].as_str().unwrap_or_default(),
                line["kind"].as_str().unwrap_or_default(),
                line["msg"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (1, "build", "info", "$ run build"),
            (2, "build", "info", "compiling"),
            (3, "build", "info", "warning: unused"),
            (4, "build", "ok", "build done in 1.5s"),
            (5, "migrate", "info", "$ run migrate"),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn only_a_deploy_that_went_wrong_has_warnings_for_its_skipped_steps(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    for (status, cause, health, kinds) in [
        (DeploymentStatus::Succeeded, None, StepStatus::Ok, ["warn", "info"]),
        (DeploymentStatus::Running, None, StepStatus::Ok, ["warn", "info"]),
        (DeploymentStatus::Running, None, StepStatus::Failed, ["warn", "warn"]),
        (
            DeploymentStatus::Succeeded,
            Some("domain"),
            StepStatus::Ok,
            ["warn", "warn"],
        ),
        (DeploymentStatus::Failed, None, StepStatus::Ok, ["warn", "warn"]),
    ] {
        let mut deployment = Deployment::factory()
            .recycle(&team)
            .for_(Deployment::site, &site)
            .create()
            .status(status)
            .started_at(laravel::now())
            .await?;
        update!(deployment {
            cause: cause.map(str::to_owned)
        })
        .await?;
        for (position, key, step) in [
            (1, "try", StepStatus::Skipped),
            (2, "health_check", health),
            (3, "rollback", StepStatus::Skipped),
        ] {
            create!(deployment.steps() { position, key, label: key, command: "", status: step, output: "" }).await?;
        }
        let page = app
            .get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&user)
            .await;
        let log = prop(&page, "log").as_array().cloned().unwrap_or_default();
        let found: Vec<_> = log
            .iter()
            .filter(|line| line["msg"].as_str().is_some_and(|msg| msg.ends_with(": skipped")))
            .map(|line| line["kind"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(found, kinds, "{status:?} {cause:?} {health:?}");
    }
    Ok(())
}

#[laravel::test]
async fn diary_pages_search_and_activity_include_entries_beyond_the_latest_two_hundred(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-12-21T12:00:00Z".parse::<Timestamp>()?);
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    AuditLog::user(&other, "site.deploy", "old.example", "denied", None).await?;
    let old = AuditLog::user(&owner, "site.deploy", "old.example", "denied", None).await?;
    let team_id = i64::try_from(team.id)?;
    let now = laravel::now().timestamp();
    db::query!(
        "INSERT INTO audit_logs (team_id, actor_type, actor_name, action, target, result, created_at, updated_at)
         SELECT {team_id}, 'agent', 'Builder', 'site.deploy', 'shop.example', 'failed', {now}, {now}
         FROM generate_series(1, 201)"
    )
    .statement()
    .await?;

    let response = app
        .get("/audit?actor=agent&result=failed&q=SHOP")
        .acting_as(&owner)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.component("Audit/Index")
        .has_count("entries", 50)
        .has_count("activity", 14)
        .equals("activity.13.total", 202)
        .equals("activity.13.bad", 202)
        .equals("activity.12.total", 0);
    page.reload_only(&["entries", "next_page"])
        .await
        .has_count("entries", 50)
        .missing("activity");
    let next = prop(&response, "next_page");
    let url = next.as_str().unwrap();
    assert!(url.contains("actor=agent") && url.contains("result=failed") && url.contains("q=SHOP"));
    let second = app.get(url).acting_as(&owner).await;
    second
        .assert_ok()
        .assert_inertia()
        .component("Audit/Index")
        .has_count("entries", 50);
    assert!(prop(&second, "entries.0.id").as_u64().unwrap() < prop(&response, "entries.49.id").as_u64().unwrap());

    app.get("/audit?actor=user&result=denied&q=OLD%20deploy")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Audit/Index")
        .has_count("entries", 1)
        .equals("entries.0.id", old.id)
        .equals("next_page", Value::Null)
        .equals("activity.13.total", 202);
    Ok(())
}

#[laravel::test]
async fn the_create_page_shows_the_room_on_each_server(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    // The newest reading of each: fresh with a fuller /home, an hour old, none, and no longer reachable.
    let mut servers = Vec::new();
    for name in ["a-fresh", "b-old", "c-none", "d-lost"] {
        servers.push(Server::factory().recycle(&team).create().name(name).await?);
    }
    let reading = async |server: &Server, minutes: i64, free: i64| {
        create!(ServerMetric {
            server_id: server.id,
            captured_at: laravel::now().minus(minutes.minutes()),
            mem_available_bytes: Some(free),
            mem_used_percent: Some(40i16),
            root_free_bytes: Some(90i64),
            root_used_percent: Some(20i16),
            home_free_bytes: Some(30i64),
            home_used_percent: Some(70i16),
        })
        .await
    };
    reading(&servers[0], 60, 1).await?;
    reading(&servers[0], 5, 2).await?;
    reading(&servers[1], 60, 3).await?;
    reading(&servers[3], 5, 4).await?;
    let lost = &mut servers[3];
    update!(lost {
        metrics_failures: 2,
        metrics_failed_at: Some(laravel::now().timestamp()),
    })
    .await?;
    add_sites(&team, &servers[0], 3).await?;

    let page = app.get("/sites/create").acting_as(&user).await;
    page.assert_ok();
    assert_eq!(prop(&page, "servers.0.sites"), 3);
    assert_eq!(
        prop(&page, "servers.0.room"),
        serde_json::json!({
            "memory": {"free_bytes": 2, "used_percent": 40},
            "disk": {"free_bytes": 30, "used_percent": 70},
        })
    );
    for (index, read, unreachable) in [(1, true, false), (2, false, false), (3, true, true)] {
        assert!(prop(&page, &format!("servers.{index}.room")).is_null(), "{index}");
        assert_eq!(
            prop(&page, &format!("servers.{index}.read_at")).is_string(),
            read,
            "{index}"
        );
        assert_eq!(
            prop(&page, &format!("servers.{index}.unreachable")),
            unreachable,
            "{index}"
        );
    }

    let counter = query_counter();
    let few = queries_for(&app, &user, "/sites/create", &counter).await;
    for _ in 0..8 {
        let server = Server::factory().recycle(&team).create().await?;
        reading(&server, 5, 2).await?;
    }
    assert!(few > 0);
    assert_eq!(queries_for(&app, &user, "/sites/create", &counter).await, few);

    Ok(())
}

/// The page says what the entry says, not only its badge.
#[laravel::test]
async fn a_deploy_in_the_diary_reads_as_it_ended(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let words = [
        ("deploy_site", "succeeded", "started a deploy of shop.example.com."),
        ("rollback_site", "succeeded", "asked to roll shop.example.com back."),
        ("deploy", "queued", "started a deploy of abc1234 to shop.example.com."),
        ("deploy", "succeeded", "deployed abc1234 to shop.example.com."),
        ("deploy", "failed", "couldn't deploy abc1234 to shop.example.com."),
        (
            "deploy",
            "rolled_back",
            "couldn't start abc1234 on shop.example.com and rolled it back.",
        ),
        ("rollback", "queued", "asked to roll shop.example.com back to abc1234."),
        ("rollback", "succeeded", "rolled shop.example.com back to abc1234."),
        ("rollback", "failed", "couldn't roll shop.example.com back to abc1234."),
        (
            "deploy",
            "rolled_back health_check",
            "saw abc1234 fail its health check on shop.example.com and rolled it back.",
        ),
        (
            "rollback",
            "failed health_check",
            "rolled shop.example.com back to abc1234, but it did not pass its health check.",
        ),
    ];
    for (action, result, _) in words {
        let (result, step) = result.split_once(' ').unwrap_or((result, ""));
        create!(AuditLog {
            team_id: team.id,
            actor_type: ActorType::User,
            actor_name: &user.name,
            action,
            target: "shop.example.com",
            result,
            meta: Some(json!({ "sha": "abc1234", "step": step })),
        })
        .await?;
    }
    let response = app.get("/audit").acting_as(&user).await;
    let entries = prop(&response, "entries");
    for (index, (.., text)) in words.iter().rev().enumerate() {
        assert_eq!(entries[index]["meta"]["words"], json!(text));
    }
    Ok(())
}
