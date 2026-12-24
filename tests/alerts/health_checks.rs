use crate::support;

use std::sync::Arc;
use std::time::Duration;

use app::actions::health;
use app::models::{HealthCheck, Server, Site, SiteStatus};
use app::services::remote::{Connection, Remote};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::json;
use sokmo_engine::error::HealthError;
use sokmo_engine::{FakeHealth, FakeHealthChecker, HealthChecker, HealthResponse};

#[laravel::test]
async fn a_failing_site_is_marked_down_and_recovers(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let checker = FakeHealthChecker::new([
        FakeHealth::Status(503),
        FakeHealth::Error("connection refused".into()),
        FakeHealth::Status(200),
    ]);

    support::FakeRemote::new().with_health(checker.clone()).install(&app);
    Box::pin(app.job(app::jobs::CheckSites).into_future())
        .await
        .assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Down);
    health::check_all(&checker).await?;
    health::check_all(&checker).await?;
    assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Up);

    assert_eq!(checker.requests()[0], format!("https://{}/up", site.domain));
    let codes = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .order_by(HealthCheck::id)
        .pluck(HealthCheck::status_code)
        .await?;
    assert_eq!(codes, [503, 0, 200]);
    app.assert_database_count("health_checks", 3).await;

    Ok(())
}

#[laravel::test]
async fn deploying_and_undeployed_sites_are_left_alone(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut deploying, _) = support::site_with_releases(&team, 1).await?;
    update!(deploying {
        status: SiteStatus::Deploying
    })
    .await?;
    support::site_with_releases(&team, 0).await?;
    let checker = FakeHealthChecker::always(500);

    health::check_all(&checker).await?;

    assert!(checker.requests().is_empty());
    assert_eq!(Site::find_or_fail(deploying.id).await?.status, SiteStatus::Deploying);
    app.assert_database_count("health_checks", 0).await;

    Ok(())
}

#[laravel::test]
async fn the_calendar_keeps_both_days_when_the_pulse_prunes_yesterday(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let checker = FakeHealthChecker::always(200);

    health::check_all(&checker).await?;
    health::check_all(&FakeHealthChecker::always(503)).await?;
    app.travel(1.days());
    for _ in 0..60 {
        health::check_all(&checker).await?;
    }

    let ids = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .order_by(HealthCheck::id)
        .pluck(HealthCheck::id)
        .await?;
    assert_eq!(ids.len(), 60);
    assert_eq!(ids[59] - ids[0], 59);
    assert!(
        !site
            .health_checks()
            .filter(HealthCheck::status_code.eq(503))
            .exists()
            .await?
    );

    app.assert_database_count("site_uptime_days", 2).await;
    for (checks, passed) in [(2, 1), (60, 60)] {
        app.assert_database_has(
            "site_uptime_days",
            json!({"site_id":site.id, "checks":checks, "passed":passed}),
        )
        .await;
    }
    let days = app::http::daily::uptime_days(site.id).await?;
    assert_eq!(days[88].percent, Some(50.0));
    assert_eq!(days[89].percent, Some(100.0));

    app.travel(89.days());
    health::prune_uptime_days().await?;
    app.assert_database_count("site_uptime_days", 1).await;
    assert_eq!(app::http::daily::uptime_days(site.id).await?[0].percent, Some(100.0));

    Ok(())
}

#[laravel::test]
async fn a_check_that_cannot_be_saved_does_not_skip_the_next_site(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::site_with_releases(&team, 1).await?;
    support::site_with_releases(&team, 1).await?;
    laravel::db::query!("ALTER TABLE health_checks ADD CONSTRAINT reject_first_answer CHECK (status_code <> 503)")
        .statement()
        .await?;
    let checker = FakeHealthChecker::new([FakeHealth::Status(503), FakeHealth::Status(200)]);

    health::check_all(&checker).await?;

    app.assert_database_count("health_checks", 1).await;
    app.assert_database_has("health_checks", json!({"status_code": 200}))
        .await;
    app.assert_database_count("site_uptime_days", 1).await;
    Ok(())
}

#[laravel::test]
async fn a_missing_site_list_fails_the_health_check(_app: Application) -> laravel::Result<()> {
    laravel::db::query!("ALTER TABLE sites RENAME TO unavailable_sites")
        .statement()
        .await?;
    let checker = FakeHealthChecker::always(200);
    assert!(health::check_all(&checker).await.is_err());
    assert!(checker.requests().is_empty());
    Ok(())
}

/// One site answers, some refuse at once, and the others take the connection and say nothing.
struct Outage {
    answers: String,
    refuses: Vec<String>,
}

#[async_trait::async_trait]
impl HealthChecker for Outage {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        if self.refuses.iter().any(|domain| url.contains(domain.as_str())) {
            return Err(HealthError::Request("connection refused".into()));
        }
        // After the refusals, so that they come before anybody knows that the panel is online.
        tokio::time::sleep(Duration::from_millis(50)).await;
        if url.contains(&self.answers) {
            return Ok(HealthResponse {
                status: 200,
                elapsed: Duration::from_millis(3),
            });
        }
        std::future::pending().await
    }
}

struct OutageRemote(support::FakeRemote, Arc<Outage>);

#[async_trait::async_trait]
impl Remote for OutageRemote {
    async fn scan_host_key(&self, server: &Server) -> Option<String> {
        self.0.scan_host_key(server).await
    }

    async fn connect_with_timeout(&self, server: &Server, limit: Option<Duration>) -> laravel::Result<Connection> {
        self.0.connect_with_timeout(server, limit).await
    }

    fn health(&self) -> Arc<dyn HealthChecker> {
        self.1.clone()
    }

    async fn panel_online(&self) -> bool {
        panic!("a site answered, so nobody has to ask")
    }

    async fn answers_outside(&self, _: std::net::IpAddr) -> Option<bool> {
        None
    }

    async fn reaches(&self, _: std::net::SocketAddr) -> bool {
        true
    }
}

#[laravel::test]
async fn silent_sites_do_not_hold_back_the_answers_of_the_others(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut sites = Vec::new();
    for _ in 0..40 {
        sites.push(support::site_with_releases(&team, 1).await?.0);
    }
    let (last, refusing) = (&sites[39], &sites[..3]);
    let outage = Outage {
        answers: last.domain.clone(),
        refuses: refusing.iter().map(|site| site.domain.clone()).collect(),
    };
    let remote = OutageRemote(support::FakeRemote::new(), Arc::new(outage));

    // The silent ones never end, so the round does not either.
    let round = tokio::time::timeout(Duration::from_secs(3), health::check_all_while_online(&remote)).await;
    assert!(round.is_err());

    let saved = async |site: &Site| {
        HealthCheck::query()
            .filter(HealthCheck::site_id.eq(site.id))
            .pluck(HealthCheck::status_code)
            .await
    };
    assert_eq!(saved(last).await?, [200]);
    for site in refusing {
        assert_eq!(saved(site).await?, [0]);
        assert_eq!(Site::find_or_fail(site.id).await?.status, SiteStatus::Down);
    }
    assert_eq!(saved(&sites[10]).await?, Vec::<i32>::new());
    Ok(())
}
