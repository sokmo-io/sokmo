use crate::support;
use crate::support::SignsIn as _;

use app::models::TeamRole;
use laravel::model::update;
use laravel::testing::prelude::*;

fn requiring_two_factor() -> Application {
    app::testing::configure()
        .with_env("SOKMO_REQUIRE_TWO_FACTOR", "true")
        .create()
}

#[laravel::test(app = requiring_two_factor)]
async fn owners_and_admins_without_two_factor_are_sent_to_turn_it_on(app: Application) -> laravel::Result<()> {
    for role in [TeamRole::Owner, TeamRole::Admin] {
        let (user, _) = support::member(role).await?;

        app.get("/")
            .acting_as(&user)
            .await
            .assert_redirect_to("/settings/security");
        app.get("/servers")
            .acting_as(&user)
            .await
            .assert_redirect_to("/settings/security");

        // The page that turns it on says why, and it and the way out still work.
        app.get("/settings/security")
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("two_factor.required", true)
            .etc();
        app.post("/logout").acting_as(&user).await.assert_redirect_to("/login");
    }

    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn owners_with_two_factor_and_other_roles_are_let_through(app: Application) -> laravel::Result<()> {
    let (mut owner, _) = support::member(TeamRole::Owner).await?;
    update!(owner {
        two_factor_secret: Some("JBSWY3DPEHPK3PXP"),
        two_factor_confirmed_at: Some(laravel::now()),
    })
    .await?;
    app.get("/").acting_as(&owner).await.assert_ok();

    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let (user, _) = support::member(role).await?;
        app.get("/").acting_as(&user).await.assert_ok();
    }

    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn owners_must_enable_two_factor_before_writing(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let path = format!("/sites/{}", site.public_id);
    app.post(format!("{path}/deploy"))
        .acting_as(&owner)
        .form([("sha", &releases[0].sha), ("live_sha", &releases[1].sha)])
        .await
        .assert_redirect_to("/settings/security");
    app.post(format!("{path}/environment"))
        .signed_in_as(&owner)
        .form([("key", "APP_DEBUG"), ("value", "true")])
        .await
        .assert_redirect_to("/settings/security");
    app.post("/agents/tokens")
        .acting_as(&owner)
        .form([("name", "reader"), ("scope", "read")])
        .await
        .assert_redirect_to("/settings/security");
    app.assert_database_empty("deployments").await;
    app.assert_database_empty("access_tokens").await;
    let saved = app::models::Site::find_or_fail(site.id).await?;
    assert!(saved.environment.is_none());
    assert_eq!(saved.current_release_id, site.current_release_id);
    assert_eq!(saved.updated_at, site.updated_at);
    queue.assert_nothing_pushed();
    Ok(())
}
