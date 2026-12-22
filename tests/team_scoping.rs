mod support;

use app::models::{AccessToken, Deployment, Server, Site, Team, TeamRole, TokenScope, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use support::SignsIn as _;

#[laravel::test]
async fn another_teams_records_are_not_found(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, _) = support::owner().await?;
    let (other_owner, other_team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&other_team, 2).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let deployment = Deployment::factory()
        .recycle(&other_team)
        .recycle(&site)
        .recycle(&releases[0])
        .create()
        .status(app::models::DeploymentStatus::Succeeded)
        .await?;
    let token = AccessToken::issue(&other_owner, "Their agent", TokenScope::Admin)
        .await?
        .token;

    for path in [
        format!("/servers/{}", server.public_id),
        format!("/sites/{}", site.public_id),
        format!("/deployments/{}", deployment.public_id),
    ] {
        app.get(&path).acting_as(&user).await.assert_not_found();
        app.get(&path).acting_as(&other_owner).await.assert_ok();
    }

    let url = format!("/sites/{}", site.public_id);
    let env = format!("{url}/environment");
    app.get(&env).acting_as(&user).await.assert_not_found();
    app.get(&env)
        .acting_as(&other_owner)
        .await
        .assert_redirect_to(format!("{url}?tab=environment"));
    let rollback = [
        ("release_id", releases[0].id.to_string()),
        ("sha", releases[0].sha.clone()),
        ("live_id", releases[1].id.to_string()),
    ];
    app.post(format!("{url}/rollback"))
        .acting_as(&user)
        .form(&rollback)
        .await
        .assert_not_found();
    let change = [("key", "APP_DEBUG"), ("value", "true")];
    app.post(&env).acting_as(&user).form(change).await.assert_not_found();
    let revoke = format!("/agents/tokens/{}", token.public_id);
    app.delete(&revoke).acting_as(&user).await.assert_not_found();

    queue.assert_nothing_pushed();
    app.assert_database_count("deployments", 1).await;
    app.assert_model_exists(&token).await;
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.environment.is_none());
    assert_eq!(saved.current_release_id, site.current_release_id);
    assert_eq!(saved.status, site.status);
    assert_eq!(Deployment::find_or_fail(deployment.id).await?.status, deployment.status);

    app.post(&env)
        .acting_as(&other_owner)
        .from(&url)
        .form(change)
        .await
        .assert_redirect_to(&url);
    let mut saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.environment.as_deref().unwrap(), "APP_DEBUG=true\n");
    // A rollback waits until the server has the new values.
    update!(saved {
        environment_pending_at: None
    })
    .await?;
    app.delete(&revoke)
        .acting_as(&other_owner)
        .await
        .assert_redirect_to("/agents");
    app.assert_model_missing(&token).await;
    app.post(format!("{url}/rollback"))
        .acting_as(&other_owner)
        .form(rollback)
        .await
        .assert_redirect();
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);
    app.assert_database_has(
        "deployments",
        json!({"site_id":site.id,"release_id":releases[0].id,"status":"queued"}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn only_the_sites_team_can_deploy_its_release(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let url = format!("/sites/{}/deploy", site.public_id);
    let form = [("sha", &releases[0].sha), ("live_sha", &releases[1].sha)];
    app.post(&url).acting_as(&other).form(form).await.assert_not_found();
    queue.assert_nothing_pushed();
    app.assert_database_empty("deployments").await;
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.status, site.status);
    assert_eq!(saved.current_release_id, site.current_release_id);
    app.post(&url).acting_as(&owner).form(form).await.assert_redirect();
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);
    app.assert_database_has(
        "deployments",
        json!({"site_id":site.id,"release_id":releases[0].id,"status":"queued"}),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn lists_show_only_the_current_teams_records(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (_, other_team) = support::owner().await?;
    let mine = Site::factory().recycle(&team).create().await?;
    Site::factory().recycle(&other_team).create().await?;

    app.get("/sites")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Index")
        .has_count("sites", 1)
        .equals("sites.0.domain", mine.domain.as_str());

    app.get("/servers")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Index")
        .has_count("servers", 1)
        .equals("servers.0.id", support::server_public_id(mine.server_id).await?);

    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("servers", 1)
        .equals("servers.0.id", support::server_public_id(mine.server_id).await?);

    Ok(())
}

#[laravel::test]
async fn a_user_who_left_the_team_sees_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let team = Team::find_or_fail(user.current_team_id).await?;
    let site = Site::factory().recycle(&team).create().await?;

    for page in ["/sites".to_owned(), format!("/sites/{}", site.public_id)] {
        app.get(&page).acting_as(&user).await.assert_redirect_to("/no-team");
    }

    Ok(())
}

#[laravel::test]
async fn viewers_can_look_but_not_deploy(app: Application) -> laravel::Result<()> {
    let (viewer, team) = support::member(TeamRole::Viewer).await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;

    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&viewer)
        .await
        .assert_ok();
    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    app.post("/servers")
        .acting_as(&viewer)
        .form([
            ("name", "sg-prod-3"),
            ("ip_address", "203.0.113.30"),
            ("provider", "custom"),
        ])
        .await
        .assert_forbidden();
    app.post("/agents/tokens")
        .signed_in_as(&viewer)
        .form([("name", "Claude Code"), ("scope", "admin")])
        .await
        .assert_forbidden();

    app.assert_database_empty("deployments").await;
    app.assert_database_count("servers", 1).await;
    app.assert_database_empty("access_tokens").await;

    Ok(())
}

#[laravel::test]
async fn navigation_and_site_actions_follow_the_current_role(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for role in [TeamRole::Viewer, TeamRole::Deployer, TeamRole::Admin, TeamRole::Owner] {
        let (user, team) = support::member(role).await?;
        let (site, releases) = support::site_with_releases(&team, 1).await?;
        let server = Server::find_or_fail(site.server_id).await?;
        let url = format!("/sites/{}", site.public_id);
        let server_url = format!("/servers/{}", server.public_id);
        for page in [
            "/",
            "/sites",
            "/servers",
            "/audit",
            "/connections",
            "/agents",
            "/settings/profile",
            "/settings/security",
            "/settings/ssh-keys",
            "/settings/team",
            "/storage",
            "/notifications",
        ] {
            app.get(page).acting_as(&user).await.assert_ok();
        }
        app.get("/settings/about")
            .acting_as(&user)
            .await
            .assert_inertia()
            .component("Settings/About")
            .equals("panel_version", env!("CARGO_PKG_VERSION"));
        app.get(&url)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("can_manage", role.can_manage())
            .equals("can_deploy", role.can_deploy());
        app.get(&server_url)
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("can_manage", role.can_manage());
        for page in ["/github", "/servers/create", "/sites/create"] {
            app.get(page)
                .acting_as(&user)
                .await
                .assert_status(if role.can_manage() { 200 } else { 403 });
        }
        if !role.can_manage() {
            app.post(format!("{url}/environment"))
                .acting_as(&user)
                .form([("key", "APP_DEBUG"), ("value", "true")])
                .await
                .assert_forbidden();
            app.put(&server_url)
                .acting_as(&user)
                .form([("name", "draft"), ("ip_address", "192.0.2.4"), ("ssh_port", "22")])
                .await
                .assert_forbidden();
            app.post(format!("{server_url}/provision"))
                .acting_as(&user)
                .form([("console_access", "1")])
                .await
                .assert_forbidden();
        }
        app.get(format!("{url}/deploy"))
            .acting_as(&user)
            .await
            .assert_status(if role.can_deploy() { 200 } else { 403 });
        let response = app
            .post(format!("{url}/deploy"))
            .acting_as(&user)
            .form([("sha", &releases[0].sha), ("live_sha", &releases[0].sha)])
            .await;
        if role.can_deploy() {
            response.assert_redirect();
            let deployment = site.deployments().first_or_fail().await?;
            app.get(format!("/deployments/{}", deployment.public_id))
                .acting_as(&user)
                .await
                .assert_inertia()
                .equals("can_deploy", true);
        } else {
            response.assert_forbidden();
            app.post(format!("{url}/restart"))
                .acting_as(&user)
                .await
                .assert_forbidden();
            app.post(format!("{url}/rollback"))
                .acting_as(&user)
                .await
                .assert_forbidden();
        }
    }
    Ok(())
}
