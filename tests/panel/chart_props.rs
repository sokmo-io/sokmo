//! The props behind the charts: deploys per day on the overview, uptime per day and the latest
//! deploy's steps on the site page, MCP calls per day per token on the agents page, and each
//! server's provider. Each is team-scoped, fills quiet days, and runs the same queries for 3 rows
//! as for 30.

use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{
    AccessToken, ActorType, AuditLog, Deployment, DeploymentStatus, Provider, Release, Server, Site, StepStatus, Team,
    TokenScope, User,
};
use laravel::db;
use laravel::model::create;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const NOW: &str = "2026-12-20T15:00:00Z";

fn now() -> Timestamp {
    NOW.parse().unwrap_or_default()
}

/// `days` days before [`NOW`], at the same time of day.
fn days_ago(days: i64) -> Timestamp {
    now().minus(days.days())
}

fn prop(response: &TestResponse, path: &str) -> Value {
    response.assert_inertia().prop(path).cloned().unwrap_or(Value::Null)
}

/// Counts every query the app runs from now on.
fn query_counter() -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    count
}

/// How many queries `GET path` runs for `user`.
async fn queries_for(app: &Application, user: &User, path: &str, counter: &AtomicUsize) -> usize {
    let before = counter.load(Ordering::SeqCst);
    app.get(path).acting_as(user).await.assert_ok();
    counter.load(Ordering::SeqCst) - before
}

/// The dates of the `days` days ending on [`NOW`], oldest first.
fn dates(days: i64) -> Vec<String> {
    (0..days)
        .rev()
        .map(|ago| days_ago(ago).to_string()[..10].to_owned())
        .collect()
}

/// A deployment of the site's release, started at `at`.
async fn deploy(
    site: &Site,
    release: &Release,
    status: DeploymentStatus,
    at: Timestamp,
) -> laravel::Result<Deployment> {
    Deployment::factory()
        .for_(Deployment::team, &Team::find_or_fail(site.team_id).await?)
        .for_(Deployment::site, site)
        .for_(Deployment::release, release)
        .create()
        .status(status)
        .created_at(at)
        .await
}

async fn uptime(site: &Site, ago: i64, checks: i32, passed: i32) -> laravel::Result<()> {
    let site_id = i64::try_from(site.id)?;
    let day = laravel::now().minus(ago.days()).date();
    db::query!(
        "INSERT INTO site_uptime_days (site_id, day, checks, passed)
         VALUES ({site_id}, {day}, {checks}, {passed})"
    )
    .statement()
    .await?;
    Ok(())
}

/// An MCP call by `token` as the audit log records it. `token_id: None` is a call logged before
/// calls carried the token's id.
async fn mcp_call(team: &Team, name: &str, token_id: Option<u64>, at: Timestamp) -> laravel::Result<AuditLog> {
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::Agent,
        actor_name: name,
        action: "list_sites",
        target: "",
        result: "succeeded",
        meta: Some(json!({ "via": "mcp", "call": { "token_id": token_id, "token_name": name } })),
        created_at: at,
    })
    .await
}

#[laravel::test]
async fn the_overview_has_deploys_per_day_for_the_last_14_days(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let release = &releases[0];

    for status in [
        DeploymentStatus::Succeeded,
        DeploymentStatus::Succeeded,
        DeploymentStatus::Failed,
        DeploymentStatus::RolledBack,
        // Not finished: neither succeeded nor failed yet.
        DeploymentStatus::Running,
        DeploymentStatus::Queued,
    ] {
        deploy(&site, release, status, now()).await?;
    }
    deploy(&site, release, DeploymentStatus::Succeeded, days_ago(3)).await?;
    deploy(&site, release, DeploymentStatus::RolledBack, days_ago(13)).await?;
    // The day before the window.
    deploy(&site, release, DeploymentStatus::Succeeded, days_ago(14)).await?;
    // Another team's deploys today.
    let (elsewhere, other_releases) = support::site_with_releases(&Team::factory().create().await?, 1).await?;
    deploy(&elsewhere, &other_releases[0], DeploymentStatus::Succeeded, now()).await?;
    deploy(&elsewhere, &other_releases[0], DeploymentStatus::Failed, now()).await?;

    let mut expected: Vec<Value> = dates(14)
        .into_iter()
        .map(|date| json!({ "date": date, "succeeded": 0, "went_back": 0, "failed": 0 }))
        .collect();
    expected[0] = json!({ "date": "2026-12-07", "succeeded": 0, "went_back": 1, "failed": 0 });
    expected[10] = json!({ "date": "2026-12-17", "succeeded": 1, "went_back": 0, "failed": 0 });
    expected[13] = json!({ "date": "2026-12-20", "succeeded": 2, "went_back": 1, "failed": 1 });

    let response = app.get("/").acting_as(&user).await;
    response.assert_ok();
    assert_eq!(prop(&response, "deploys_per_day"), Value::Array(expected));

    Ok(())
}

#[laravel::test]
async fn today_and_daily_charts_share_the_viewers_midnight(app: Application) -> laravel::Result<()> {
    for (cookie, clock, midnight, today, yesterday) in [
        (
            "sokmo_timezone=Asia%2FKuala_Lumpur",
            "2026-12-20T16:01:00Z",
            "2026-12-20T16:00:00Z",
            "2026-12-21",
            "2026-12-20",
        ),
        (
            "sokmo_timezone=America%2FLos_Angeles",
            "2026-12-21T00:01:00Z",
            "2026-12-20T08:00:00Z",
            "2026-12-20",
            "2026-12-19",
        ),
        // The name browsers still report for Asia/Kolkata.
        (
            "sokmo_timezone=Asia%2FCalcutta",
            "2026-12-20T18:31:00Z",
            "2026-12-20T18:30:00Z",
            "2026-12-21",
            "2026-12-20",
        ),
    ] {
        app.travel_to(clock.parse::<Timestamp>()?);
        let (user, team) = support::owner().await?;
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let token = AccessToken::issue(&user, "agent", TokenScope::Read).await?.token;
        let start = midnight.parse::<Timestamp>()?;
        for at in [start.minus(1.seconds()), start] {
            deploy(&site, &releases[0], DeploymentStatus::RolledBack, at).await?;
            mcp_call(&team, &token.name, Some(token.id), at).await?;
        }

        let get = |path| app.get(path).acting_as(&user).header("cookie", cookie);
        let overview = get("/").await;
        let diary = get("/audit").await;
        let agents = get("/agents").await;
        for (i, date) in [(12, yesterday), (13, today)] {
            assert_eq!(
                prop(&overview, "deploys_per_day")[i],
                json!({"date":date, "failed":0, "went_back":1, "succeeded":0})
            );
            assert_eq!(prop(&diary, "activity")[i], json!({"date":date, "total":1, "bad":0}));
            assert_eq!(
                prop(&agents, "tokens.0.calls_per_day")[i],
                json!({"date":date, "count":1})
            );
        }
    }
    Ok(())
}

#[laravel::test]
async fn missing_unknown_and_oversized_zones_use_utc(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    deploy(
        &site,
        &releases[0],
        DeploymentStatus::RolledBack,
        "2026-12-19T23:59:59Z".parse()?,
    )
    .await?;
    for zone in [None, Some("Mars/Olympus"), Some(&"x".repeat(1024))] {
        let mut request = app.get("/").acting_as(&user);
        if let Some(zone) = zone {
            request = request.header("cookie", format!("sokmo_timezone={zone}"));
        }
        let response = request.await;
        assert_eq!(prop(&response, "deploys_per_day.13.date"), "2026-12-20");
        assert_eq!(prop(&response, "deploys_per_day.12.went_back"), 1);
    }
    Ok(())
}

#[laravel::test]
async fn short_and_long_days_each_get_one_bucket(app: Application) -> laravel::Result<()> {
    for (midnight, hours, date) in [
        ("2026-03-08T05:00:00Z", 23, "2026-03-08"),
        ("2026-11-01T04:00:00Z", 25, "2026-11-01"),
    ] {
        let start = midnight.parse::<Timestamp>()?;
        let end = start.plus(hours.hours());
        app.travel_to(end);
        let (user, team) = support::owner().await?;
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        for at in [start.minus(1.seconds()), start, end.minus(1.seconds()), end] {
            deploy(&site, &releases[0], DeploymentStatus::Succeeded, at).await?;
        }

        let response = app
            .get("/")
            .acting_as(&user)
            .header("cookie", "sokmo_timezone=America%2FNew_York")
            .await;
        let days = prop(&response, "deploys_per_day");
        assert_eq!(days.as_array().map(Vec::len), Some(14));
        assert_eq!(days[11]["succeeded"], 1);
        assert_eq!(days[12], json!({"date":date, "succeeded":2, "went_back":0, "failed":0}));
        assert_eq!(days[13]["succeeded"], 1);
    }
    Ok(())
}

#[laravel::test]
async fn a_team_without_deploys_gets_14_empty_days(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, _) = support::owner().await?;

    let response = app.get("/").acting_as(&user).await;
    let days = prop(&response, "deploys_per_day");

    let expected: Vec<Value> = dates(14)
        .into_iter()
        .map(|date| json!({ "date": date, "succeeded": 0, "went_back": 0, "failed": 0 }))
        .collect();
    assert_eq!(days, Value::Array(expected));
    assert_eq!(days[0]["date"], "2026-12-07");
    assert_eq!(days[13]["date"], "2026-12-20");

    Ok(())
}

#[laravel::test]
async fn a_pulse_reload_skips_unrequested_site_and_shared_queries(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = queries.clone();
    db::listen(move |query| {
        if [
            "site_uptime_days",
            "site_ssh_keys",
            "deployments",
            "daemons",
            "releases",
        ]
        .iter()
        .any(|table| query.sql.contains(table))
        {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });

    let response = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    response.assert_ok();
    let page = response.assert_inertia();
    page.component("Sites/Show")
        .has("uptime_days")
        .has("ssh_access")
        .missing("palette");
    assert!(queries.swap(0, Ordering::SeqCst) > 0);

    page.reload_only(&["pulse"])
        .await
        .has("pulse")
        .missing("site")
        .missing("uptime_days")
        .missing("ssh_access")
        .missing("env_keys")
        .missing("deployments")
        .missing("latest_steps")
        .missing("rollback_target")
        .missing("releases_kept")
        .missing("teams")
        .missing("fleet");
    assert_eq!(queries.load(Ordering::SeqCst), 0);

    page.reload_only(&["uptime_days", "fleet"])
        .await
        .has_count("uptime_days", 90)
        .has("fleet.counts");
    assert!(queries.load(Ordering::SeqCst) > 0);
    Ok(())
}

/// What an open site page asks every minute, with the deploys in the same answer.
#[laravel::test]
async fn the_minute_question_of_a_site_page_stays_small(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 5).await?;
    for (release, ago) in releases.iter().zip(1..) {
        deploy(&site, release, DeploymentStatus::Succeeded, now().minus(ago.hours())).await?;
    }
    let overview = [
        "pulse",
        "uptime_days",
        "site",
        "outage",
        "database_stopped",
        "what_changed",
        "where_it_stops",
        "failed_build",
        "app_news",
        "php_limit",
        "fleet",
        "answers_day",
        "deployments",
        "latest_steps",
        "releases_kept",
        "rollback_target",
        "daemons",
    ];
    let list = ["site", "deployments", "releases_kept", "rollback_target", "fleet"];
    let counter = query_counter();
    for (tab, parts, most) in [("", &overview[..], 36), ("/deployments", &list[..], 25)] {
        let page = app
            .get(format!("/sites/{}{tab}", site.public_id))
            .acting_as(&user)
            .await;
        let before = counter.load(Ordering::SeqCst);
        let news = page.assert_inertia().reload_only(parts).await;
        news.has_count("deployments", 5).has("rollback_target.sha");
        let asked = counter.load(Ordering::SeqCst) - before;
        assert!(asked <= most, "{asked} questions for {parts:?}");
    }
    Ok(())
}

#[laravel::test]
async fn the_site_page_has_uptime_per_day_for_the_last_90_days(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (neighbour, _) = support::site_with_releases(&team, 1).await?;
    let (elsewhere, _) = support::site_with_releases(&Team::factory().create().await?, 1).await?;

    uptime(&site, 0, 4, 3).await?;
    uptime(&site, 2, 3, 1).await?;
    uptime(&site, 89, 1, 1).await?;
    uptime(&site, 90, 1, 0).await?;
    uptime(&neighbour, 0, 1, 0).await?;
    uptime(&elsewhere, 0, 1, 0).await?;

    let response = app
        .get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .header("cookie", "sokmo_timezone=Asia%2FTokyo")
        .await;
    response.assert_ok();
    let days = prop(&response, "uptime_days");

    let mut expected: Vec<Value> = dates(90)
        .into_iter()
        .map(|date| json!({ "date": date, "percent": null }))
        .collect();
    expected[0] = json!({ "date": "2026-09-22", "percent": 100.0 });
    expected[87] = json!({ "date": "2026-12-18", "percent": 33.33 });
    expected[89] = json!({ "date": "2026-12-20", "percent": 75.0 });
    assert_eq!(days, Value::Array(expected));

    // Another team's site, and so its uptime, is not found.
    app.get(format!("/sites/{}", elsewhere.public_id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_site_page_has_the_latest_deploys_steps_as_the_deployment_page_has_them(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;

    let earlier = deploy(&site, &releases[0], DeploymentStatus::Succeeded, days_ago(1)).await?;
    create!(earlier.steps() {
        position: 1,
        key: "build",
        label: "Build",
        command: "cargo build",
        status: StepStatus::Ok,
        output: "",
        duration_ms: Some(900),
    })
    .await?;

    let started = now().minus(5.minutes());
    let latest = Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &site)
        .for_(Deployment::release, &releases[0])
        .create()
        .status(DeploymentStatus::Running)
        .started_at(started)
        .await?;
    let step = |position: i16, key: &'static str, status: StepStatus, duration_ms: Option<i32>| {
        create!(latest.steps() {
            position,
            key,
            label: key,
            command: format!("run {key}"),
            status,
            output: "",
            duration_ms,
        })
    };
    step(1, "build", StepStatus::Ok, Some(1500)).await?;
    step(2, "migrate", StepStatus::Running, None).await?;
    step(3, "health_check", StepStatus::Pending, None).await?;

    let site_page = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    site_page.assert_ok();
    let deployment_page = app
        .get(format!("/deployments/{}", latest.public_id))
        .acting_as(&user)
        .await;
    deployment_page.assert_ok();

    let steps = prop(&site_page, "latest_steps");
    assert_eq!(steps, prop(&deployment_page, "steps"));
    assert_eq!(
        steps[0],
        json!({
            "position": 1,
            "key": "build",
            "label": "build",
            "command": "run build",
            "status": "ok",
            "started_at": "2026-12-20T14:55:00Z",
            "finished_at": "2026-12-20T14:55:01.5Z",
            "duration_ms": 1500,
            "typical_duration_ms": null,
        })
    );
    assert_eq!(steps[1]["started_at"], "2026-12-20T14:55:01.5Z");
    assert_eq!(steps[1]["finished_at"], Value::Null);
    assert_eq!(steps[2]["status"], "pending");
    assert_eq!(steps.as_array().map(Vec::len), Some(3));

    Ok(())
}

#[laravel::test]
async fn a_site_without_deploys_has_no_latest_steps(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;

    let response = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    response.assert_ok();

    assert_eq!(prop(&response, "latest_steps"), json!([]));
    assert_eq!(prop(&response, "uptime_days").as_array().map(Vec::len), Some(90));
    assert!(
        prop(&response, "uptime_days")
            .as_array()
            .is_some_and(|days| days.iter().all(|day| day["percent"].is_null()))
    );

    Ok(())
}

#[laravel::test]
async fn each_token_has_its_mcp_calls_per_day(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let claude = AccessToken::issue(&user, "claude", TokenScope::Read).await?.token;
    let cursor = AccessToken::issue(&user, "cursor", TokenScope::Deploy).await?.token;

    for _ in 0..3 {
        mcp_call(&team, "claude", Some(claude.id), now()).await?;
    }
    mcp_call(&team, "claude", Some(claude.id), days_ago(13)).await?;
    // Before the window.
    mcp_call(&team, "claude", Some(claude.id), days_ago(14)).await?;
    // Logged before calls carried the token's id: counted by name.
    mcp_call(&team, "cursor", None, days_ago(1)).await?;
    // A call by a token since revoked does not count for anyone.
    mcp_call(&team, "cursor", Some(cursor.id + 1000), days_ago(1)).await?;
    // The panel's own entries are not MCP calls.
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::User,
        actor_name: "claude",
        action: "token.create",
        target: "claude",
        result: "succeeded",
    })
    .await?;
    // Another team's token of the same name, and its calls.
    let (stranger, other_team) = support::owner().await?;
    let theirs = AccessToken::issue(&stranger, "claude", TokenScope::Read).await?.token;
    mcp_call(&other_team, "claude", Some(theirs.id), now()).await?;
    mcp_call(&other_team, "claude", None, now()).await?;
    mcp_call(&other_team, "claude", Some(claude.id), now()).await?;

    let response = app.get("/agents").acting_as(&user).await;
    response.assert_ok();
    let tokens = prop(&response, "tokens");
    let calls_of = |name: &str| -> Value {
        tokens
            .as_array()
            .and_then(|tokens| tokens.iter().find(|token| token["name"] == name))
            .map(|token| token["calls_per_day"].clone())
            .unwrap_or(Value::Null)
    };
    let days = |counts: &[(usize, i64)]| -> Value {
        let mut days: Vec<Value> = dates(14)
            .into_iter()
            .map(|date| json!({ "date": date, "count": 0 }))
            .collect();
        for (index, count) in counts {
            days[*index]["count"] = json!(count);
        }
        Value::Array(days)
    };

    assert_eq!(calls_of("claude"), days(&[(0, 1), (13, 3)]));
    assert_eq!(calls_of("cursor"), days(&[(12, 1)]));

    Ok(())
}

#[laravel::test]
async fn a_real_mcp_call_counts_for_its_token(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.travel_to(now());
    let (user, _) = support::owner().await?;
    let issued = AccessToken::issue(&user, "claude", TokenScope::Read).await?;
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "list_servers", "arguments": {} },
    });

    app.post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&issued.plain_text)
        .body(body.to_string())
        .await
        .assert_ok();

    let response = app.get("/agents").acting_as(&user).await;
    assert_eq!(
        prop(&response, "tokens.0.calls_per_day.13"),
        json!({ "date": "2026-12-20", "count": 1 })
    );
    assert_eq!(prop(&response, "tokens.0.calls_per_day.12.count"), json!(0));

    Ok(())
}

#[laravel::test]
async fn server_summaries_say_where_the_server_runs(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    Server::factory()
        .recycle(&team)
        .create()
        .name("a-hetzner")
        .provider(Provider::Hetzner)
        .await?;
    Server::factory().recycle(&team).create().name("b-custom").await?;
    Server::factory()
        .create()
        .name("c-elsewhere")
        .provider(Provider::Aws)
        .await?;

    for path in ["/", "/servers"] {
        let response = app.get(path).acting_as(&user).await;
        response.assert_ok();
        let servers = prop(&response, "servers");
        let providers: Vec<(&str, &str)> = servers
            .as_array()
            .map(|servers| {
                servers
                    .iter()
                    .map(|server| {
                        (
                            server["name"].as_str().unwrap_or_default(),
                            server["provider"].as_str().unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(providers, [("a-hetzner", "hetzner"), ("b-custom", "custom")], "{path}");
    }

    Ok(())
}

#[laravel::test]
async fn a_new_server_may_run_on_hetzner_or_aws(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    for (name, provider) in [("hz-1", "hetzner"), ("aws-1", "aws")] {
        app.post("/servers")
            .acting_as(&user)
            .form([("name", name), ("ip_address", "203.0.113.30"), ("provider", provider)])
            .await
            .assert_redirect();
    }
    app.post("/servers")
        .acting_as(&user)
        .from("/servers/create")
        .form([
            ("name", "linode-1"),
            ("ip_address", "203.0.113.31"),
            ("provider", "linode"),
        ])
        .await
        .assert_redirect_back_with_errors(&["provider"]);

    let providers: Vec<Provider> = Server::query()
        .filter(Server::team_id.eq(team.id))
        .order_by(Server::id)
        .pluck(Server::provider)
        .await?;
    assert_eq!(providers, [Provider::Hetzner, Provider::Aws]);

    Ok(())
}

/// Adds `count` days of activity, one per day going back from today: a deploy with a step, a
/// health check, and a token with an MCP call.
async fn add_days(
    user: &User,
    team: &Team,
    site: &Site,
    release: &Release,
    from: i64,
    count: i64,
) -> laravel::Result<()> {
    for ago in from..from + count {
        let deployment = deploy(site, release, DeploymentStatus::Succeeded, days_ago(ago % 14)).await?;
        create!(deployment.steps() {
            position: 1,
            key: "build",
            label: "Build",
            command: "cargo build",
            status: StepStatus::Ok,
            output: "",
            duration_ms: Some(1000),
        })
        .await?;
        uptime(site, ago, 1, 1).await?;
        let token = AccessToken::issue(user, &format!("token-{ago}"), TokenScope::Read)
            .await?
            .token;
        mcp_call(team, &token.name, Some(token.id), days_ago(ago % 14)).await?;
    }

    Ok(())
}

#[laravel::test]
async fn the_charts_run_as_many_queries_for_30_rows_as_for_3(app: Application) -> laravel::Result<()> {
    app.travel_to(now());
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    Server::factory()
        .recycle(&team)
        .create()
        .provider(Provider::Hetzner)
        .await?;
    add_days(&user, &team, &site, &releases[0], 0, 3).await?;
    let counter = query_counter();
    let site_path = format!("/sites/{}", site.public_id);

    // The first visit also notes when they were last active.
    app.get("/").acting_as(&user).await.assert_ok();
    let few = [
        queries_for(&app, &user, "/", &counter).await,
        queries_for(&app, &user, &site_path, &counter).await,
        queries_for(&app, &user, "/agents", &counter).await,
        queries_for(&app, &user, "/servers", &counter).await,
    ];

    add_days(&user, &team, &site, &releases[0], 3, 27).await?;
    for _ in 0..27 {
        Server::factory()
            .recycle(&team)
            .create()
            .provider(Provider::Aws)
            .await?;
    }

    let many = [
        queries_for(&app, &user, "/", &counter).await,
        queries_for(&app, &user, &site_path, &counter).await,
        queries_for(&app, &user, "/agents", &counter).await,
        queries_for(&app, &user, "/servers", &counter).await,
    ];

    assert!(few.iter().all(|count| *count > 0), "{few:?}");
    // The overview and the servers page leave out the measured cards once there are many servers.
    assert!(
        many.iter().zip(&few).all(|(many, few)| many <= few),
        "queries for /, the site page, /agents and /servers with 3 rows: {few:?}, then 30: {many:?}"
    );

    let tokens = prop(&app.get("/agents").acting_as(&user).await, "tokens");
    assert_eq!(tokens.as_array().map(Vec::len), Some(30));

    Ok(())
}
