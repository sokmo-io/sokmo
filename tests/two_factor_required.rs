mod support;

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
