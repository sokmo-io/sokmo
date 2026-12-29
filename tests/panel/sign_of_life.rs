//! The panel's own sign of life: who sets it, where it may go, and that a dead address stays quiet.

use crate::support;

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{Membership, TeamRole, User};
use app::notifications::{PanelHeartbeat, send_heartbeat};
use app::services::public_http::Resolver;
use laravel::http::client;
use laravel::model::{joined, update};
use laravel::testing::prelude::*;

const URL: &str = "https://ping.example.com/secret-token-123";
const PATH: &str = "/notifications/sign-of-life";
const UP: &str = "http://127.0.0.1:8000/up";

async fn workers(app: &Application) -> laravel::Result<()> {
    for name in ["sokmo-worker", "sokmo-background", "sokmo-maintenance"] {
        app.tick(name).await?;
    }
    Ok(())
}

fn dns(answers: &[[u8; 4]]) -> Resolver {
    Resolver::fake(answers.iter().map(|&ip| IpAddr::from(ip)).collect())
}

/// Counts what the heartbeat writes to the log.
struct Log(Arc<AtomicUsize>);

impl tracing::Subscriber for Log {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target().ends_with("notifications::heartbeat")
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[laravel::test]
async fn a_held_ping_keeps_the_last_success_and_names_the_worker_until_recovery(
    app: Application,
) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    app.swap(dns(&[[203, 0, 113, 8]]));
    let http = client::fake().with(UP, 200).with(URL, 200);
    PanelHeartbeat::point_at(Some(URL.parse()?)).await?;
    workers(&app).await?;
    send_heartbeat().await?;
    let last = PanelHeartbeat::current().await?.last_ok_at.unwrap();

    app.travel(3.minutes());
    app.tick("sokmo-worker").await?;
    app.tick("sokmo-background").await?;
    send_heartbeat().await?;
    assert_eq!(http.sent().iter().filter(|request| request.url() == URL).count(), 1);
    let held = PanelHeartbeat::current().await?;
    assert_eq!(held.last_ok_at, Some(last));
    assert!(held.failing_since.is_some());
    assert!(held.last_error.as_deref().unwrap().contains("sokmo-maintenance"));
    support::assert_page_hides(&app, &owner, "/notifications", &["secret-token-123"])
        .await
        .assert_inertia()
        .equals("heartbeat.error", held.last_error);

    app.tick("sokmo-maintenance").await?;
    send_heartbeat().await?;
    let back = PanelHeartbeat::current().await?;
    assert!(back.last_ok_at > Some(last));
    assert_eq!(back.failing_since, None);
    assert_eq!(back.last_error, None);
    assert_eq!(http.sent().iter().filter(|request| request.url() == URL).count(), 2);
    Ok(())
}

#[laravel::test]
async fn the_owner_sets_it_and_it_is_called_every_minute(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    app.swap(dns(&[[203, 0, 113, 8]]));
    let http = client::fake().with(UP, 200).with(URL, "OK").with("*", 500);
    send_heartbeat().await?;
    http.assert_sent_count(0);

    workers(&app).await?;
    app.put(PATH)
        .acting_as(&owner)
        .json(json!({ "url": URL }))
        .await
        .assert_redirect_to("/notifications");
    http.assert_sent_count(2);
    assert_eq!(http.sent()[0].url(), UP);
    assert_eq!(http.sent()[1].url(), URL);
    app.travel(1.minute());
    send_heartbeat().await?;
    http.assert_sent_count(4);
    assert_eq!(http.sent()[2].url(), UP);
    assert_eq!(http.sent()[3].url(), URL);
    assert_eq!(http.sent()[3].method(), "GET");

    let response = support::assert_page_hides(&app, &owner, "/notifications", &["secret-token-123"]).await;
    response
        .assert_inertia()
        .equals("heartbeat.host", "ping.example.com")
        .has("heartbeat.last_ok_at")
        .equals("heartbeat.failing_since", ());
    let stored: Option<String> = laravel::db::table("panel_heartbeats").value("url").await?;
    assert!(stored.is_some_and(|url| !url.contains("example.com") && !url.contains("secret-token")));

    app.delete(PATH)
        .acting_as(&owner)
        .await
        .assert_redirect_to("/notifications");
    send_heartbeat().await?;
    http.assert_sent_count(4);
    let diary: Vec<String> = laravel::db::table("audit_logs").order_by("id").pluck("action").await?;
    assert_eq!(diary, ["panel.heartbeat.set", "panel.heartbeat.remove"]);
    Ok(())
}

#[laravel::test]
async fn a_dead_address_is_logged_once_and_never_in_the_diary(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    app.swap(dns(&[[203, 0, 113, 8]]));
    workers(&app).await?;
    let _http = client::fake().with(UP, 200).with(URL, 503);
    app.put(PATH)
        .acting_as(&owner)
        .json(json!({ "url": URL }))
        .await
        .assert_redirect_to("/notifications");
    let failing = PanelHeartbeat::current().await?;
    assert_eq!(failing.last_error.as_deref(), Some("The address answered 503."));
    {
        let _http = client::fake().with(UP, 200).with(URL, client::failed_connection());
        send_heartbeat().await?;
    }
    assert_eq!(
        PanelHeartbeat::current().await?.last_error.as_deref(),
        Some("Sokmo could not connect to the address.")
    );
    PanelHeartbeat::point_at(Some(URL.parse()?)).await?;

    let http = client::fake().with(UP, 200).with(URL, 503);
    let lines = Arc::new(AtomicUsize::new(0));
    // With a single listener in the program, a line that another test reaches first is switched off for this one too.
    let _second = tracing::Dispatch::new(Log(Arc::default()));
    let _log = tracing::subscriber::set_default(Log(Arc::clone(&lines)));
    app.travel(0.minutes());
    let first = laravel::now().timestamp();
    for _ in 0..30 {
        workers(&app).await?;
        send_heartbeat().await?;
        app.travel(1.minute());
    }
    http.assert_sent_count(60);
    assert_eq!(http.sent().iter().filter(|request| request.url() == URL).count(), 30);
    assert_eq!(lines.load(Ordering::SeqCst), 1);
    let failing = PanelHeartbeat::current().await?;
    assert!(
        failing
            .failing_since
            .is_some_and(|since| since.duration_since(first).as_secs().abs() <= 1)
    );
    app.assert_database_count("audit_logs", 1).await;
    app.assert_database_empty("notification_deliveries").await;

    let _http = client::fake().with(UP, 200).with(URL, 200);
    send_heartbeat().await?;
    send_heartbeat().await?;
    assert_eq!(lines.load(Ordering::SeqCst), 2);
    assert_eq!(PanelHeartbeat::current().await?.failing_since, None);
    Ok(())
}

#[laravel::test]
async fn it_never_reaches_the_panels_own_network(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let http = client::fake().with("*", 200);
    for url in [
        "http://127.0.0.1:8080/ping",
        "http://169.254.169.254/latest/meta-data",
        "http://[::1]/ping",
        "http://localhost/ping",
        "http://redis:6379/",
        "ftp://example.com/ping",
        "https://user:pass@example.com/ping",
        "not a url",
        "",
    ] {
        app.put(PATH)
            .acting_as(&owner)
            .json(json!({ "url": url }))
            .await
            .assert_invalid(&["url"]);
    }
    assert_eq!(PanelHeartbeat::current().await?.host, None);

    // A public name that leads inside, also when only one of its addresses does.
    workers(&app).await?;
    app.swap(dns(&[[203, 0, 113, 8], [10, 0, 0, 5]]));
    app.put(PATH)
        .acting_as(&owner)
        .json(json!({ "url": URL }))
        .await
        .assert_redirect_to("/notifications");
    http.assert_sent_count(1);
    assert_eq!(http.sent()[0].url(), UP);
    let failing = PanelHeartbeat::current().await?;
    assert_eq!(
        failing.last_error.as_deref(),
        Some("The address leads to a private or local network.")
    );
    Ok(())
}

#[laravel::test]
async fn only_the_panels_owner_sees_and_changes_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    app.swap(dns(&[[203, 0, 113, 8]]));
    let _http = client::fake().with("*", 200);
    // The owner of a second team, and everyone else in the first one.
    let (second, _) = support::owner().await?;
    let mut others = vec![second];
    for role in [TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let mut user = User::factory().create().await?;
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        update!(user {
            current_team_id: team.id
        })
        .await?;
        others.push(user);
    }
    for user in &others {
        app.get("/notifications")
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("heartbeat", ());
        app.put(PATH)
            .acting_as(user)
            .json(json!({ "url": URL }))
            .await
            .assert_forbidden();
        app.delete(PATH).acting_as(user).await.assert_forbidden();
    }
    assert_eq!(PanelHeartbeat::current().await?.host, None);
    app.get("/notifications")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .has("heartbeat");
    Ok(())
}
