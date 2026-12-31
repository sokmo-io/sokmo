//! "Check now" on a server that does not answer, and what its page says about the reason.

use std::sync::Arc;

use app::actions::metrics;
use app::jobs::CollectServerMetrics;
use app::models::{Server, Team, TeamRole};
use app::services::remote::Remote;
use app::services::ssh_keys;
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use sokmo_engine::FakeResponse;

use crate::support;

const REFUSED: &str = "ssh: connect to host 203.0.113.9 port 22: Connection refused";

/// Away since a while; its next check by itself is some minutes from now.
async fn silent(team: &Team) -> laravel::Result<Server> {
    let now = laravel::now();
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        host_key: Some("ssh-ed25519 AAAA"),
        host_key_fingerprint: Some("SHA256:old"),
        metrics_failures: 4,
        metrics_failed_at: Some(now.minus(20.minutes()).timestamp()),
        metrics_error: Some(REFUSED),
        next_metrics_at: Some(now.plus(4.minutes()).timestamp()),
    })
    .await?;
    Ok(server)
}

fn checks(server: &Server) -> String {
    format!("/servers/{}/checks", server.public_id)
}

async fn shown(app: &Application, user: &app::models::User, server: &Server) -> serde_json::Value {
    let page = app.get(format!("/servers/{}", server.public_id)).acting_as(user).await;
    page.assert_ok().assert_inertia().page().props["server"].clone()
}

#[laravel::test]
async fn a_check_now_runs_once_and_the_page_shows_what_came_out(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let queue = queue::fake();
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let server = silent(&team).await?;
    assert_eq!(shown(&app, &admin, &server).await["check"], "planned");

    app.post(checks(&server)).acting_as(&admin).await.assert_redirect();
    // Behind deploys it would hold back the check of the schedule, and with it the alert.
    queue.assert_pushed_where::<CollectServerMetrics>(|job| job.server.id == server.id && job.queue() == "background");
    assert_eq!(shown(&app, &admin, &server).await["check"], "running");
    app.post(checks(&server)).acting_as(&admin).await.assert_redirect();
    queue.assert_pushed_times::<CollectServerMetrics>(1);

    // It is still away, now for another reason.
    support::FakeRemote::new()
        .refusing("Permission denied (publickey).")
        .install(&app);
    let check = || CollectServerMetrics { server: server.clone() };
    app.job(check()).await.assert_succeeded();
    let still = shown(&app, &admin, &server).await;
    assert_eq!(still["check"], "planned");
    assert_eq!(still["connection_problem"], "key_refused");

    // After the repair. The first check is over, so its lock is gone too.
    drop(queue);
    let queue = queue::fake();
    app.travel(1.minute());
    app.post(checks(&server)).acting_as(&admin).await.assert_redirect();
    queue.assert_pushed_times::<CollectServerMetrics>(1);
    queue.assert_pushed_where::<CollectServerMetrics>(|job| job.server.id == server.id);
    let runner = support::FakeRemote::new().install(&app);
    for key in ["health.disk", "health.memory", "health.reboot_required"] {
        runner.on_key(key, FakeResponse::exit(1));
    }
    app.job(check()).await.assert_succeeded();
    let back = shown(&app, &admin, &server).await;
    for gone in ["unreachable_since", "metrics_error", "connection_problem", "check"] {
        assert!(back.get(gone).is_none(), "{gone}");
    }
    Ok(())
}

#[laravel::test]
async fn a_check_that_already_runs_starts_no_second_one(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut server = silent(&team).await?;
    // The one of the schedule is due since some seconds.
    let due = laravel::now().minus(20.seconds()).timestamp();
    update!(server {
        next_metrics_at: Some(due)
    })
    .await?;
    app.post(checks(&server)).acting_as(&owner).await.assert_redirect();
    queue.assert_nothing_pushed();
    assert_eq!(Server::find_or_fail(server.id).await?.next_metrics_at, Some(due));

    Ok(())
}

/// The queue takes no second check for five minutes, and the schedule may be a minute late with the first.
#[laravel::test]
async fn a_check_is_late_only_when_the_schedule_can_start_the_next_one(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = silent(&team).await?;
    app.post(checks(&server)).acting_as(&owner).await.assert_redirect();
    let asked = Server::find_or_fail(server.id).await?.next_metrics_at;
    app.travel(4.minutes());
    metrics::collect_all().await?;
    queue.assert_pushed_times::<CollectServerMetrics>(1);
    app.travel(119.seconds());
    assert_eq!(shown(&app, &owner, &server).await["check"], "running");
    app.travel(1.second());
    assert_eq!(shown(&app, &owner, &server).await["check"], "late");

    // The schedule does it, so a person has nothing to press.
    app.post(checks(&server)).acting_as(&owner).await.assert_redirect();
    assert_eq!(Server::find_or_fail(server.id).await?.next_metrics_at, asked);
    queue.assert_pushed_times::<CollectServerMetrics>(1);
    metrics::collect_all().await?;
    queue.assert_pushed_times::<CollectServerMetrics>(2);
    Ok(())
}

#[laravel::test]
async fn only_who_manages_the_server_can_check_now_and_not_without_end(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = silent(&team).await?;
    app.post(checks(&server)).await.assert_redirect_to("/login");
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let (user, own) = support::member(role).await?;
        let theirs = silent(&own).await?;
        app.post(checks(&theirs)).acting_as(&user).await.assert_forbidden();
        app.post(checks(&server)).acting_as(&user).await.assert_not_found();
    }
    queue.assert_nothing_pushed();
    for _ in 0..6 {
        app.post(checks(&server)).acting_as(&owner).await.assert_redirect();
    }
    app.post(checks(&server)).acting_as(&owner).await.assert_status(429);
    Ok(())
}

/// A server with a new host key. While a check connects, an owner verifies that key.
struct NewKey {
    key: String,
    inner: support::FakeRemote,
}

#[async_trait::async_trait]
impl Remote for NewKey {
    async fn scan_host_key(&self, _: &Server) -> Option<String> {
        Some(self.key.clone())
    }
    async fn connect_with_timeout(
        &self,
        server: &Server,
        timeout: Option<std::time::Duration>,
    ) -> laravel::Result<app::services::remote::Connection> {
        let mut current = Server::find_or_fail(server.id).await?;
        update!(current {
            host_key: Some(self.key.as_str()),
            host_key_fingerprint: ssh_keys::fingerprint(&self.key),
            metrics_error: None::<String>,
        })
        .await?;
        self.inner.connect_with_timeout(server, timeout).await
    }
    fn health(&self) -> Arc<dyn sokmo_engine::HealthChecker> {
        self.inner.health()
    }
    async fn panel_online(&self) -> bool {
        true
    }
    async fn answers_outside(&self, _: std::net::IpAddr) -> Option<bool> {
        None
    }
    async fn reaches(&self, _: std::net::SocketAddr) -> bool {
        true
    }
}

fn new_key() -> laravel::Result<String> {
    let pair = ssh_keys::generate("root@host")?.public_key;
    Ok(pair.rsplit_once(' ').unwrap().0.to_owned())
}

/// The error of the last check speaks of the key before, so it says nothing about the new one. Every other error is
/// as true as before: nobody signed in to read the key.
#[laravel::test]
async fn a_verified_key_ends_only_the_warning_about_the_old_one(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    for (error, before, after) in [
        (
            "SECURITY: the SSH host key of 203.0.113.9 does not match the key Sokmo trusted for it",
            "host_key",
            json!(null),
        ),
        (
            "sokmo@203.0.113.9: Permission denied (publickey).",
            "key_refused",
            json!("key_refused"),
        ),
    ] {
        let mut server = silent(&team).await?;
        update!(server {
            metrics_error: Some(error)
        })
        .await?;
        // The database keeps fewer digits of a second than the clock.
        server.refresh().await?;
        assert_eq!(shown(&app, &owner, &server).await["connection_problem"], before);

        let url = format!("/servers/{}/host-key", server.public_id);
        app.delete(&url).acting_as(&owner).await.assert_redirect();
        let key = new_key()?;
        app.swap_as(Arc::new(NewKey {
            key: key.clone(),
            inner: support::FakeRemote::new(),
        }) as Arc<dyn Remote>);
        app.post(&url)
            .acting_as(&owner)
            .json(json!({ "fingerprint": ssh_keys::fingerprint(&key) }))
            .await
            .assert_redirect();
        let page = shown(&app, &owner, &server).await;
        assert_eq!(page["host_key_fingerprint"], json!(ssh_keys::fingerprint(&key)));
        assert!(page["unreachable_since"].is_string());
        assert_eq!(page.get("connection_problem"), Some(&after), "{error}");
        let saved: Option<Timestamp> = Server::find_or_fail(server.id).await?.metrics_failed_at;
        assert_eq!(saved, server.metrics_failed_at);
    }
    Ok(())
}

#[laravel::test]
async fn a_check_with_the_old_key_says_nothing_about_the_new_one(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    for refused in [true, false] {
        let mut server = silent(&team).await?;
        update!(server {
            next_metrics_at: Some(laravel::now().minus(1.minute()).timestamp())
        })
        .await?;
        let mut inner = support::FakeRemote::new();
        if refused {
            inner = inner.refusing("SECURITY: the SSH host key of 203.0.113.9 does not match");
        }
        app.swap_as(Arc::new(NewKey { key: new_key()?, inner }) as Arc<dyn Remote>);
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();

        let after = Server::find_or_fail(server.id).await?;
        assert_eq!(after.metrics_error, None);
        assert_eq!(after.metrics_failures, server.metrics_failures);
        assert_eq!(after.reached_at, server.reached_at);
        assert!(after.down_alerted_at.is_none());
        // The new key is tried at once.
        assert!(after.next_metrics_at.is_some_and(|at| at <= laravel::now().timestamp()));
        assert_eq!(app::models::ServerMetric::query().count().await?, 0);
    }
    metrics::collect_all().await?;
    queue.assert_pushed_times::<CollectServerMetrics>(2);
    Ok(())
}
