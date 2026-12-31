//! A panel to look around in (`SOKMO_DEMO`): it opens by itself, and nothing can be changed.

use crate::support;

use app::models::{Server, Site, Team};
use app::seeders;
use app::services::remote::may_connect;
use laravel::testing::prelude::*;

const OFF: &str = "This is off in the demo. On your own Sokmo it works.";

fn demo() -> Application {
    app::testing::configure().with_env("SOKMO_DEMO", "true").create()
}

#[laravel::test(app = demo)]
async fn a_demo_opens_the_page_that_was_asked_for_without_a_sign_in(app: Application) {
    app.seed(seeders::demo).await;

    for (address, page) in [("/", "Overview"), ("/servers", "Servers/Index")] {
        app.get(address)
            .await
            .assert_ok()
            .assert_inertia()
            .component(page)
            .equals("demo", true)
            .equals("auth.user.email", "asyraf@example.com");
    }
}

#[laravel::test(app = demo)]
async fn nothing_can_be_changed_in_a_demo(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo).await;
    let opened = app.get("/").await;
    let site = Site::first_where(Site::domain.eq("shop.example.com"))
        .await?
        .or_abort(404)?;
    let team = Team::query().first().await?.or_abort(404)?;
    let address = format!("/sites/{}", site.public_id);

    app.delete(&address)
        .from(&address)
        .with_cookies_from(&opened)
        .await
        .assert_redirect_to(&address);
    app.post(format!("{address}/deploy"))
        .with_cookies_from(&opened)
        .await
        .assert_redirect();
    app.post("/logout").with_cookies_from(&opened).await.assert_redirect();
    app.post("/servers")
        .with_cookies_from(&opened)
        .json(serde_json::json!({ "name": "mine" }))
        .await
        .assert_status(403)
        .assert_json(serde_json::json!({ "message": OFF }));

    assert_eq!(Site::query().count().await?, 3);
    assert_eq!(Team::query().first().await?.or_abort(404)?.name, team.name);
    app.get("/").with_cookies_from(&opened).await.assert_ok();
    Ok(())
}

#[laravel::test(app = demo)]
async fn a_demo_reaches_no_server(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo).await;
    let server = Server::first_where(Server::name.eq("sg-prod-1")).await?.or_abort(404)?;

    assert!(may_connect(&server).is_err());
    Ok(())
}

#[laravel::test(app = demo)]
async fn a_panel_with_real_people_goes_on_asking_them_to_sign_in(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.get("/").await.assert_redirect_to("/login");
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/");
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("demo", false);
    Ok(())
}

#[laravel::test]
async fn without_the_setting_the_example_team_signs_in(app: Application) {
    app.seed(seeders::demo).await;

    app.get("/").await.assert_redirect_to("/login");
}
