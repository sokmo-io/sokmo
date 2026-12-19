mod support;

use app::actions::health;
use app::models::{HealthCheck, Site, SiteStatus};
use laravel::model::update;
use laravel::testing::prelude::*;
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

    health::check_all(&checker).await?;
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
async fn only_the_last_sixty_checks_are_kept(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let checker = FakeHealthChecker::always(200);

    for _ in 0..62 {
        health::check_all(&checker).await?;
    }

    let ids = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .order_by(HealthCheck::id)
        .pluck(HealthCheck::id)
        .await?;
    assert_eq!(ids.len(), 60);
    assert_eq!(ids[59] - ids[0], 59);

    Ok(())
}
