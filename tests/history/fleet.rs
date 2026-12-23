//! The example team that `db:seed fleet` adds.

use crate::support;

use app::models::{Project, Server, Site, Team, User};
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
