mod support;

use app::actions::team_members;
use app::jobs::SyncSiteKeys;
use app::models::{
    AccessToken, AuditLog, Membership, Server, Site, SiteSshKey, SshKey, Team, TeamInvitation, TeamRole, TokenScope,
    User,
};
use laravel::model::{create, joined, update};
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use support::SignsIn as _;

const TEAM: &str = "/settings/team";
const LEAVE: &str = "/settings/team/membership";
const ROLES: [TeamRole; 4] = [TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer];
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv dev@laptop";

async fn joins(team: &Team, role: TeamRole) -> laravel::Result<User> {
    let user = User::factory().create().current_team_id(team.id).await?;
    user.teams().attach((team.id, joined!(Membership { role }))).await?;
    Ok(user)
}

async fn membership(user: &User, team: &Team) -> laravel::Result<Option<Membership>> {
    Ok(user.teams().joined().find(team.id).await?.map(|found| found.join))
}

async fn role(user: &User, team: &Team) -> laravel::Result<Option<TeamRole>> {
    Ok(membership(user, team).await?.map(|membership| membership.role))
}

async fn id(user: &User, team: &Team) -> laravel::Result<Uuid> {
    Ok(membership(user, team).await?.unwrap().public_id)
}

async fn url(user: &User, team: &Team) -> laravel::Result<String> {
    Ok(format!("{TEAM}/members/{}", id(user, team).await?))
}

async fn change(app: &Application, by: &User, url: &str, role: TeamRole) -> TestResponse {
    app.put(url)
        .signed_in_as(by)
        .json(json!({ "role": role.as_str() }))
        .await
}

async fn call(app: &Application, token: &str, tool: &str) -> TestResponse {
    app.post("/mcp")
        .token(token)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": {} } })
                .to_string(),
        )
        .await
}

/// Who may do it, from the brief: owners everything, admins only with deployers and viewers.
fn may(mine: TeamRole, other: TeamRole) -> bool {
    mine == TeamRole::Owner || (mine == TeamRole::Admin && matches!(other, TeamRole::Deployer | TeamRole::Viewer))
}

#[laravel::test]
async fn each_role_changes_and_removes_only_whom_it_may(app: Application) -> laravel::Result<()> {
    // Two owners, so the rule about the last one stays out of the way.
    let (_, team) = support::owner().await?;
    for mine in ROLES {
        let actor = joins(&team, mine).await?;
        for old in ROLES {
            let member = joins(&team, old).await?;
            let url = url(&member, &team).await?;
            for new in ROLES {
                let before = role(&member, &team).await?.unwrap();
                let response = change(&app, &actor, &url, new).await;
                if may(mine, before) && may(mine, new) {
                    response.assert_redirect_to(TEAM);
                    assert_eq!(role(&member, &team).await?, Some(new));
                } else {
                    response.assert_forbidden();
                    assert_eq!(role(&member, &team).await?, Some(before));
                }
            }
            let now = role(&member, &team).await?.unwrap();
            let response = app.delete(&url).signed_in_as(&actor).await;
            if may(mine, now) {
                response.assert_redirect_to(TEAM);
                assert_eq!(role(&member, &team).await?, None);
            } else {
                response.assert_forbidden();
                assert_eq!(role(&member, &team).await?, Some(now));
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn nobody_raises_their_own_role(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    for mine in [TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let user = joins(&team, mine).await?;
        change(&app, &user, &url(&user, &team).await?, TeamRole::Owner)
            .await
            .assert_forbidden();
        assert_eq!(role(&user, &team).await?, Some(mine));
    }
    Ok(())
}

#[laravel::test]
async fn the_last_owner_stays(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    joins(&team, TeamRole::Admin).await?;
    let mine = url(&owner, &team).await?;

    change(&app, &owner, &mine, TeamRole::Admin)
        .await
        .assert_invalid(&["member"]);
    app.delete(&mine)
        .signed_in_as(&owner)
        .json(json!({}))
        .await
        .assert_invalid(&["member"]);
    app.delete(LEAVE)
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_invalid(&["member"]);
    assert_eq!(role(&owner, &team).await?, Some(TeamRole::Owner));
    app.get(TEAM)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("is_last_owner", true);

    // With a second owner each of them may step down or go, until one is left.
    let second = joins(&team, TeamRole::Owner).await?;
    change(&app, &owner, &mine, TeamRole::Admin)
        .await
        .assert_redirect_to(TEAM);
    app.delete(LEAVE)
        .acting_as(&second)
        .json(json!({}))
        .await
        .assert_invalid(&["member"]);
    Ok(())
}

#[laravel::test]
async fn two_owners_cannot_take_each_other_out_at_once(app: Application) -> laravel::Result<()> {
    for round in 0..3 {
        let (first, team) = support::owner().await?;
        let second = joins(&team, TeamRole::Owner).await?;
        let (a, b) = (id(&first, &team).await?, id(&second, &team).await?);
        let results = match round {
            0 => {
                let (x, y) = tokio::join!(
                    team_members::remove(&first, team.id, b),
                    team_members::remove(&second, team.id, a)
                );
                [x.is_ok(), y.is_ok()]
            }
            1 => {
                let (x, y) = tokio::join!(
                    team_members::change_role(&first, team.id, b, TeamRole::Viewer),
                    team_members::change_role(&second, team.id, a, TeamRole::Viewer)
                );
                [x.is_ok(), y.is_ok()]
            }
            _ => {
                let (x, y) = tokio::join!(
                    team_members::leave(&first, team.id),
                    team_members::leave(&second, team.id)
                );
                [x.is_ok(), y.is_ok()]
            }
        };
        assert_eq!(results.iter().filter(|ok| **ok).count(), 1, "round {round}");
        let owners = team
            .users()
            .joined()
            .get()
            .await?
            .into_iter()
            .filter(|member| member.join.role == TeamRole::Owner)
            .count();
        assert_eq!(owners, 1, "round {round}");
    }
    let _ = app;
    Ok(())
}

#[laravel::test]
async fn members_of_another_team_are_not_found(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let (stranger, other) = support::owner().await?;
    joins(&other, TeamRole::Owner).await?;
    let url = url(&stranger, &other).await?;
    change(&app, &owner, &url, TeamRole::Viewer).await.assert_not_found();
    app.delete(&url).signed_in_as(&owner).await.assert_not_found();
    app.delete(format!("{TEAM}/members/1"))
        .signed_in_as(&owner)
        .await
        .assert_not_found();
    assert_eq!(role(&stranger, &other).await?, Some(TeamRole::Owner));
    Ok(())
}

#[laravel::test]
async fn a_role_change_goes_in_the_diary_with_both_roles(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Viewer).await?;
    change(&app, &owner, &url(&member, &team).await?, TeamRole::Deployer)
        .await
        .assert_redirect_to(TEAM);
    let entry = AuditLog::first_where(AuditLog::action.eq("team.role"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.target, member.name);
    assert_eq!(entry.meta, Some(json!({ "from": "viewer", "to": "deployer" })));
    Ok(())
}

async fn agent_site(team: &Team) -> laravel::Result<Site> {
    let site = Site::factory().recycle(team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_private_key: &keys.private_key,
    })
    .await?;
    Ok(site)
}

async fn grant(user: &User, site: &mut Site, fingerprint: &str, line: &str) -> laravel::Result<SshKey> {
    let key = create!(SshKey {
        user_id: user.id,
        name: "Laptop",
        public_key: line,
        fingerprint,
    })
    .await?;
    create!(SiteSshKey {
        site_id: site.id,
        ssh_key_id: key.id,
        granted_by_id: Some(user.id),
    })
    .await?;
    update!(site {
        ssh_keys_version: 1,
        ssh_keys_synced_version: 1,
    })
    .await?;
    Ok(key)
}

fn keys_sent(runner: &sokmo_engine::FakeRunner) -> Vec<String> {
    let command = runner
        .history()
        .into_iter()
        .rev()
        .find(|command| command.key == "site.keys")
        .expect("a site.keys command");
    let body: serde_json::Value = serde_json::from_slice(&command.stdin.unwrap()).unwrap();
    serde_json::from_value(body["keys"].clone()).unwrap()
}

#[laravel::test]
async fn removing_someone_takes_everything_that_let_them_in(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Admin).await?;
    let (mut site, mut elsewhere) = (
        agent_site(&team).await?,
        agent_site(&Team::factory().create().await?).await?,
    );
    let untouched = agent_site(&team).await?;
    let mine = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl owner@laptop";
    let kept = grant(&owner, &mut site, "SHA256:owner", mine).await?;
    let key = grant(&member, &mut site, "SHA256:member", KEY).await?;
    create!(SiteSshKey {
        site_id: elsewhere.id,
        ssh_key_id: key.id,
        granted_by_id: Some(member.id)
    })
    .await?;
    update!(elsewhere {
        ssh_keys_version: 1,
        ssh_keys_synced_version: 1
    })
    .await?;
    let token = AccessToken::issue(&member, "Theirs", TokenScope::Read).await?;
    let ours = AccessToken::issue(&owner, "Ours", TokenScope::Read).await?;
    for (email, by) in [
        ("sent@example.com", &member),
        (member.email.as_str(), &owner),
        ("other@example.com", &owner),
    ] {
        create!(TeamInvitation {
            team_id: team.id,
            invited_by_id: by.id,
            email,
            role: TeamRole::Viewer,
            token_hash: TeamInvitation::digest(email),
            expires_at: laravel::now().plus(7.days()).timestamp(),
        })
        .await?;
    }
    call(&app, &token.plain_text, "list_members").await.assert_ok();

    app.delete(url(&member, &team).await?)
        .signed_in_as(&owner)
        .await
        .assert_redirect_to(TEAM);

    assert_eq!(role(&member, &team).await?, None);
    let grants = SiteSshKey::query().order_by(SiteSshKey::id).get().await?;
    let left: Vec<_> = grants.iter().map(|grant| (grant.site_id, grant.ssh_key_id)).collect();
    assert_eq!(left, [(site.id, kept.id), (elsewhere.id, key.id)]);
    let version = async |site: &Site| Ok::<_, laravel::Error>(Site::find_or_fail(site.id).await?.ssh_keys_version);
    assert_eq!(version(&site).await?, 2);
    assert_eq!(version(&elsewhere).await?, 1);
    assert_eq!(version(&untouched).await?, untouched.ssh_keys_version);
    queue.assert_pushed_times::<SyncSiteKeys>(1);
    app.assert_model_missing(&token.token).await;
    app.assert_model_exists(&ours.token).await;
    let invited = TeamInvitation::query().pluck(TeamInvitation::email).await?;
    assert_eq!(invited, ["other@example.com"]);
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": team.id, "action": "team.remove", "target": member.name, "actor_name": owner.name }),
    )
    .await;

    // The very next request, over MCP and in the browser, is refused.
    call(&app, &token.plain_text, "list_members")
        .await
        .assert_unauthorized();
    let gone = User::find_or_fail(member.id).await?;
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&gone)
        .await
        .assert_redirect_to("/no-team");
    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&gone)
        .json(json!({}))
        .await
        .assert_forbidden();

    // Until the server confirms, the Team page names the site.
    app.get(TEAM)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("unsynced_sites", json!([site.domain]));
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.8.2 protocol 1 configured"),
    );
    app.job(SyncSiteKeys { site_id: site.id }).await.assert_succeeded();
    assert_eq!(keys_sent(&runner), [mine]);
    let sent = runner.history().len();
    app.job(SyncSiteKeys { site_id: site.id }).await.assert_succeeded();
    assert_eq!(runner.history().len(), sent, "a server in step is left alone");
    app.get(TEAM)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("unsynced_sites", json!([]));
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_not_answer_is_tried_again(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Deployer).await?;
    let mut site = agent_site(&team).await?;
    grant(&member, &mut site, "SHA256:member", KEY).await?;
    {
        let _queue = laravel::queue::fake();
        team_members::remove(&owner, team.id, id(&member, &team).await?).await?;
    }
    support::FakeRemote::new()
        .refusing("Connection timed out")
        .install(&app);
    app.job(SyncSiteKeys { site_id: site.id }).await.assert_failed();
    let behind = Site::find_or_fail(site.id).await?;
    assert!(behind.ssh_keys_synced_version < behind.ssh_keys_version);
    assert!(behind.ssh_keys_error.unwrap().contains("timed out"));
    Ok(())
}

#[laravel::test]
async fn a_key_cannot_be_granted_to_someone_who_is_out(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Deployer).await?;
    let site = agent_site(&team).await?;
    let key = create!(SshKey {
        user_id: member.id,
        name: "Laptop",
        public_key: KEY,
        fingerprint: "SHA256:member"
    })
    .await?;
    team_members::remove(&owner, team.id, id(&member, &team).await?).await?;
    app.post(format!("/sites/{}/ssh-keys", site.public_id))
        .signed_in_as(&owner)
        .json(json!({ "ssh_key": key.public_id }))
        .await
        .assert_invalid(&["ssh_key"]);
    app.assert_database_empty("site_ssh_keys").await;
    Ok(())
}

#[laravel::test]
async fn a_lower_role_stops_the_tokens_above_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Admin).await?;
    let mut tokens = Vec::new();
    for scope in [TokenScope::Read, TokenScope::Deploy, TokenScope::Admin] {
        tokens.push(AccessToken::issue(&member, "Theirs", scope).await?.plain_text);
    }
    let url = url(&member, &team).await?;
    for (role, works) in [
        (TeamRole::Admin, [true, true, true]),
        (TeamRole::Deployer, [true, true, false]),
        (TeamRole::Viewer, [true, false, false]),
    ] {
        change(&app, &owner, &url, role).await.assert_redirect_to(TEAM);
        for (token, works) in tokens.iter().zip(works) {
            call(&app, token, "list_sites")
                .await
                .assert_status(if works { 200 } else { 401 });
        }
    }
    Ok(())
}

#[laravel::test]
async fn leaving_moves_someone_to_another_of_their_teams(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (mut user, own) = support::member(TeamRole::Viewer).await?;
    user.teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    let project = app::models::Project::resolve(team.id, None).await?;
    update!(user {
        current_team_id: team.id,
        current_project_id: Some(project.id)
    })
    .await?;

    // No confirmation: everyone may go.
    let left = app.delete(LEAVE).acting_as(&user).await;
    left.assert_redirect_to("/");
    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.current_team_id, own.id);
    assert_eq!(user.current_project_id, None);
    assert_eq!(role(&user, &team).await?, None);
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": team.id, "action": "team.leave", "actor_name": user.name }),
    )
    .await;
    app.get("/")
        .acting_as(&user)
        .with_cookies_from(&left)
        .await
        .assert_inertia()
        .flash("success", format!("You left {}.", team.name))
        .equals("team.id", own.public_id);
    Ok(())
}

#[laravel::test]
async fn someone_in_no_team_sees_one_page_and_can_start_a_team(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let user = joins(&team, TeamRole::Viewer).await?;
    app.delete(LEAVE).acting_as(&user).await.assert_redirect_to("/no-team");

    for page in [
        "/",
        "/sites",
        "/settings/team",
        "/settings/profile",
        "/settings/security",
        "/audit",
        "/agents",
        "/oauth/authorize",
    ] {
        app.get(page).acting_as(&user).await.assert_redirect_to("/no-team");
    }
    app.get("/sites")
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_forbidden();
    let page = app.get("/no-team").acting_as(&user).await;
    page.assert_ok()
        .assert_dont_see(&team.name)
        .assert_dont_see(&site.domain)
        .assert_inertia()
        .component("Auth/NoTeam")
        .equals("team", json!(null))
        .equals("teams", json!([]))
        .missing("palette")
        .missing("projects");

    app.post("/teams")
        .acting_as(&user)
        .form([("name", "Acme Ops")])
        .await
        .assert_redirect_to("/");
    let user = User::find_or_fail(user.id).await?;
    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("team.name", "Acme Ops");
    app.get("/no-team").acting_as(&user).await.assert_redirect_to("/");
    Ok(())
}

#[laravel::test]
async fn someone_in_no_team_can_sign_in_and_out(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    for remember in [false, true] {
        let signed_in = app
            .post("/login")
            .json(json!({ "email": user.email, "password": "password", "remember": remember }))
            .await;
        signed_in.assert_redirect_to("/").assert_authenticated_as(&user);
        app.get("/")
            .with_cookies_from(&signed_in)
            .await
            .assert_redirect_to("/no-team");
        app.get("/no-team").with_cookies_from(&signed_in).await.assert_ok();
        app.post("/logout")
            .with_cookies_from(&signed_in)
            .await
            .assert_redirect_to("/login")
            .assert_guest();
    }
    app.assert_database_empty("remembered_devices").await;
    app.assert_database_empty("audit_logs").await;
    Ok(())
}

#[laravel::test]
async fn only_owners_and_admins_see_emails_and_invitations(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    create!(TeamInvitation {
        team_id: team.id,
        invited_by_id: owner.id,
        email: "invited@example.com",
        role: TeamRole::Admin,
        token_hash: TeamInvitation::digest("x"),
        expires_at: laravel::now().plus(7.days()).timestamp(),
    })
    .await?;
    for (mine, roles) in [
        (TeamRole::Owner, json!(["owner", "admin", "deployer", "viewer"])),
        (TeamRole::Admin, json!(["deployer", "viewer"])),
        (TeamRole::Deployer, json!([])),
        (TeamRole::Viewer, json!([])),
    ] {
        let user = joins(&team, mine).await?;
        let page = app.get(TEAM).acting_as(&user).await;
        let inertia = page.assert_ok().assert_inertia();
        let sees = mine.can_manage();
        inertia
            .component("Settings/Team")
            .equals("can_invite", sees)
            .equals("grantable_roles", roles)
            .has_count("invitations", usize::from(sees));
        let props = inertia.page().props.clone();
        assert_eq!(json!(props).to_string().contains("invited@example.com"), sees);
        assert_eq!(props["members"].to_string().contains(&owner.email), sees);
        for member in props["members"].as_array().unwrap() {
            assert_eq!(member.get("email").is_some(), sees);
        }
        if sees {
            assert_eq!(props["invitations"][0]["can_manage"], mine == TeamRole::Owner);
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_team_page_tells_who_has_a_key_on_root(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Admin).await?;
    create!(SshKey {
        user_id: member.id,
        name: "Laptop",
        public_key: KEY,
        fingerprint: "SHA256:member"
    })
    .await?;
    Server::factory()
        .recycle(&team)
        .create()
        .name("web-1")
        .verified_root_keys(vec!["SHA256:member".to_owned()])
        .await?;
    let page = app.get(TEAM).acting_as(&owner).await;
    let members = page.assert_inertia().page().props["members"].clone();
    for person in members.as_array().unwrap() {
        let expected = if person["name"] == member.name {
            json!(["web-1"])
        } else {
            json!([])
        };
        assert_eq!(person["root_servers"], expected);
    }
    Ok(())
}

#[laravel::test]
async fn last_active_is_written_at_most_every_five_minutes(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    assert!(membership(&user, &team).await?.unwrap().last_active_at.is_none());
    app.get("/sites").acting_as(&user).await.assert_ok();
    let first = membership(&user, &team).await?.unwrap().last_active_at.unwrap();

    app.travel(4.minutes());
    app.get("/sites").acting_as(&user).await.assert_ok();
    assert_eq!(membership(&user, &team).await?.unwrap().last_active_at, Some(first));

    app.travel(2.minutes());
    app.get("/sites").acting_as(&user).await.assert_ok();
    assert!(membership(&user, &team).await?.unwrap().last_active_at.unwrap() > first);
    Ok(())
}

#[laravel::test]
async fn list_members_shows_the_team_without_emails(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let viewer = joins(&team, TeamRole::Viewer).await?;
    let (stranger, _) = support::owner().await?;
    app.get("/sites").acting_as(&viewer).await.assert_ok();
    let token = AccessToken::issue(&viewer, "Theirs", TokenScope::Read).await?;
    let response = call(&app, &token.plain_text, "list_members").await;
    let body = response.assert_ok().json();
    let members = body["result"]["structuredContent"]["members"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(members.len(), 2, "{body}");
    for (user, role) in [(&owner, "owner"), (&viewer, "viewer")] {
        let member = members.iter().find(|member| member["name"] == user.name).unwrap();
        assert_eq!(member["role"], role);
        assert_eq!(member["last_active_at"].is_null(), user.id == owner.id);
        assert_eq!(member.as_object().unwrap().len(), 3);
    }
    let text = body.to_string();
    for user in [&owner, &viewer, &stranger] {
        assert!(!text.contains(&user.email));
    }
    Ok(())
}
