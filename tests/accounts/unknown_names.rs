//! A role or a scope that only a newer panel knows, after an update went back. It allows nothing, and every page
//! opens for the others.

use crate::support;

use crate::support::SignsIn as _;
use app::models::{
    AccessToken, OAuthClient, OAuthGrant, OAuthToken, Server, SshKey, Team, TeamInvitation, TeamRole, TokenScope, User,
};
use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv dev@laptop";

async fn joins(team: &Team, role: TeamRole) -> laravel::Result<User> {
    let user = User::factory().create().current_team_id(team.id).await?;
    let row = laravel::model::joined!(app::models::Membership { role });
    user.teams().attach((team.id, row)).await?;
    Ok(user)
}

/// Gives the person a role that no version has.
async fn unknown_role(user: &User, team: &Team) -> laravel::Result<()> {
    let (user, team) = (i64::try_from(user.id)?, i64::try_from(team.id)?);
    db::query!("UPDATE team_user SET role = 'new_role' WHERE user_id = {user} AND team_id = {team}")
        .update()
        .await?;
    Ok(())
}

async fn unknown_scope(token: &AccessToken) -> laravel::Result<()> {
    let id = i64::try_from(token.id)?;
    db::query!("UPDATE access_tokens SET scope = 'new_scope' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

async fn call(app: &Application, token: &str, tool: &str) -> TestResponse {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {}}});
    app.post("/mcp")
        .token(token)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(body.to_string())
        .await
}

#[laravel::test]
async fn the_team_page_opens_and_nobody_changes_an_unfamiliar_role(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let person = joins(&team, TeamRole::Deployer).await?;
    let id: Uuid = person.teams().joined().find(team.id).await?.unwrap().join.public_id;
    unknown_role(&person, &team).await?;
    let invitation = create!(TeamInvitation {
        team_id: team.id,
        invited_by_id: owner.id,
        email: "new@example.com",
        role: TeamRole::Viewer,
        token_hash: TeamInvitation::digest("link"),
        expires_at: laravel::now().plus(1.day()).timestamp(),
    })
    .await?;
    let row = i64::try_from(invitation.id)?;
    db::query!("UPDATE team_invitations SET role = 'new_role' WHERE id = {row}")
        .update()
        .await?;

    let page = app.get("/settings/team").signed_in_as(&owner).await;
    let props = json!(page.assert_inertia().page().props);
    let members = props["members"].as_array().unwrap();
    let shown = members.iter().find(|member| member["id"] == json!(id)).unwrap();
    assert_eq!(
        (&shown["role"], &shown["can_manage"]),
        (&json!("unknown"), &json!(false))
    );
    let shown = &props["invitations"][0];
    assert_eq!(
        (&shown["role"], &shown["can_manage"]),
        (&json!("unknown"), &json!(false))
    );
    assert_eq!(
        props["grantable_roles"],
        json!(["owner", "admin", "deployer", "viewer"])
    );

    let member = format!("/settings/team/members/{id}");
    let change = app.put(&member).signed_in_as(&owner).json(json!({"role": "viewer"}));
    change.await.assert_forbidden();
    app.delete(&member)
        .signed_in_as(&owner)
        .json(json!({}))
        .await
        .assert_forbidden();
    let cancel = app.delete(format!("/settings/team/invitations/{}", invitation.public_id));
    cancel.signed_in_as(&owner).json(json!({})).await.assert_forbidden();
    let again = json!({"email": "new@example.com", "role": "viewer"});
    let invite = app.post("/settings/team/invitations").signed_in_as(&owner).json(again);
    invite.await.assert_invalid(&["email"]);
    assert!(TeamInvitation::open(&TeamInvitation::digest("link")).await?.is_none());
    let other = app::actions::team_invitations::invite(&owner, team.id, "viewer@example.com", TeamRole::Viewer).await?;
    let open = async |invite: &TeamInvitation| {
        let response = app
            .get("/invitation")
            .with_session(json!({"team_invitation":invite.token_hash}))
            .await;
        json!(response.assert_ok().assert_inertia().page().props)
    };
    assert_eq!(open(&invitation).await["invitation"], json!(null));
    assert_eq!(open(&other.invitation).await["invitation"]["role"], "viewer");
    app.assert_database_has("team_user", json!({"user_id": person.id, "role": "new_role"}))
        .await;
    app.assert_database_has("team_invitations", json!({"id": invitation.id, "role": "new_role"}))
        .await;

    // The word that the pages show for it is no role that somebody can give.
    let known = joins(&team, TeamRole::Viewer).await?;
    let id = known.teams().joined().find(team.id).await?.unwrap().join.public_id;
    for role in ["unknown", "new_role"] {
        let change = app.put(format!("/settings/team/members/{id}")).signed_in_as(&owner);
        change.json(json!({"role": role})).await.assert_invalid(&["role"]);
        let invite = app.post("/settings/team/invitations").signed_in_as(&owner);
        let other = json!({"email": "other@example.com", "role": role});
        invite.json(other).await.assert_invalid(&["role"]);
    }
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_role_allows_nothing(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let person = joins(&team, TeamRole::Owner).await?;
    let token = AccessToken::issue(&person, "laptop", TokenScope::Read).await?;
    call(&app, &token.plain_text, "list_sites").await.assert_ok();
    unknown_role(&person, &team).await?;

    for path in [
        "/".to_owned(),
        "/sites".to_owned(),
        "/servers".to_owned(),
        "/search".to_owned(),
        "/audit".to_owned(),
        "/backups".to_owned(),
        "/notifications".to_owned(),
        "/agents".to_owned(),
        "/settings/team".to_owned(),
        "/settings/about".to_owned(),
        format!("/sites/{}", site.public_id),
        format!("/servers/{}", server.public_id),
    ] {
        app.get(&path)
            .signed_in_as(&person)
            .await
            .assert_redirect_to("/no-team");
        let asked = app
            .get(&path)
            .header("accept", "application/json")
            .signed_in_as(&person);
        asked.await.assert_forbidden();
    }
    let deploy = app.post(format!("/sites/{}/deploy", site.public_id));
    deploy.signed_in_as(&person).json(json!({})).await.assert_forbidden();
    app.delete("/settings/team/membership")
        .signed_in_as(&person)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.get("/no-team")
        .signed_in_as(&person)
        .await
        .assert_inertia()
        .component("Auth/NoTeam")
        .equals("unknown_role", true)
        .equals("team", json!(null))
        .equals("fleet.counts.sites_up", 0);
    call(&app, &token.plain_text, "list_sites").await.assert_status(401);
    app.assert_database_has("team_user", json!({"user_id": person.id, "role": "new_role"}))
        .await;

    // Nor does somebody else let them in to the server.
    let owner = joins(&team, TeamRole::Owner).await?;
    let key = create!(SshKey {
        user_id: person.id,
        name: "laptop",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;
    let grant = app
        .post(format!("/sites/{}/ssh-keys", site.public_id))
        .signed_in_as(&owner);
    grant
        .json(json!({"ssh_key": key.public_id}))
        .await
        .assert_invalid(&["ssh_key"]);
    app.assert_database_count("site_ssh_keys", 0).await;
    Ok(())
}

#[laravel::test]
async fn somebody_with_an_unfamiliar_role_works_in_their_other_team(app: Application) -> laravel::Result<()> {
    let (person, own) = support::owner().await?;
    let (_, team) = support::owner().await?;
    let row = laravel::model::joined!(app::models::Membership { role: TeamRole::Admin });
    person.teams().attach((team.id, row)).await?;
    unknown_role(&person, &team).await?;

    app.get("/").signed_in_as(&person).await.assert_ok();
    let switch = app
        .post(format!("/teams/{}/switch", team.public_id))
        .signed_in_as(&person);
    switch.json(json!({})).await.assert_not_found();

    let id = i64::try_from(person.id)?;
    let there = i64::try_from(team.id)?;
    db::query!("UPDATE users SET current_team_id = {there} WHERE id = {id}")
        .update()
        .await?;
    let person = User::find_or_fail(person.id).await?;
    app.get("/").signed_in_as(&person).await.assert_redirect_to("/");
    assert_eq!(User::find_or_fail(person.id).await?.current_team_id, own.id);
    Ok(())
}

#[laravel::test]
async fn agents_see_the_members_and_an_unfamiliar_scope_opens_nothing(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let person = joins(&team, TeamRole::Viewer).await?;
    unknown_role(&person, &team).await?;
    let good = AccessToken::issue(&owner, "good", TokenScope::Read).await?;
    let odd = AccessToken::issue(&owner, "odd", TokenScope::Admin).await?;
    unknown_scope(&odd.token).await?;

    let list = call(&app, &good.plain_text, "list_members").await.assert_ok().json();
    let members = list["result"]["structuredContent"]["members"]
        .as_array()
        .unwrap()
        .clone();
    assert!(members.iter().any(|member| member["role"] == "unknown"), "{list}");
    for tool in ["list_sites", "list_members", "create_connect_command"] {
        call(&app, &odd.plain_text, tool).await.assert_status(401);
    }

    let page = app.get("/agents").signed_in_as(&owner).await;
    let tokens = json!(page.assert_inertia().page().props)["tokens"].clone();
    let scopes: Vec<_> = tokens
        .as_array()
        .unwrap()
        .iter()
        .map(|token| token["scope"].clone())
        .collect();
    assert_eq!(scopes, [json!("unknown"), json!("read")]);
    app.assert_database_has(
        "access_tokens",
        json!({"id": odd.token.id, "scope": "new_scope", "last_used_at": null}),
    )
    .await;
    for scope in ["unknown", "new_scope"] {
        let make = app.post("/agents/tokens").signed_in_as(&owner);
        make.json(json!({"name": "x", "scope": scope}))
            .await
            .assert_invalid(&["scope"]);
    }
    // A person can still take it away.
    let revoke = app.delete(format!("/agents/tokens/{}", odd.token.public_id));
    revoke.signed_in_as(&owner).json(json!({})).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn an_app_with_an_unfamiliar_scope_waits_for_the_newer_panel(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let client = create!(OAuthClient {
        client_id: "dcr_test",
        kind: "dcr",
        name: "Editor",
        redirect_uris: json!(["http://localhost/callback"]),
    })
    .await?;
    let grant = create!(OAuthGrant {
        client_id: client.id,
        user_id: owner.id,
        team_id: team.id,
        scope: TokenScope::Admin,
        resource: app::actions::oauth::resource(),
    })
    .await?;
    for kind in ["access", "refresh"] {
        create!(OAuthToken {
            hash: AccessToken::hash(kind),
            grant_id: grant.id,
            kind,
            expires_at: laravel::now().plus(1.hour()).timestamp(),
        })
        .await?;
    }
    call(&app, "access", "list_sites").await.assert_ok();
    let id = i64::try_from(grant.id)?;
    db::query!("UPDATE oauth_grants SET scope = 'new_scope' WHERE id = {id}")
        .update()
        .await?;

    call(&app, "access", "list_sites").await.assert_status(401);
    for scope in [None, Some("read")] {
        let mut data = json!({"grant_type": "refresh_token", "client_id": "dcr_test", "refresh_token": "refresh"});
        if let Some(scope) = scope {
            data["scope"] = json!(scope);
        }
        let answer = app.post("/oauth/token").form(data).await;
        answer.assert_status(400).assert_json_path("error", "invalid_scope");
    }
    app.assert_database_count("oauth_tokens", 2).await;
    app.assert_database_has(
        "oauth_tokens",
        json!({"grant_id": grant.id, "kind": "refresh", "revoked_at": null}),
    )
    .await;
    app.assert_database_has(
        "oauth_grants",
        json!({"id": grant.id, "scope": "new_scope", "revoked_at": null}),
    )
    .await;
    app.get("/agents")
        .signed_in_as(&owner)
        .await
        .assert_inertia()
        .equals("grants.0.scope", "unknown")
        .equals("grants.0.examples", json!([]));
    Ok(())
}

#[laravel::test]
async fn an_app_gets_no_code_for_an_unfamiliar_scope(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let client = create!(OAuthClient {
        client_id: "dcr_test",
        kind: "dcr",
        name: "Editor",
        redirect_uris: json!(["http://localhost/callback"]),
    })
    .await?;
    let grant = create!(OAuthGrant {
        client_id: client.id,
        user_id: owner.id,
        team_id: team.id,
        scope: TokenScope::Read,
        resource: app::actions::oauth::resource(),
    })
    .await?;
    let id = i64::try_from(grant.id)?;
    db::query!("UPDATE oauth_grants SET scope = 'new_scope' WHERE id = {id}")
        .update()
        .await?;
    let session = json!({"oauth": {"allowed": {
        "nonce": "once", "user_id": owner.id, "grant_id": grant.id, "state": "mark",
        "redirect_uri": "http://localhost/callback", "code_challenge": "challenge",
    }}});
    let page = app
        .get("/oauth/allowed")
        .acting_as(&owner)
        .with_session(session.clone());
    page.await.assert_inertia().equals("app.scope", "unknown");
    let go_on = app.post("/oauth/allowed").acting_as(&owner).with_session(session);
    go_on
        .form([("nonce", "once")])
        .await
        .assert_redirect_contains("error=invalid_scope")
        .assert_redirect_contains("state=mark");
    app.assert_database_empty("oauth_codes").await;
    Ok(())
}

#[laravel::test]
async fn provisioning_still_finds_the_owner_beside_an_unfamiliar_role(app: Application) -> laravel::Result<()> {
    use sokmo_engine::FakeResponse;

    let (owner, team) = support::owner().await?;
    let person = joins(&team, TeamRole::Owner).await?;
    unknown_role(&person, &team).await?;
    let server = Server::factory().recycle(&team).provisioning(3).create().await?;
    let fingerprint = app::services::ssh_keys::fingerprint(KEY).unwrap();
    create!(SshKey {
        user_id: owner.id,
        name: "Personal",
        public_key: KEY,
        fingerprint: &fingerprint,
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "provision.connect",
        FakeResponse::ok()
            .stdout(format!("sokmo:root-key {fingerprint}"))
            .stdout(format!("sokmo:signed-in {fingerprint}")),
    );
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );

    app.job(app::jobs::ProvisionServer::new(server.clone()))
        .await
        .assert_succeeded();
    assert_eq!(
        Server::find_or_fail(server.id).await?.status,
        app::models::ServerStatus::Ready
    );
    app.assert_database_has(
        "team_user",
        json!({"team_id": team.id, "user_id": person.id, "role": "new_role"}),
    )
    .await;
    Ok(())
}
