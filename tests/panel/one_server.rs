use crate::support::{self, own_database};

use app::models::{Project, Server, ServerRole, ServerStatus, TeamRole, User};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

async fn sign_in(app: &Application, user: &User) -> TestResponse {
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
}

#[laravel::test]
async fn sign_in_opens_sites_and_the_root_still_shows_overview(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = support::server_with_site(&team, true).await?;
    let login = sign_in(&app, &owner).await;
    login.assert_redirect_to("/sites");
    app.get("/")
        .with_cookies_from(&login)
        .await
        .assert_inertia()
        .component("Overview");
    app.get("/sites")
        .with_cookies_from(&login)
        .await
        .assert_inertia()
        .equals("panel_server.id", server.public_id)
        .equals("panel_server.name", server.name)
        .equals("panel_server.status", "ready")
        .has("panel_server.marks");
    Ok(())
}

#[laravel::test]
async fn only_a_bare_root_leaves_the_sign_in_destination_open(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    support::server_with_site(&team, true).await?;
    let project = Project::resolve(team.id, None).await?;
    let filtered = format!("/?project={}", project.public_id);
    for (path, destination) in [
        ("/", "/sites"),
        ("/servers", "/servers"),
        (filtered.as_str(), filtered.as_str()),
    ] {
        let wanted = app.get(path).await;
        wanted.assert_redirect_to("/login");
        app.post("/login")
            .with_cookies_from(&wanted)
            .form([("email", owner.email.as_str()), ("password", "password")])
            .await
            .assert_redirect_to(destination)
            .assert_session_missing("url.intended");
    }
    Ok(())
}

#[laravel::test]
async fn a_viewer_can_follow_the_server_but_cannot_create_sites(app: Application) -> laravel::Result<()> {
    let (viewer, team) = support::member(TeamRole::Viewer).await?;
    let server = support::server_with_site(&team, true).await?;
    sign_in(&app, &viewer).await.assert_redirect_to("/sites");
    app.get("/sites")
        .acting_as(&viewer)
        .await
        .assert_inertia()
        .equals("panel_server.id", server.public_id);
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&viewer)
        .await
        .assert_ok();
    app.get("/sites/create").acting_as(&viewer).await.assert_forbidden();
    Ok(())
}

#[laravel::test]
async fn the_first_site_keeps_the_checklist(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    Server::factory().recycle(&team).create().runs_panel(true).await?;
    sign_in(&app, &owner).await.assert_redirect_to("/");
    app.get("/")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .component("Overview")
        .has("first_run.steps");
    Ok(())
}

#[laravel::test]
async fn another_machine_or_a_second_server_keeps_overview(app: Application) -> laravel::Result<()> {
    for local in [false, true] {
        let (owner, team) = support::owner().await?;
        support::server_with_site(&team, local).await?;
        if local {
            Server::factory()
                .recycle(&team)
                .create()
                .role(ServerRole::Database)
                .status(ServerStatus::Waiting)
                .await?;
        }
        sign_in(&app, &owner).await.assert_redirect_to("/");
        app.get("/")
            .acting_as(&owner)
            .await
            .assert_inertia()
            .component("Overview");
        app.get("/sites")
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("panel_server", json!(null));
    }
    Ok(())
}

fn landing_database() -> Application {
    own_database::app_at(&own_database::address("landing")).create()
}

#[laravel::test(app = landing_database)]
async fn a_failed_look_at_the_servers_does_not_stop_the_sign_in(app: Application) -> laravel::Result<()> {
    own_database::build(&app, "landing").await;
    let (owner, _) = support::owner().await?;
    laravel::db::query!("DROP TABLE sites CASCADE").statement().await?;
    sign_in(&app, &owner)
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&owner);
    Ok(())
}
