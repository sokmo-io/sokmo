use crate::support;

use app::actions::health;
use app::models::{HealthCheck, Site, SiteStatus};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::json;
use sokmo_engine::{FakeHealth, FakeHealthChecker};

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
