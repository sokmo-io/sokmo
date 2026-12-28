use crate::support;

use app::models::{Membership, Team, TeamRole, User};
use laravel::model::joined;
use laravel::testing::prelude::*;

/// Adds `user` to `team` with `role`.
async fn join(user: &User, team: &Team, role: TeamRole) -> laravel::Result<()> {
    user.teams().attach((team.id, joined!(Membership { role }))).await?;

    Ok(())
}

#[laravel::test]
async fn every_page_lists_the_users_teams_with_their_role(app: Application) -> laravel::Result<()> {
    let (user, own) = support::owner().await?;
    let other = Team::factory().create().await?;
    // A team the user is not in stays off the list.
    Team::factory().create().await?;
    join(&user, &other, TeamRole::Viewer).await?;

    let mut expected = vec![
        json!({ "id": own.public_id, "name": own.name, "role": "owner" }),
        json!({ "id": other.public_id, "name": other.name, "role": "viewer" }),
    ];
    expected.sort_by_key(|team| {
        (
            team["name"].as_str().unwrap_or_default().to_owned(),
            team["id"].as_str().unwrap_or_default().to_owned(),
        )
    });

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Overview")
        .equals("teams", json!(expected))
        .equals("team.id", own.public_id);

    Ok(())
}

#[laravel::test]
async fn members_switch_to_another_of_their_teams(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let other = Team::factory().create().await?;
    join(&user, &other, TeamRole::Deployer).await?;

    app.post(format!("/teams/{}/switch", other.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/");

    assert_eq!(User::find_or_fail(user.id).await?.current_team_id, other.id);

    app.get("/")
        .acting_as(&User::find_or_fail(user.id).await?)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("team.id", other.public_id)
        .equals("team.name", other.name.as_str());

    Ok(())
}

#[laravel::test]
async fn a_team_the_user_is_not_in_is_not_found(app: Application) -> laravel::Result<()> {
    let (user, own) = support::owner().await?;
    let (_, stranger) = support::owner().await?;

    app.post(format!("/teams/{}/switch", stranger.public_id))
        .acting_as(&user)
        .await
        .assert_not_found();

    assert_eq!(User::find_or_fail(user.id).await?.current_team_id, own.id);

    Ok(())
}

#[laravel::test]
async fn guests_cannot_switch_or_create_teams(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;

    app.post(format!("/teams/{}/switch", team.public_id))
        .await
        .assert_redirect_to("/login");
    app.post("/teams")
        .form([("name", "Sneaky")])
        .await
        .assert_redirect_to("/login");

    app.assert_database_missing("teams", json!({ "name": "Sneaky" })).await;

    Ok(())
}

#[laravel::test]
async fn a_new_team_makes_its_creator_the_owner_and_switches_to_it(app: Application) -> laravel::Result<()> {
    let (user, own) = support::member(TeamRole::Viewer).await?;

    app.post("/teams")
        .acting_as(&user)
        .form([("name", "  Acme Ops  ")])
        .await
        .assert_redirect_to("/");

    let team = Team::first_where(Team::name.eq("Acme Ops")).await?.or_abort(404)?;
    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.current_team_id, team.id);
    assert_eq!(app::models::Project::resolve(team.id, None).await?.name, "Default");
    let membership = user.teams().joined().find(team.id).await?.or_abort(404)?;
    assert_eq!(membership.join.role, TeamRole::Owner);
    assert!(user.teams().joined().find(own.id).await?.is_some());
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": team.id, "action": "team.create", "target": "Acme Ops" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn a_team_needs_a_name(app: Application) -> laravel::Result<()> {
    let (user, own) = support::owner().await?;

    for name in ["", "   ", &"x".repeat(101)] {
        app.post("/teams")
            .acting_as(&user)
            .form([("name", name)])
            .await
            .assert_invalid(&["name"]);
    }

    app.assert_database_count("teams", 1).await;
    assert_eq!(User::find_or_fail(user.id).await?.current_team_id, own.id);

    Ok(())
}

#[laravel::test]
async fn a_link_to_another_team_waits_for_the_member_to_switch(app: Application) -> laravel::Result<()> {
    use app::models::{DeploymentStatus, Server, StatusPage};
    use laravel::model::create;

    let (user, own) = support::owner().await?;
    let (_, other) = support::owner().await?;
    join(&user, &other, TeamRole::Deployer).await?;
    let (site, releases) = support::site_with_releases(&other, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let deploy = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    let status = create!(StatusPage {
        team_id: other.id,
        name: "Shop",
        slug: "shop",
    })
    .await?;
    let link = format!("/sites/{}/logs?source=scheduler", site.public_id);

    for path in [
        link.clone(),
        format!("/servers/{}", server.public_id),
        format!("/deployments/{}", deploy.public_id),
        format!("/sites/{}/backups", site.public_id),
        format!("/servers/{}/backups", server.public_id),
        format!("/status-pages/{}?tell={}", status.public_id, site.public_id),
    ] {
        app.get(&path)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .component("Error")
            .equals("team.id", own.public_id)
            .equals("other_team", json!({"id": other.public_id, "name": other.name}))
            .missing("site")
            .missing("server")
            .missing("deployment")
            .missing("incidents");
    }
    assert_eq!(User::find_or_fail(user.id).await?.current_team_id, own.id);

    let rollback = format!("/sites/{}/rollback", site.public_id);
    app.get(&rollback).acting_as(&user).await.assert_not_found();
    app.post(&rollback)
        .acting_as(&user)
        .form([("sha", "abc")])
        .await
        .assert_not_found();
    app.get(&link)
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_not_found();

    app.post(format!("/teams/{}/switch", other.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/");
    let switched = User::find_or_fail(user.id).await?;
    app.get(&link)
        .acting_as(&switched)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Show")
        .equals("team.id", other.public_id)
        .equals("tab", "logs");
    Ok(())
}
