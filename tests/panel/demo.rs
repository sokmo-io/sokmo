//! A panel to look around in (`SOKMO_DEMO`): it opens by itself, and nothing can be changed.

use std::time::Duration;

use crate::support;

use app::actions::log_sources::LogSource;
use app::models::{HealthCheck, Server, ServerMetric, Site, Team};
use app::seeders;
use app::services::live_logs::{LiveLogs, Status, Update};
use app::services::remote::may_connect;
use laravel::db::{self, AssertSqlSafe};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use sokmo_engine::agent::ServerLog;

const FRESH: &str = include_str!("../../docker/demo/fresh.sql");
const OFF: &str = "This is off in the demo. On your own Sokmo it works.";

fn demo() -> Application {
    app::testing::configure().with_env("SOKMO_DEMO", "true").create()
}

#[laravel::test(app = demo)]
async fn a_demo_opens_the_page_that_was_asked_for_without_a_sign_in(app: Application) {
    app.seed(seeders::demo).await;

    for (address, page) in [("/", "Overview"), ("/servers", "Servers/Index")] {
        app.get(address)
            .await
            .assert_ok()
            .assert_inertia()
            .component(page)
            .equals("demo", true)
            .equals("auth.user.email", "asyraf@example.com");
    }
}

#[laravel::test(app = demo)]
async fn nothing_can_be_changed_in_a_demo(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo).await;
    let opened = app.get("/").await;
    let site = Site::first_where(Site::domain.eq("shop.example.com"))
        .await?
        .or_abort(404)?;
    let team = Team::query().first().await?.or_abort(404)?;
    let address = format!("/sites/{}", site.public_id);

    app.delete(&address)
        .from(&address)
        .with_cookies_from(&opened)
        .await
        .assert_redirect_to(&address);
    app.post(format!("{address}/deploy"))
        .with_cookies_from(&opened)
        .await
        .assert_redirect();
    app.post("/logout").with_cookies_from(&opened).await.assert_redirect();
    app.post("/servers")
        .with_cookies_from(&opened)
        .json(serde_json::json!({ "name": "mine" }))
        .await
        .assert_status(403)
        .assert_json(serde_json::json!({ "message": OFF }));

    assert_eq!(Site::query().count().await?, 3);
    assert_eq!(Team::query().first().await?.or_abort(404)?.name, team.name);
    app.get("/").with_cookies_from(&opened).await.assert_ok();
    Ok(())
}

#[laravel::test(app = demo)]
async fn a_demo_still_draws_the_preview_of_a_status_page(app: Application) {
    app.seed(seeders::demo).await;
    let opened = app.get("/").await;
    app.post("/status-pages/preview")
        .with_cookies_from(&opened)
        .json(serde_json::json!({ "name": "My shop", "sites": [], "look": { "layout": "classic", "theme": "system", "show_bars": true, "show_uptime": true, "show_past_incidents": true } }))
        .await
        .assert_ok();
}

#[laravel::test(app = demo)]
async fn a_demo_reaches_no_server(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo).await;
    let server = Server::first_where(Server::name.eq("sg-prod-1")).await?.or_abort(404)?;

    assert!(may_connect(&server).is_err());
    Ok(())
}

async fn run(sql: &str) -> laravel::Result<()> {
    db::transaction(async |tx| tx.query(AssertSqlSafe(sql)).unprepared().await).await?;
    Ok(())
}

async fn newest_check() -> laravel::Result<Timestamp> {
    let check = HealthCheck::query()
        .order_by(HealthCheck::checked_at.desc())
        .first_or_fail()
        .await?;
    Ok(check.checked_at)
}

/// The files that the image runs beside the panel, on the tables of today.
#[laravel::test(app = demo)]
async fn the_example_servers_have_a_past_that_stays_fresh(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo_past).await;
    assert_eq!(ServerMetric::query().count().await?, 288);

    let before = newest_check().await?;
    run("UPDATE example_clock SET at = at - interval '26 hours'").await?;
    run(FRESH).await?;

    let moved = newest_check().await?.duration_since(before);
    assert_eq!(moved.as_secs() / 3600, 26);
    Ok(())
}

#[laravel::test(app = demo)]
async fn the_example_sites_have_logs_and_domains_that_answer(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo_past).await;
    let site = Site::first_where(Site::domain.eq("shop.example.com"))
        .await?
        .or_abort(404)?;

    let log = app.get(format!("/sites/{}/logs/lines", site.public_id)).await;
    log.assert_ok();
    let log: serde_json::Value = log.json();
    assert_eq!(log["lines"].as_array().map(Vec::len), Some(60));
    let domains: serde_json::Value = app.get(format!("/sites/{}/domains", site.public_id)).await.json();
    assert_eq!(domains[0]["state"], "live");
    assert_eq!(domains[0]["addresses"][0], "203.0.113.10");

    let mut read = site.clone();
    read.load_missing(Site::server).await?;
    let queue = serde_json::to_value(app::actions::site_data::queue(&read).await?)?;
    assert_eq!(queue["failed_store"], "here");

    let server = Server::first_where(Server::name.eq("sg-prod-1")).await?.or_abort(404)?;
    for page in ["database", "queue", "backups", "environment"] {
        app.get(format!("/sites/{}/{page}", site.public_id)).await.assert_ok();
    }
    for page in ["", "/security", "/updates", "/tuning", "/logs", "/access"] {
        app.get(format!("/servers/{}{page}", server.public_id))
            .await
            .assert_ok();
    }
    for page in ["/backups", "/notifications", "/status-pages", "/audit"] {
        app.get(page).await.assert_ok();
    }
    Ok(())
}

#[laravel::test(app = demo)]
async fn the_example_server_has_a_log_to_watch(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo_past).await;
    let server = Server::first_where(Server::name.eq("sg-prod-1")).await?.or_abort(404)?;
    // It works through the agent, so no page asks to finish the switch.
    assert!(server.on_agent() && server.ssh_public_key.is_none());

    let live = laravel::resolve::<LiveLogs>().await?;
    let source = LogSource::Server(server.id, ServerLog::System);
    let mut watcher = live.watch(1, source, None).map_err(|_| laravel::abort(500))?;
    let mut lines = 0;
    while lines < 12 {
        match tokio::time::timeout(Duration::from_secs(10), watcher.next()).await? {
            Update::Lines(batch) => lines += batch.lines.len(),
            Update::State { status, .. } => assert_ne!(status, Status::Silent),
            _ => {}
        }
    }
    assert_eq!(lines, 12);
    Ok(())
}

#[laravel::test(app = demo)]
async fn a_panel_with_real_people_goes_on_asking_them_to_sign_in(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.get("/").await.assert_redirect_to("/login");
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/");
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("demo", false);
    Ok(())
}

#[laravel::test]
async fn without_the_setting_the_example_team_signs_in(app: Application) {
    app.seed(seeders::demo).await;

    app.get("/").await.assert_redirect_to("/login");
}
