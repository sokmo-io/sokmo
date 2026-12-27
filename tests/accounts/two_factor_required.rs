use crate::support;
use crate::support::SignsIn as _;

use crate::two_factor::{code_for, now};
use app::models::{TeamRole, User};
use laravel::model::update;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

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
            .component("Auth/SecondFactor")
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

/// What the Security page says it goes on to, in this browser.
async fn next(app: &Application, user: &User, browser: &TestResponse) -> (TestResponse, serde_json::Value) {
    let page = app
        .get("/settings/security")
        .acting_as(user)
        .with_cookies_from(browser)
        .await;
    let next = page.assert_ok().assert_inertia().page().props["two_factor"]["next"].clone();
    (page, next)
}

#[laravel::test(app = requiring_two_factor)]
async fn the_page_they_came_for_opens_once_after_an_authenticator_app(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let asked = app
        .get("/github?organization=acme")
        .acting_as(&user)
        .header("accept", "text/html")
        .await;
    asked.assert_redirect_to("/settings/security");
    let (_, wanted) = next(&app, &user, &asked).await;
    assert_eq!(wanted, json!("/github?organization=acme"));

    // The logo, what a page loads by itself, and a form do not take its place.
    app.get("/").acting_as(&user).with_cookies_from(&asked).await;
    app.get("/servers")
        .acting_as(&user)
        .with_cookies_from(&asked)
        .header("accept", "text/event-stream")
        .await;
    app.get("/servers")
        .acting_as(&user)
        .with_cookies_from(&asked)
        .header("accept", "text/html")
        .header("purpose", "prefetch")
        .await;
    app.post("/agents/tokens")
        .acting_as(&user)
        .with_cookies_from(&asked)
        .form([("name", "reader"), ("scope", "read")])
        .await
        .assert_redirect_to("/settings/security");
    assert_eq!(next(&app, &user, &asked).await.1, wanted);

    let setup = app
        .post("/settings/two-factor")
        .signed_in_as(&user)
        .with_cookies_from(&asked)
        .await;
    let user = User::find_or_fail(user.id).await?;
    let secret = user.two_factor_secret.clone().or_abort(500)?;
    let code = code_for(&secret, now());
    let confirmed = app
        .post("/settings/two-factor/confirm")
        .acting_as(&user)
        .with_cookies_from(&setup)
        .form([("code", code.as_str())])
        .await;
    confirmed.assert_redirect_to("/settings/security");

    // The codes come first, on the same page that says where to go on.
    let user = User::find_or_fail(user.id).await?;
    let (page, wanted) = next(&app, &user, &confirmed).await;
    assert_eq!(wanted, json!("/github?organization=acme"));
    let shown = page.assert_inertia();
    assert!(shown.page().flash.contains_key("recovery_codes"));
    shown.component("Auth/SecondFactor").etc();
    let (later, wanted) = next(&app, &user, &page).await;
    assert_eq!(wanted, json!(null));
    later.assert_inertia().component("Settings/Security").etc();
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn only_their_own_page_of_the_panel_is_kept(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    // Nobody asked for a page, as right after the first account.
    let fresh = app.get("/settings/security").acting_as(&user).await;
    assert_eq!(next(&app, &user, &fresh).await.1, json!("/"));

    for kept in [
        json!([user.id, "//example.com"]),
        json!([user.id, "https://example.com"]),
        json!([user.id, "/\\example.com"]),
        json!([user.id + 1, "/github"]),
    ] {
        let page = app
            .get("/settings/security")
            .acting_as(&user)
            .with_session(json!({ "second_factor_wanted": kept }))
            .await;
        let shown = page.assert_ok().assert_inertia();
        assert_eq!(shown.page().props["two_factor"]["next"], json!("/"), "{kept}");
    }

    // Whoever does not have to add one sees the page as it always was.
    let (viewer, _) = support::member(TeamRole::Viewer).await?;
    let page = app.get("/settings/security").acting_as(&viewer).await;
    page.assert_ok().assert_inertia().component("Settings/Security").etc();
    assert_eq!(next(&app, &viewer, &page).await.1, json!(null));
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn a_refused_code_says_why_after_a_detour(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let started = app.post("/settings/two-factor").signed_in_as(&user).await;
    // Too short to be right by chance. The browser names no page, so it goes back to the first one.
    let refused = app
        .post("/settings/two-factor/confirm")
        .signed_in_as(&user)
        .with_cookies_from(&started)
        .form([("code", "12")])
        .await;
    refused.assert_redirect_to("/");
    let sent_on = app.get("/").acting_as(&user).with_cookies_from(&refused).await;
    sent_on.assert_redirect_to("/settings/security");
    let page = app
        .get("/settings/security")
        .acting_as(&user)
        .with_cookies_from(&sent_on)
        .await;
    let shown = page.assert_ok().assert_inertia();
    assert!(shown.page().props["errors"]["code"].is_string());
    Ok(())
}
