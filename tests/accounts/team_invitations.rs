use crate::support;

use crate::support::SignsIn as _;
use app::actions::invitation_codes::{self, CodeEmail};
use app::actions::team_invitations::{self, Registered};
use app::actions::team_members;
use app::models::{AuditLog, ClaimedKey, Membership, Server, SshKey, Team, TeamInvitation, TeamRole, User};
use laravel::mail;
use laravel::model::{create, joined, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

const TEAM: &str = "/settings/team";
const INVITATIONS: &str = "/settings/team/invitations";
const INVITATION: &str = "/invitation";
const ACCOUNT: &str = "/invitation/account";
const CODE: &str = "/invitation/code";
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
    asks(&app, &browser, "Anna").await.assert_redirect_to("/");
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
        .equals("invitation.next", "account");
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
    let invitation = TeamInvitation::query().value(TeamInvitation::public_id).await?;
    app.post("/invitation/account")
        .acting_as(&other)
        .with_cookies_from(&browser)
        .json(json!({
            "invitation": invitation,
            "name": "Anna",
            "password": PASSWORD,
            "password_confirmation": PASSWORD,
        }))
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
        .equals("invitation.next", "account");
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
    // The page does not say that the address has an account.
    page.assert_inertia().equals("invitation.next", "account");
    // A signed-out browser can neither join nor take the address over.
    app.post(INVITATION)
        .with_cookies_from(&page)
        .await
        .assert_redirect_to(INVITATION);
    asks(&app, &page, "Mallory").await.assert_redirect_to("/login");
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
    support::server_with_site(&team, true).await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    let invitation = TeamInvitation::query().value(TeamInvitation::public_id).await?;
    let send = |mut body: Value| {
        body["invitation"] = json!(invitation);
        app.post("/invitation/account").with_cookies_from(&browser).json(body)
    };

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
    // Without a mail server nobody has proved the address.
    assert!(user.email_verified_at.is_none());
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
    let password = || async { laravel::hash::make(&laravel::hash::Password::from(PASSWORD)).await };
    let (one, two) = (password().await?, password().await?);
    let (first, second) = tokio::join!(
        team_invitations::register(&digest, "Anna", one, true),
        team_invitations::register(&digest, "Anna", two, true),
    );
    let joined = |made: &Registered| matches!(made, Registered::Joined(_));
    assert_eq!([first?, second?].iter().filter(|made| joined(made)).count(), 1);
    assert_eq!(members(&team).await?, 2);

    let (mut guest, _) = support::owner().await?;
    update!(guest {
        email: "ben@example.com"
    })
    .await?;
    let digest = TeamInvitation::digest(&token(&app, &owner, "ben@example.com", "viewer").await);
    let (first, second) = tokio::join!(
        team_invitations::accept(&digest, &guest, false),
        team_invitations::accept(&digest, &guest, false),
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
        asks(&app, browser, "Anna").await.assert_redirect_to(INVITATION);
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

/// A new account, as far as the page with the code.
async fn asks(app: &Application, browser: &TestResponse, name: &str) -> TestResponse {
    let page = visit(app, browser).await.assert_inertia().page().props["invitation"].clone();
    let id = if page.is_null() {
        json!(laravel::str::uuid())
    } else {
        page["id"].clone()
    };
    asks_for(app, browser, name, id).await
}

async fn asks_for(app: &Application, browser: &TestResponse, name: &str, invitation: Value) -> TestResponse {
    app.post(ACCOUNT)
        .with_cookies_from(browser)
        .json(json!({
            "invitation": invitation,
            "name": name,
            "password": PASSWORD,
            "password_confirmation": PASSWORD,
        }))
        .await
}

/// The account that the page of this browser shows.
async fn waiting(app: &Application, browser: &TestResponse) -> Value {
    visit(app, browser).await.assert_inertia().page().props["invitation"]["waiting"].clone()
}

async fn enters(app: &Application, browser: &TestResponse, code: &str) -> TestResponse {
    let waiting = waiting(app, browser).await;
    let id = if waiting.is_null() {
        json!(laravel::str::uuid())
    } else {
        waiting
    };
    enters_for(app, browser, code, id).await
}

async fn enters_for(app: &Application, browser: &TestResponse, code: &str, id: Value) -> TestResponse {
    app.put(ACCOUNT)
        .with_cookies_from(browser)
        .json(json!({ "code": code, "waiting": id }))
        .await
}

async fn asks_again(app: &Application, browser: &TestResponse) -> TestResponse {
    let waiting = waiting(app, browser).await;
    app.post(CODE)
        .with_cookies_from(browser)
        .json(json!({ "waiting": waiting }))
        .await
}

/// The codes that went out, oldest first.
fn codes(mail: &mail::MailFake) -> Vec<String> {
    let sent = mail.sent::<CodeEmail>();
    sent.iter().map(|sent| sent.mailable().code.clone()).collect()
}

fn wrong(code: &str) -> String {
    let next = (code.parse::<u32>().unwrap() + 1) % 1_000_000;
    format!("{next:06}")
}

#[laravel::test(app = with_mailer)]
async fn a_new_account_needs_the_code_from_the_email(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, team) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    let asked = asks(&app, &browser, "Anna").await;
    asked.assert_redirect_to(INVITATION).assert_guest();
    mail.assert_sent_to::<CodeEmail>(EMAIL);
    let code = codes(&mail).remove(0);
    assert_eq!(code.len(), 6);
    app.assert_database_missing("users", json!({ "email": EMAIL })).await;

    let page = visit(&app, &browser).await;
    page.assert_inertia()
        .equals("invitation.next", "code")
        .equals("invitation.sends_code", true);
    // The code is only in the email. The owner sees neither it nor that somebody asked.
    for body in [
        asked.text(),
        page.text(),
        app.get(TEAM).acting_as(&owner).await.text(),
        app.get("/audit").acting_as(&owner).await.text(),
    ] {
        assert!(!body.contains(&code));
    }

    let refused = enters(&app, &browser, &wrong(&code)).await;
    refused.assert_invalid(&["code"]);
    app.assert_database_missing("users", json!({ "email": EMAIL })).await;

    let joined = enters(&app, &browser, &format!(" {code} ")).await;
    joined.assert_redirect_to("/");
    let user = User::first_where(User::email.eq(EMAIL)).await?.or_abort(404)?;
    joined.assert_authenticated_as(&user);
    assert_eq!(user.name, "Anna");
    assert!(user.email_verified_at.is_some());
    assert_eq!(team_role(&user, &team).await?, Some(TeamRole::Viewer));
    app.assert_database_empty("team_invitations").await;
    let password = laravel::hash::Password::from(PASSWORD);
    assert!(laravel::hash::check(&password, &user.password).await);
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_code_ends_after_five_wrong_ones_or_ten_minutes(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_second();
    let (owner, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    let first = codes(&mail).remove(0);
    for _ in 0..invitation_codes::TRIES {
        enters(&app, &browser, &wrong(&first)).await.assert_invalid(&["code"]);
    }
    // The right one comes too late, also with the cookies from before the wrong ones.
    enters(&app, &browser, &first).await.assert_invalid(&["code"]);

    let again = asks_again(&app, &browser).await;
    again.assert_redirect_to(INVITATION);
    let second = codes(&mail).remove(1);
    if second != first {
        enters(&app, &browser, &first).await.assert_invalid(&["code"]);
    }
    app.travel(invitation_codes::MINUTES.minutes());
    enters(&app, &browser, &second).await.assert_invalid(&["code"]);
    app.assert_database_missing("users", json!({ "email": EMAIL })).await;

    asks_again(&app, &browser).await;
    let third = codes(&mail).remove(2);
    enters(&app, &browser, &third).await.assert_redirect_to("/");
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn one_address_gets_ten_codes_a_day(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let (owner, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    for _ in 1..10 {
        asks_again(&app, &browser).await.assert_redirect_to(INVITATION);
    }
    mail.assert_sent_times::<CodeEmail>(10);
    // Another browser with the same link has no count of its own.
    let other = open(&app, None, &link).await;
    asks(&app, &other, "Anna").await.assert_invalid(&["email"]);
    asks_again(&app, &browser).await.assert_invalid(&["email"]);
    mail.assert_sent_times::<CodeEmail>(10);
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn the_answer_is_the_same_until_the_code_is_right(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, team) = support::owner().await?;
    let (mut guest, _) = support::owner().await?;
    update!(guest { email: EMAIL }).await?;
    let mut answers = Vec::new();
    let mut browsers = Vec::new();
    for email in [EMAIL, "new@example.com"] {
        let link = token(&app, &owner, email, "viewer").await;
        let browser = open(&app, None, &link).await;
        let asked = asks(&app, &browser, "Mallory").await;
        asked.assert_redirect_to(INVITATION);
        let mut props = visit(&app, &browser).await.assert_inertia().page().props["invitation"].clone();
        props["email"] = json!(null);
        props["expires_at"] = json!(null);
        assert!(!props["waiting"].is_null());
        props["waiting"] = json!(null);
        props["id"] = json!(null);
        answers.push(props);
        browsers.push(browser);
    }
    assert_eq!(answers[0], answers[1]);

    // The person at the address learns that there is an account, and signs in to it.
    let known = enters(&app, &browsers[0], &codes(&mail)[0]).await;
    known.assert_redirect_to("/login").assert_guest();
    let kept = User::find_or_fail(guest.id).await?;
    assert_eq!((kept.name, kept.password), (guest.name.clone(), guest.password.clone()));
    assert_eq!(team_role(&guest, &team).await?, None);
    let signed_in = app
        .post("/login")
        .with_cookies_from(&browsers[0])
        .json(json!({ "email": EMAIL, "password": "password" }))
        .await;
    assert!(signed_in.header("location").unwrap().ends_with(INVITATION));
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn an_account_whose_address_nobody_proved_goes_to_the_person_who_does(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, team) = support::owner().await?;
    let (mut early, own) = support::owner().await?;
    update!(early {
        email: EMAIL,
        email_verified_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    create!(SshKey {
        user_id: early.id,
        name: "early",
        public_key: "ssh-ed25519 AAAA early",
        fingerprint: "SHA256:early",
    })
    .await?;
    let version = early.session_version;

    let link = token(&app, &owner, EMAIL, "deployer").await;
    let browser = open(&app, None, &link).await;
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    // Asking alone changes nothing.
    assert_eq!(User::find_or_fail(early.id).await?.name, early.name);
    // The right code alone changes nothing either. The person decides.
    enters(&app, &browser, &codes(&mail)[0])
        .await
        .assert_redirect_to(INVITATION);
    let page = visit(&app, &browser).await;
    page.assert_inertia().equals("invitation.next", "has_account");
    let kept = User::find_or_fail(early.id).await?;
    assert_eq!((kept.name, kept.email_verified_at), (early.name.clone(), None));
    app.assert_database_has("ssh_keys", json!({ "user_id": early.id }))
        .await;
    // A key on root of a server in their own team, which they said was theirs.
    let claim = |id| ClaimedKey {
        user_id: id,
        fingerprint: format!("SHA256:{id}"),
    };
    let server = Server::factory()
        .state(move |server, _| {
            server
                .team_id(own.id)
                .claimed_root_keys(vec![claim(early.id), claim(owner.id)])
                .verified_root_keys(vec![format!("SHA256:{}", early.id), format!("SHA256:{}", owner.id)])
        })
        .create()
        .await?;
    let look = serde_json::from_str(include_str!("../fixtures/look.json"))?;
    let theme = serde_json::from_value(json!([{ "key": "a", "theme": {
        "name": "Plum", "base": "dark", "page": "#17110c", "card": "#241b14", "accent": "#f07f3c", "cards": "raised"
    } }]));
    let theme: Vec<app::support::look::Change> = theme?;
    let chosen = app::support::look::save(&early, Some(&look), &theme, None).await?;
    let chosen = chosen.at.unwrap();
    let start_over = json!({ "waiting": waiting(&app, &browser).await });
    let joined = app
        .post("/invitation/replacement")
        .with_cookies_from(&browser)
        .json(start_over)
        .await;
    joined.assert_redirect_to("/");

    let user = User::find_or_fail(early.id).await?;
    joined.assert_authenticated_as(&user);
    assert_eq!(user.name, "Anna");
    assert!(user.email_verified_at.is_some());
    assert_ne!(user.session_version, version);
    assert!(laravel::hash::check(&laravel::hash::Password::from(PASSWORD), &user.password).await);
    assert_eq!(team_role(&user, &team).await?, Some(TeamRole::Deployer));
    app.assert_database_missing("ssh_keys", json!({ "user_id": user.id }))
        .await;
    // Their theme is gone, with a number that is higher than any before: a browser that has it lets go of it.
    let now = app.get("/settings/appearance").with_cookies_from(&joined).await;
    let mut gone: Value = serde_json::from_str(include_str!("../fixtures/look-started-over.json"))?;
    let at = now.assert_inertia().prop("look").unwrap()["at"].as_i64().unwrap();
    assert!(at > chosen);
    (gone["user"], gone["at"]) = (json!(user.id), json!(at));
    now.assert_inertia()
        .equals("look", gone.clone())
        .equals("themes", json!([]))
        .etc();
    // A save that began before that comes too late, and one that waited in a browser hears the same.
    for (look, themes) in [(Some(&look), &[][..]), (None, &theme[..])] {
        assert!(app::support::look::save(&early, look, themes, None).await.is_err());
    }
    assert!(
        app::support::look::save(&user, Some(&look), &[], Some(chosen))
            .await?
            .refused
    );
    let now = app.get("/settings/appearance").with_cookies_from(&joined).await;
    now.assert_inertia().equals("look", gone).etc();
    // The Diary of the team that is joined tells it, not the one from before.
    let teams = AuditLog::query()
        .filter(AuditLog::action.eq("password.update"))
        .pluck(AuditLog::team_id)
        .await?;
    assert_eq!(teams, [team.id]);
    // Only the claim of the other owner is left.
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.verified_root_keys.to_vec(), [format!("SHA256:{}", owner.id)]);
    let left = server.claimed_root_keys;
    assert_eq!(left.iter().map(|claim| claim.user_id).collect::<Vec<_>>(), [owner.id]);
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_waiting_account_belongs_to_its_invitation(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    let code = codes(&mail).remove(0);
    let first = waiting(&app, &browser).await;

    // Another invitation in the same browser starts at its own form.
    let other = token(&app, &owner, "ben@example.com", "admin").await;
    app.post("/invitation/link")
        .with_cookies_from(&browser)
        .json(json!({ "token": other }))
        .await;
    visit(&app, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "account");
    // The page of the first one is still open.
    enters_for(&app, &browser, &code, first)
        .await
        .assert_redirect_to(INVITATION);
    for email in [EMAIL, "ben@example.com"] {
        app.assert_database_missing("users", json!({ "email": email })).await;
    }

    // Back to the form, for another name.
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    let shown = waiting(&app, &browser).await;
    // A page from before is of another account, and changes nothing.
    let older = json!({ "waiting": laravel::str::uuid() });
    app.delete(ACCOUNT).with_cookies_from(&browser).json(older).await;
    assert_eq!(waiting(&app, &browser).await, shown);
    app.delete(ACCOUNT)
        .with_cookies_from(&browser)
        .json(json!({ "waiting": shown }))
        .await;
    visit(&app, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "account");

    // A cancelled invitation ends the code too.
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    let code = codes(&mail).remove(2);
    let shown = waiting(&app, &browser).await;
    TeamInvitation::query()
        .filter(TeamInvitation::email.eq("ben@example.com"))
        .delete()
        .await?;
    // The page is still open, with the account it showed.
    assert!(shown.is_string());
    enters_for(&app, &browser, &code, shown)
        .await
        .assert_redirect_to(INVITATION);
    for email in [EMAIL, "ben@example.com"] {
        app.assert_database_missing("users", json!({ "email": email })).await;
    }
    Ok(())
}

/// An account without a proved address, whose invitation waits behind the right code.
async fn proved(app: &Application, mail: &mail::MailFake) -> laravel::Result<(User, Team, TestResponse)> {
    let (owner, team) = support::owner().await?;
    let (mut early, _) = support::owner().await?;
    update!(early {
        email: EMAIL,
        email_verified_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    let link = token(app, &owner, EMAIL, "viewer").await;
    let browser = open(app, None, &link).await;
    asks(app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    enters(app, &browser, &codes(mail)[0]).await;
    Ok((early, team, browser))
}

#[laravel::test(app = with_mailer)]
async fn starting_over_happens_completely_or_not_at_all(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_second();
    let (early, team, browser) = proved(&app, &mail).await?;
    let on = json!({ "waiting": waiting(&app, &browser).await });
    assert!(on["waiting"].is_string());
    let start_over = async || {
        app.post("/invitation/replacement")
            .with_cookies_from(&browser)
            .json(on.clone())
            .await
    };
    let is_as_before = async || -> laravel::Result<bool> {
        let now = User::find_or_fail(early.id).await?;
        Ok((now.name, now.password, now.session_version)
            == (early.name.clone(), early.password.clone(), early.session_version))
    };
    let digest = TeamInvitation::query()
        .value(TeamInvitation::token_hash)
        .await?
        .unwrap();
    let password = || async { laravel::hash::make(&laravel::hash::Password::from(PASSWORD)).await };

    // Somebody proves the address elsewhere first: this one has to sign in.
    update!(User::query().filter(User::id.eq(early.id)) { email_verified_at: laravel::now() }).await?;
    let made = team_invitations::start_over(&digest, "Anna", &password().await?).await?;
    assert!(matches!(made, Registered::HasAccount));
    assert!(is_as_before().await?);

    // Joining fails after everything else was written.
    update!(User::query().filter(User::id.eq(early.id)) {
        email_verified_at: None::<laravel::time::Timestamp>
    })
    .await?;
    create!(SshKey {
        user_id: early.id,
        name: "Laptop",
        public_key: "ssh-ed25519 AAAA laptop",
        fingerprint: "SHA256:laptop",
    })
    .await?;
    let refuse = "ALTER TABLE audit_logs ADD CONSTRAINT refused CHECK (action <> 'password.update') NOT VALID";
    laravel::db::default_connection()?.query(refuse).statement().await?;
    assert!(
        team_invitations::start_over(&digest, "Anna", &password().await?)
            .await
            .is_err()
    );
    assert!(is_as_before().await?);
    assert_eq!(team_role(&early, &team).await?, None);
    assert!(TeamInvitation::query().exists().await?);
    app.assert_database_has("ssh_keys", json!({ "user_id": early.id }))
        .await;

    // The invitation is cancelled while the page is open.
    TeamInvitation::query().delete().await?;
    let made = team_invitations::start_over(&digest, "Anna", &password().await?).await?;
    assert!(matches!(made, Registered::Gone));
    start_over().await.assert_redirect_to(INVITATION);
    assert!(is_as_before().await?);
    assert_eq!(team_role(&early, &team).await?, None);
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_right_code_waits_ten_minutes_for_the_decision(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_second();
    let (early, _, browser) = proved(&app, &mail).await?;
    let on = json!({ "waiting": waiting(&app, &browser).await });
    app.travel(invitation_codes::MINUTES.minutes());
    visit(&app, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "account");
    app.post("/invitation/replacement")
        .with_cookies_from(&browser)
        .json(on)
        .await
        .assert_redirect_to(INVITATION);
    assert_eq!(User::find_or_fail(early.id).await?.name, early.name);
    visit(&app, &browser)
        .await
        .assert_inertia()
        .equals("invitation.next", "account");
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_waiting_account_is_kept_encrypted(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let (owner, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    let asked = asks(&app, &browser, "Anna Example").await;
    let kept = asked.session("team_invitation_account").unwrap();
    assert!(kept.is_string() && !kept.to_string().contains("Anna Example"));
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn an_email_that_cannot_be_sent_does_not_count(app: Application) -> laravel::Result<()> {
    let http = laravel::http::client::fake().with("*", 403);
    let (owner, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    for _ in 0..12 {
        let refused = asks(&app, &browser, "Anna").await;
        refused.assert_invalid(&["email"]);
        assert!(refused.text().contains("could not be sent"), "{}", refused.text());
    }
    assert!(!http.sent().is_empty());
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn signing_in_after_the_right_code_proves_the_address(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_second();
    let (early, team, browser) = proved(&app, &mail).await?;
    let password = laravel::hash::make(&laravel::hash::Password::from(PASSWORD)).await?;
    update!(User::query().filter(User::id.eq(early.id)) { password }).await?;
    let signed_in = app
        .post("/login")
        .with_cookies_from(&browser)
        .json(json!({ "email": EMAIL, "password": PASSWORD }))
        .await;
    signed_in.assert_redirect_to(INVITATION);
    app.post(INVITATION)
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect_to("/");
    let now = User::find_or_fail(early.id).await?;
    assert!(now.email_verified_at.is_some() && now.name == early.name);
    assert_eq!(team_role(&early, &team).await?, Some(TeamRole::Viewer));
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_form_of_another_invitation_sends_no_code(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (owner, _) = support::owner().await?;
    let link = token(&app, &owner, EMAIL, "viewer").await;
    let browser = open(&app, None, &link).await;
    let other = asks_for(&app, &browser, "Anna", json!(laravel::str::uuid())).await;
    other.assert_redirect_to(INVITATION);
    assert!(codes(&mail).is_empty());
    asks(&app, &browser, "Anna").await.assert_redirect_to(INVITATION);
    assert_eq!(codes(&mail).len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_change_that_began_before_a_sign_out_changes_nothing(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    assert_eq!(user.lock_for_security().await?.id, user.id);
    update!(User::query().filter(User::id.eq(user.id)) { session_version += 1 }).await?;
    assert!(user.lock_for_security().await.is_err());
    let _ = app;
    Ok(())
}

#[laravel::test]
async fn a_link_reveals_no_team_before_the_invitation_is_accepted(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let (owner, team) = support::owner().await?;
    let (user, own) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let hidden = async || {
        for id in [site.public_id, team.public_id] {
            app.get(format!("/sites/{id}"))
                .acting_as(&user)
                .await
                .assert_not_found()
                .assert_dont_see("other_team")
                .assert_dont_see(&team.name);
        }
    };
    hidden().await;
    invite(&app, &owner, &user.email, "viewer")
        .await
        .assert_redirect_to(TEAM);
    hidden().await;
    assert_eq!(User::find_or_fail(user.id).await?.current_team_id, own.id);
    Ok(())
}
