//! The example team that `db:seed fleet` adds.

use crate::support;

use app::models::{AccessToken, Project, Server, Site, Team, TokenScope, User};
use app::seeders;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_example_fleet_fills_one_new_team(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    seeders::fleet::load().await?;

    let owner = User::find_or_fail(owner.id).await?;
    let acme = Team::current(&owner).await?;
    assert_ne!(acme.id, team.id);
    assert_eq!(Server::in_project(acme.id, None).count().await?, 20);
    assert_eq!(Site::in_project(acme.id, None).count().await?, 400);
    assert_eq!(Project::for_team(acme.id).count().await?, 5);
    assert_eq!(Site::in_project(team.id, None).count().await?, 0);
    for page in [
        "/",
        "/sites",
        "/projects",
        "/notifications",
        "/connections",
        "/storage",
        "/backups",
    ] {
        app.get(page).acting_as(&owner).await.assert_ok();
    }
    assert!(seeders::fleet::load().await.is_err(), "a second run changes nothing");
    Ok(())
}

#[laravel::test]
async fn the_example_fleet_is_only_for_a_local_panel(_app: Application) -> laravel::Result<()> {
    support::owner().await?;
    let error = seeders::fleet().await.expect_err("tests do not run as local");
    assert!(error.to_string().contains("APP_ENV=local"));
    assert_eq!(Site::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn earlier_sites_do_not_change_the_example_fleet(_app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    AccessToken::issue(&owner, "Earlier", TokenScope::Read).await?;
    let (earlier, _) = support::site_with_releases(&team, 0).await?;
    if earlier.id % 5 == 0 {
        support::site_with_releases(&team, 0).await?;
    }
    seeders::fleet::load().await?;
    let owner = User::find_or_fail(owner.id).await?;
    let first = Site::in_project(owner.current_team_id, None)
        .filter(Site::php_extensions.is_not_null() & Site::repository.like("acme-clients/%"))
        .order_by(Site::id)
        .first_or_fail()
        .await?;
    assert_eq!(first.name, "grand-northern-hotel-conference");
    assert_eq!(first.php_version.as_deref(), Some("8.4"));

    let bot = AccessToken::query()
        .filter(AccessToken::team_id.eq(owner.current_team_id) & AccessToken::name.eq("Deploy bot"))
        .first_or_fail()
        .await?;
    let sites = bot.sites().get().await?;
    assert_eq!(sites.len(), 10);
    assert!(sites.iter().any(|site| site.name == "checkout-my"));
    Ok(())
}
