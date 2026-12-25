use crate::support;

use crate::support::SignsIn as _;
use app::actions::{team_invitations, team_members};
use app::models::{AuditLog, Membership, Team, TeamInvitation, TeamRole, User};
use laravel::mail;
use laravel::model::{create, joined, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const TEAM: &str = "/settings/team";
const INVITATIONS: &str = "/settings/team/invitations";
const INVITATION: &str = "/invitation";
const EMAIL: &str = "anna@example.com";
const PASSWORD: &str = "a-long-password";

async fn joins(team: &Team, role: TeamRole) -> laravel::Result<User> {
    let user = User::factory().create().current_team_id(team.id).await?;
    user.teams().attach((team.id, joined!(Membership { role }))).await?;
    Ok(user)
}

async fn invite(app: &Application, by: &User, email: &str, role: &str) -> TestResponse {
    app.post(INVITATIONS)
        .signed_in_as(by)
        .json(json!({ "email": email, "role": role }))
        .await
}

/// The link the Team page shows once, right after inviting.
async fn shown(app: &Application, by: &User, invited: &TestResponse) -> serde_json::Value {
    invited.assert_redirect_to(TEAM);
    let page = app.get(TEAM).acting_as(by).with_cookies_from(invited).await;
    page.assert_ok().assert_inertia().page().flash["invitation"].clone()
}

async fn token(app: &Application, by: &User, email: &str, role: &str) -> String {
    let invited = invite(app, by, email, role).await;
    token_in(&shown(app, by, &invited).await)
}

fn token_in(shown: &serde_json::Value) -> String {
    let link = shown["link"].as_str().unwrap();
    let (page, token) = link.split_once('#').unwrap();
    assert!(page.ends_with(INVITATION), "{page}");
    assert_eq!(token.len(), 48);
    token.to_owned()
}

/// Opens the link in a browser. `None` is one that is signed out.
async fn open(app: &Application, user: Option<&User>, token: &str) -> TestResponse {
    let request = app.post("/invitation/link").json(json!({ "token": token }));
    let request = match user {
        Some(user) => request.signed_in_as(user),
        None => request,
    };
    let response = request.await;
    response.assert_redirect_to(INVITATION);
    response
}

async fn visit(app: &Application, browser: &TestResponse) -> TestResponse {
    see(app.get(INVITATION).with_cookies_from(browser)).await
}

async fn visit_as(app: &Application, user: &User, browser: &TestResponse) -> TestResponse {
    see(app.get(INVITATION).acting_as(user).with_cookies_from(browser)).await
}

async fn see(request: laravel::testing::TestRequest) -> TestResponse {
    let page = request.await;
    page.assert_ok().assert_inertia().component("Auth/Invitation");
    page
}

async fn assert_dead(app: &Application, token: &str) {
    let browser = open(app, None, token).await;
    let page = visit(app, &browser).await;
    let props = page.assert_inertia().page().props.clone();
    assert!(props["invitation"].is_null(), "{props:?}");
}

async fn members(team: &Team) -> laravel::Result<usize> {
    Ok(team.users().get().await?.len())
}

#[laravel::test]
async fn each_role_invites_only_whom_it_may(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    for (mine, allowed) in [
        (TeamRole::Owner, ["owner", "admin", "deployer", "viewer"].as_slice()),
        (TeamRole::Admin, &["deployer", "viewer"]),
        (TeamRole::Deployer, &[]),
        (TeamRole::Viewer, &[]),
    ] {
        let user = if mine == TeamRole::Owner {
            owner.clone()
        } else {
            joins(&team, mine).await?
        };
        for role in ["owner", "admin", "deployer", "viewer"] {
            let email = format!("{role}-by-{}@example.com", mine.as_str());
            let response = invite(&app, &user, &email, role).await;
            let row = json!({ "email": email, "role": role, "team_id": team.id, "invited_by_id": user.id });
            if allowed.contains(&role) {
                response.assert_redirect_to(TEAM);
                app.assert_database_has("team_invitations", row).await;
            } else {
                response.assert_forbidden();
                app.assert_database_missing("team_invitations", row).await;
            }
        }
    }
    invite(&app, &owner, EMAIL, "boss").await.assert_invalid(&["role"]);
    invite(&app, &owner, "not an email", "viewer")
        .await
        .assert_invalid(&["email"]);
    Ok(())
}

#[laravel::test]
async fn only_a_hash_is_kept_and_the_link_shows_once(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, team) = support::owner().await?;
    let invited = invite(&app, &owner, "Anna@Example.com", "deployer").await;
    let shown = shown(&app, &owner, &invited).await;
    assert_eq!(shown["email"], EMAIL);
    // The test panel has the log mailer, which would write the link to the log.
    assert_eq!(shown["emailed"], "not_set_up");
    mail.assert_nothing_sent();
    let token = token_in(&shown);

    let saved = TeamInvitation::query().first_or_fail().await?;
    assert_eq!(saved.token_hash, TeamInvitation::digest(&token));
    assert_eq!(saved.email, EMAIL);
    let days = saved.expires_at.as_second() - laravel::now().timestamp().as_second();
    assert!((6 * 86_400 + 86_000..=7 * 86_400).contains(&days));

    // Nothing the panel keeps or shows later has the token, and members without rights see no email.
    let deployer = joins(&team, TeamRole::Deployer).await?;
    for user in [&owner, &deployer] {
        for page in [TEAM, "/audit", "/"] {
            let body = app.get(page).acting_as(user).await.text();
            assert!(!body.contains(&token), "{page}");
            assert_eq!(body.contains(EMAIL), user.id == owner.id && page != "/", "{page}");
        }
    }
    let browser = open(&app, None, &token).await;
    app.post("/invitation/account")
        .with_cookies_from(&browser)
        .json(json!({ "name": "Anna", "password": PASSWORD, "password_confirmation": PASSWORD }))
        .await
        .assert_redirect_to("/");
    let diary = serde_json::to_string(&AuditLog::query().get().await?)?;
    assert!(!diary.contains(&token) && !diary.contains(&saved.token_hash));
    Ok(())
}

fn with_mailer() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

#[laravel::test(app = with_mailer)]
async fn a_real_mailer_also_emails_the_link(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, team) = support::owner().await?;
    let invited = invite(&app, &owner, EMAIL, "admin").await;
    let shown = shown(&app, &owner, &invited).await;
    assert_eq!(shown["emailed"], "sent");
    let link = shown["link"].as_str().unwrap().to_owned();
    mail.assert_sent_times::<team_invitations::InvitationEmail>(1);
    mail.assert_sent_to::<team_invitations::InvitationEmail>(EMAIL);
    mail.assert_sent_where::<team_invitations::InvitationEmail>(|sent| {
        sent.subject().contains(&team.name)
            && sent
                .text()
                .is_some_and(|text| text.contains(&link) && text.contains("as an admin"))
    });
    Ok(())
}

#[laravel::test]
async fn inviting_again_replaces_the_link(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let first = token(&app, &owner, EMAIL, "viewer").await;
    let second = token(&app, &owner, "ANNA@example.com", "deployer").await;
    app.assert_database_count("team_invitations", 1).await;
    assert_dead(&app, &first).await;

    let invitation = TeamInvitation::query().first_or_fail().await?;
    assert_eq!(invitation.role, TeamRole::Deployer);
    let renewed = app
        .post(format!("{INVITATIONS}/{}/link", invitation.public_id))
        .signed_in_as(&owner)
        .await;
    let third = token_in(&shown(&app, &owner, &renewed).await);
    assert_dead(&app, &second).await;
    let browser = open(&app, None, &third).await;
    visit(&app, &browser)
        .await
        .assert_inertia()
        .equals("invitation.team", team.name.as_str())
        .equals("invitation.role", "deployer")
        .equals("invitation.invited_by", owner.name.as_str())
        .equals("invitation.email", EMAIL)
        .equals("invitation.next", "register");
    Ok(())
}

#[laravel::test]
async fn members_are_not_invited_again(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let member = joins(&team, TeamRole::Viewer).await?;
    invite(&app, &owner, &member.email.to_uppercase(), "admin")
        .await
        .assert_invalid(&["email"]);
    app.assert_database_empty("team_invitations").await;
    Ok(())
}

#[laravel::test]
async fn admins_do_not_touch_an_owners_invitation(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let admin = joins(&team, TeamRole::Admin).await?;
    let viewer = joins(&team, TeamRole::Viewer).await?;
    let link = token(&app, &owner, EMAIL, "admin").await;
    let invitation = TeamInvitation::query().first_or_fail().await?;
    let url = format!("{INVITATIONS}/{}", invitation.public_id);

    invite(&app, &admin, EMAIL, "viewer").await.assert_invalid(&["email"]);
    for user in [&admin, &viewer] {
        app.post(format!("{url}/link"))
            .signed_in_as(user)
            .await
            .assert_forbidden();
        app.delete(&url).signed_in_as(user).await.assert_forbidden();
    }
    // Another team's invitation does not exist.
    let (stranger, _) = support::owner().await?;
    app.post(format!("{url}/link"))
        .signed_in_as(&stranger)
        .await
        .assert_not_found();
    app.delete(&url).signed_in_as(&stranger).await.assert_not_found();

    let browser = open(&app, None, &link).await;
    visit(&app, &browser)
        .await
        .assert_inertia()
        .equals("invitation.role", "admin");
    app.delete(&url).signed_in_as(&owner).await.assert_redirect_to(TEAM);
    assert_dead(&app, &link).await;
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": team.id, "action": "team.invite.cancel", "actor_name": owner.name }),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn someone_signed_in_with_the_invited_address_joins_with_one_button(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut guest, own) = support::owner().await?;
    update!(guest { email: EMAIL }).await?;
    let link = token(&app, &owner, EMAIL, "deployer").await;

    let browser = open(&app, Some(&guest), &link).await;
    visit_as(&app, &guest, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "join");
    let signed_in = guest.clone();
    let join = || app.post(INVITATION).acting_as(&signed_in).with_cookies_from(&browser);
    join().await.assert_redirect_to("/");
    let guest = User::find_or_fail(guest.id).await?;
    assert_eq!(guest.current_team_id, team.id);
    assert_eq!(team_role(&guest, &team).await?, Some(TeamRole::Deployer));
    assert_eq!(team_role(&guest, &own).await?, Some(TeamRole::Owner));
    app.assert_database_empty("team_invitations").await;
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": team.id, "action": "team.join", "actor_name": guest.name }),
    )
    .await;

    // Used once, it is as unknown as any other.
    join().await.assert_redirect_to(INVITATION);
    assert_dead(&app, &link).await;
    Ok(())
}

async fn team_role(user: &User, team: &Team) -> laravel::Result<Option<TeamRole>> {
    Ok(user
        .teams()
        .joined()
        .find(team.id)
        .await?
        .map(|membership| membership.join.role))
}

#[laravel::test]
async fn the_wrong_account_never_joins_and_can_sign_out(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "deployer").await;

    let browser = open(&app, Some(&other), &link).await;
    visit_as(&app, &other, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "switch_account")
        .equals("invitation.email", EMAIL);
    app.post(INVITATION)
        .acting_as(&other)
        .with_cookies_from(&browser)
        .await
        .assert_redirect_to(INVITATION);
    app.post("/invitation/account")
        .acting_as(&other)
        .with_cookies_from(&browser)
        .json(json!({ "name": "Anna", "password": PASSWORD, "password_confirmation": PASSWORD }))
        .await
        .assert_redirect_to(INVITATION);
    assert_eq!(members(&team).await?, 1);
    app.assert_database_missing("users", json!({ "email": EMAIL })).await;

    let signed_out = app
        .delete("/invitation/session")
        .acting_as(&other)
        .with_cookies_from(&browser)
        .await;
    signed_out.assert_redirect_to(INVITATION).assert_guest();
    visit(&app, &signed_out)
        .await
        .assert_inertia()
        .equals("invitation.next", "register");
    Ok(())
}

#[laravel::test]
async fn an_existing_account_signs_in_first_and_comes_back(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut guest, _) = support::owner().await?;
    update!(guest { email: EMAIL }).await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;

    let browser = open(&app, None, &link).await;
    let page = visit(&app, &browser).await;
    page.assert_inertia().equals("invitation.next", "sign_in");
    // A signed-out browser can neither join nor take the address over.
    app.post(INVITATION)
        .with_cookies_from(&page)
        .await
        .assert_redirect_to(INVITATION);
    app.post("/invitation/account")
        .with_cookies_from(&page)
        .json(json!({ "name": "Mallory", "password": PASSWORD, "password_confirmation": PASSWORD }))
        .await
        .assert_redirect_to(INVITATION);
    assert_eq!(members(&team).await?, 1);
    assert_eq!(User::find_or_fail(guest.id).await?.name, guest.name);

    let signed_in = app
        .post("/login")
        .with_cookies_from(&page)
        .json(json!({ "email": EMAIL, "password": "password" }))
        .await;
    let back = signed_in.header("location").unwrap().to_owned();
    assert!(back.ends_with(INVITATION), "{back}");
    visit(&app, &signed_in)
        .await
        .assert_inertia()
        .equals("invitation.next", "join");
    app.post(INVITATION)
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect_to("/");
    assert_eq!(team_role(&guest, &team).await?, Some(TeamRole::Viewer));
    Ok(())
}

#[laravel::test]
async fn someone_new_creates_an_account_and_is_in(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    let send = |body: serde_json::Value| app.post("/invitation/account").with_cookies_from(&browser).json(body);

    send(json!({ "name": "", "password": "short", "password_confirmation": "short" }))
        .await
        .assert_invalid(&["name", "password"]);
    send(json!({ "name": "Anna", "password": PASSWORD, "password_confirmation": "mistyped" }))
        .await
        .assert_invalid(&["password"]);
    app.assert_database_missing("users", json!({ "email": EMAIL })).await;
    // The address is the invitation's, whatever the form says.
    let created = send(json!({ "name": "Anna", "password": PASSWORD, "password_confirmation": PASSWORD, "email": "mallory@example.com" })).await;
    created.assert_redirect_to("/");
    let user = User::first_where(User::email.eq(EMAIL)).await?.or_abort(404)?;
    created.assert_authenticated_as(&user);
    assert!(user.email_verified_at.is_some());
    assert_eq!(user.current_team_id, team.id);
    assert_eq!(team_role(&user, &team).await?, Some(TeamRole::Viewer));
    app.assert_database_missing("users", json!({ "email": "mallory@example.com" }))
        .await;
    app.assert_database_empty("team_invitations").await;
    app.get("/")
        .with_cookies_from(&created)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Overview")
        .equals("team.name", team.name.as_str());
    Ok(())
}

#[laravel::test]
async fn a_link_works_once_when_two_requests_arrive_together(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let digest = TeamInvitation::digest(&token(&app, &owner, EMAIL, "viewer").await);
    let password = laravel::hash::Password::from(PASSWORD);
    let (first, second) = tokio::join!(
        team_invitations::register(&digest, "Anna", &password),
        team_invitations::register(&digest, "Anna", &password),
    );
    assert_eq!([first?, second?].iter().flatten().count(), 1);
    assert_eq!(members(&team).await?, 2);

    let (mut guest, _) = support::owner().await?;
    update!(guest {
        email: "ben@example.com"
    })
    .await?;
    let digest = TeamInvitation::digest(&token(&app, &owner, "ben@example.com", "viewer").await);
    let (first, second) = tokio::join!(
        team_invitations::accept(&digest, &guest),
        team_invitations::accept(&digest, &guest),
    );
    assert_eq!([first?, second?].iter().flatten().count(), 1);
    assert_eq!(members(&team).await?, 3);
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::action.eq("team.join"))
            .count()
            .await?,
        2
    );
    Ok(())
}

#[laravel::test]
async fn a_dead_link_shows_the_same_page_whatever_the_reason(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let admin = joins(&team, TeamRole::Admin).await?;
    let expired = token(&app, &owner, "expired@example.com", "viewer").await;
    let lost = token(&app, &admin, "lost@example.com", "viewer").await;
    let removed = joins(&team, TeamRole::Admin).await?;
    let gone = token(&app, &removed, "gone@example.com", "viewer").await;
    // An open page has to notice too: each invitation is checked again when joining.
    let mut open_pages = Vec::new();
    for link in [&expired, &lost, &gone] {
        open_pages.push(open(&app, None, link).await);
    }

    update!(TeamInvitation::query().filter(TeamInvitation::email.eq("expired@example.com")) {
        expires_at: laravel::now().minus(1.minutes()).timestamp()
    })
    .await?;
    admin
        .teams()
        .update_join_row(
            team.id,
            joined!(Membership {
                role: TeamRole::Deployer
            }),
        )
        .await?;
    let id = removed.teams().joined().find(team.id).await?.unwrap().join.public_id;
    team_members::remove(&owner, team.id, id).await?;

    let mut pages = Vec::new();
    for link in [expired.as_str(), &lost, &gone, "never-existed"] {
        let browser = open(&app, None, link).await;
        let mut props = visit(&app, &browser).await.assert_inertia().page().props.clone();
        props.remove("request_id");
        pages.push(props);
    }
    assert!(pages.windows(2).all(|two| two[0] == two[1]), "{pages:?}");
    for browser in &open_pages {
        app.post("/invitation/account")
            .with_cookies_from(browser)
            .json(json!({ "name": "Anna", "password": PASSWORD, "password_confirmation": PASSWORD }))
            .await
            .assert_redirect_to(INVITATION);
    }
    // The owner and two admins, one of them removed again.
    assert_eq!(members(&team).await?, 2);

    // The Team page says why, so someone can send a new link.
    let page = app.get(TEAM).acting_as(&owner).await;
    let invitations = page.assert_inertia().page().props["invitations"].clone();
    assert_eq!(invitations.as_array().unwrap().len(), 2);
    let lost = invitations
        .as_array()
        .unwrap()
        .iter()
        .find(|invitation| invitation["email"] == "lost@example.com")
        .unwrap();
    assert_eq!(lost["backed"], false);
    Ok(())
}

#[laravel::test]
async fn invitation_requests_are_limited(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let mut last = 0;
    for n in 0..40 {
        last = app
            .post("/invitation/link")
            .json(json!({ "token": format!("guess-{n}") }))
            .await
            .status()
            .as_u16();
    }
    assert_eq!(last, 429);
    Ok(())
}

#[laravel::test]
async fn someone_in_no_team_can_accept(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let guest = User::factory().create().email(EMAIL).await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, Some(&guest), &link).await;
    visit_as(&app, &guest, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "join");
    app.post(INVITATION)
        .acting_as(&guest)
        .with_cookies_from(&browser)
        .await
        .assert_redirect_to("/");
    assert_eq!(team_role(&guest, &team).await?, Some(TeamRole::Viewer));
    Ok(())
}

#[laravel::test]
async fn the_diary_tells_it_in_sentences(app: Application) -> laravel::Result<()> {
    use app::http::resources::DiaryEntry;
    let (_, team) = support::owner().await?;
    let mut entries = Vec::new();
    for (action, target, meta) in [
        ("team.invite", "", json!({ "email": EMAIL, "role": "admin" })),
        ("team.invite.cancel", "", json!({ "email": EMAIL, "role": "admin" })),
        ("team.join", "", json!({ "role": "deployer" })),
        ("team.role", "Anna", json!({ "from": "viewer", "to": "admin" })),
        ("team.remove", "Anna", json!({})),
        ("team.leave", "", json!({})),
    ] {
        entries.push(
            create!(AuditLog {
                team_id: team.id,
                actor_type: app::models::ActorType::User,
                actor_name: "Alex",
                action,
                target,
                result: "succeeded",
                meta,
            })
            .await?,
        );
    }
    let diary = DiaryEntry::for_team(team.id, entries, true).await?;
    let texts: Vec<_> = diary.iter().map(|entry| entry.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "invited someone as an admin.",
            "cancelled an invitation.",
            "joined the team as a deployer.",
            "changed the role of Anna from viewer to admin.",
            "removed Anna from the team.",
            "left the team.",
        ]
    );
    assert!(!serde_json::to_string(&diary)?.contains(EMAIL));
    let _ = app;
    Ok(())
}
