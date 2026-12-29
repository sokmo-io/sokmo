use crate::support;

use crate::support::SignsIn as _;
use app::models::{AccessToken, Membership, Server, Site, SshKey, TeamInvitation, TeamRole, User};
use app::services::trusted_devices::cookie_name;
use app::services::two_factor;
use laravel::model::{create, joined, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use totp_rs::{Builder, Secret};

const METHODS: &str = "x-sokmo-confirm";
const ADD_KEY: &str = "/settings/ssh-keys";

fn requiring_two_factor() -> Application {
    app::testing::configure()
        .with_env("SOKMO_REQUIRE_TWO_FACTOR", "true")
        .create()
}

async fn sign_in(app: &Application, user: &User, remember: bool) -> TestResponse {
    let response = app
        .post("/login")
        .json(json!({"email": user.email, "password": "password", "remember": remember}))
        .await;
    response.assert_authenticated_as(user);
    response
}

/// Tries a sensitive action. Its form is empty, so 422 means it got past the confirmation.
async fn try_it(app: &Application, browser: &TestResponse) -> TestResponse {
    app.post(ADD_KEY).with_cookies_from(browser).json(json!({})).await
}

async fn confirm(app: &Application, browser: &TestResponse, proof: serde_json::Value) -> TestResponse {
    app.post("/confirm").with_cookies_from(browser).json(proof).await
}

async fn turn_on_two_factor(user: &mut User) -> laravel::Result<String> {
    let secret = two_factor::new_secret();
    update!(user {
        two_factor_secret: Some(secret.as_str()),
        two_factor_confirmed_at: laravel::now(),
        two_factor_recovery_codes: Some(vec![two_factor::hash_code("aaaaa-bbbbb")]),
    })
    .await?;
    Ok(secret)
}

fn code_for(secret: &str) -> String {
    let now = laravel::now().timestamp().as_second().try_into().unwrap();
    Builder::new()
        .with_secret(Secret::try_from_base32(secret).unwrap())
        .build()
        .unwrap()
        .generate(now)
        .to_string()
}

#[laravel::test]
async fn every_sensitive_action_asks_first_and_changes_nothing(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let (site_url, server_url) = (
        format!("/sites/{}", site.public_id),
        format!("/servers/{}", server.public_id),
    );
    let key = json!({"name": "Laptop", "public_key": "ssh-ed25519 AAAA"});
    let member = User::factory().create().current_team_id(team.id).await?;
    member
        .teams()
        .attach((
            team.id,
            joined!(Membership {
                role: TeamRole::Deployer
            }),
        ))
        .await?;
    let member_url = format!(
        "/settings/team/members/{}",
        member.teams().joined().find(team.id).await?.unwrap().join.public_id
    );
    let invitation = create!(TeamInvitation {
        team_id: team.id,
        invited_by_id: user.id,
        email: "ben@example.com",
        role: TeamRole::Viewer,
        token_hash: "x",
        expires_at: laravel::now().plus(7.days()).timestamp(),
    })
    .await?;

    for (method, url, body) in [
        (
            "POST",
            format!("{site_url}/environment/reveal"),
            json!({"key": "APP_ENV"}),
        ),
        (
            "POST",
            format!("{site_url}/environment"),
            json!({"key": "APP_ENV", "value": "local"}),
        ),
        (
            "POST",
            format!("{site_url}/environment/import"),
            json!({"entries": [{"key": "APP_ENV", "value": "local"}]}),
        ),
        ("POST", format!("{site_url}/database/login"), json!({"purpose": "show"})),
        (
            "POST",
            format!("{site_url}/database/logins"),
            json!({"label": "Monthly report", "access": "read"}),
        ),
        ("POST", format!("{site_url}/database/password"), json!({})),
        ("POST", format!("{site_url}/database/password/1/retry"), json!({})),
        ("POST", "/servers/droplets".to_owned(), json!({})),
        ("POST", format!("{server_url}/droplet"), json!({})),
        ("PUT", "/digitalocean".to_owned(), json!({"api_token": "x"})),
        ("DELETE", "/digitalocean".to_owned(), json!({})),
        ("POST", ADD_KEY.to_owned(), key.clone()),
        ("POST", format!("{site_url}/ssh-keys"), json!({"ssh_key_id": 1})),
        ("POST", format!("{server_url}/root-keys"), key.clone()),
        (
            "POST",
            format!("{server_url}/root-keys/claim"),
            json!({"fingerprint": "x"}),
        ),
        ("POST", "/settings/two-factor".to_owned(), json!({})),
        (
            "POST",
            "/settings/two-factor/confirm".to_owned(),
            json!({"code": "123456"}),
        ),
        ("POST", "/settings/security/passkeys/options".to_owned(), json!({})),
        (
            "POST",
            "/settings/security/passkeys".to_owned(),
            json!({"name": "x", "credential": "{}"}),
        ),
        (
            "POST",
            "/agents/tokens".to_owned(),
            json!({"name": "ci", "scope": "read"}),
        ),
        (
            "POST",
            "/settings/team/invitations".to_owned(),
            json!({"email": "anna@example.com", "role": "viewer"}),
        ),
        (
            "POST",
            format!("/settings/team/invitations/{}/link", invitation.public_id),
            json!({}),
        ),
        ("PUT", member_url.clone(), json!({"role": "viewer"})),
        ("DELETE", member_url.clone(), json!({})),
        (
            "DELETE",
            site_url.clone(),
            json!({"confirmation": site.name, "forget": false}),
        ),
        ("DELETE", server_url.clone(), json!({})),
    ] {
        let request = match method {
            "DELETE" => app.delete(&url),
            "PUT" => app.put(&url),
            _ => app.post(&url),
        };
        request
            .acting_as(&user)
            .json(body)
            .await
            .assert_status(423)
            .assert_header(METHODS, "password");
    }

    app.assert_model_exists(&site).await;
    app.assert_model_exists(&server).await;
    assert_eq!(SshKey::query().count().await?, 0);
    assert_eq!(TeamInvitation::query().pluck(TeamInvitation::token_hash).await?, ["x"]);
    assert_eq!(
        member.teams().joined().find(team.id).await?.unwrap().join.role,
        TeamRole::Deployer
    );
    assert_eq!(AccessToken::query().count().await?, 0);
    let user = User::find_or_fail(user.id).await?;
    assert!(user.two_factor_secret.is_none() && user.passkey_handle.is_none());
    Ok(())
}

#[laravel::test]
async fn guests_go_to_sign_in_and_are_never_asked(app: Application) {
    app.post(ADD_KEY).await.assert_redirect_to("/login");
    app.post("/confirm").await.assert_redirect_to("/login");
    app.post("/confirm/passkey/options").await.assert_redirect_to("/login");
}

#[laravel::test]
async fn a_confirmation_lasts_fifteen_minutes(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, _) = support::owner().await?;
    // Typing the password to sign in counts.
    let browser = sign_in(&app, &user, false).await;
    app.travel(15.minutes());
    try_it(&app, &browser).await.assert_status(422);
    app.travel(1.second());
    try_it(&app, &browser).await.assert_status(423);

    confirm(&app, &browser, json!({"password": "wrong"}))
        .await
        .assert_invalid(&["password"]);
    confirm(&app, &browser, json!({})).await.assert_invalid(&["password"]);
    try_it(&app, &browser).await.assert_status(423);

    confirm(&app, &browser, json!({"password": "password"}))
        .await
        .assert_no_content();
    try_it(&app, &browser).await.assert_status(422);
    app.travel(15.minutes()).travel(1.second());
    try_it(&app, &browser).await.assert_status(423);
    Ok(())
}

#[laravel::test]
async fn a_remembered_device_is_signed_in_but_has_to_confirm(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let signed_in = sign_in(&app, &user, true).await;
    let cookie = signed_in.cookie(&cookie_name()).unwrap();

    let back = app.get("/").cookie(&cookie_name(), &cookie).await;
    back.assert_ok().assert_authenticated_as(&user);
    try_it(&app, &back).await.assert_status(423);
    // Not even when the sensitive action itself is what brings the session back.
    app.post(ADD_KEY)
        .cookie(&cookie_name(), back.cookie(&cookie_name()).unwrap())
        .json(json!({}))
        .await
        .assert_status(423);
    Ok(())
}

#[laravel::test]
async fn a_code_confirms_once_and_a_recovery_code_does_not(app: Application) -> laravel::Result<()> {
    let (mut user, _) = support::owner().await?;
    let secret = turn_on_two_factor(&mut user).await?;
    let page = app.get("/").acting_as(&user).await;
    let ask = async || {
        app.post(ADD_KEY)
            .acting_as(&user)
            .with_cookies_from(&page)
            .json(json!({}))
            .await
    };
    let answer = async |proof: serde_json::Value| {
        app.post("/confirm")
            .acting_as(&user)
            .with_cookies_from(&page)
            .json(proof)
            .await
    };
    ask().await.assert_status(423).assert_header(METHODS, "password code");
    for wrong in ["000000", "aaaaa-bbbbb"] {
        answer(json!({"code": wrong})).await.assert_invalid(&["code"]);
    }
    answer(json!({"code": "", "recovery_code": "aaaaa-bbbbb"}))
        .await
        .assert_status(422);
    ask().await.assert_status(423);

    let code = code_for(&secret);
    answer(json!({"code": code})).await.assert_no_content();
    ask().await.assert_status(422);
    answer(json!({"code": code})).await.assert_invalid(&["code"]);
    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.two_factor_recovery_codes.unwrap().len(), 1);
    Ok(())
}

#[laravel::test]
async fn guessing_to_confirm_is_limited_per_person(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, _) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let browser = sign_in(&app, &user, false).await;
    // From different addresses: the limit follows the person.
    for ip in 1..=5 {
        app.post("/confirm")
            .with_cookies_from(&browser)
            .with_ip([203, 0, 113, ip])
            .json(json!({"password": "wrong"}))
            .await
            .assert_invalid_messages(&[("password", "That password is not right.")]);
    }
    confirm(&app, &browser, json!({"password": "password"}))
        .await
        .assert_invalid(&["password"]);
    app.post("/confirm")
        .acting_as(&other)
        .json(json!({"password": "password"}))
        .await
        .assert_no_content();

    app.travel(1.minute());
    confirm(&app, &browser, json!({"password": "password"}))
        .await
        .assert_no_content();
    Ok(())
}

#[laravel::test]
async fn password_checks_in_settings_are_limited_too(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let (user, _) = support::owner().await?;
    for _ in 0..5 {
        app.delete("/settings/two-factor")
            .signed_in_as(&user)
            .json(json!({"password": "wrong"}))
            .await
            .assert_invalid(&["password"]);
    }
    app.put("/settings/password")
        .signed_in_as(&user)
        .json(json!({"current_password": "wrong"}))
        .await
        .assert_status(429);
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn an_owner_who_must_set_up_two_factor_can_confirm(app: Application) -> laravel::Result<()> {
    let (user, _) = support::member(TeamRole::Owner).await?;
    app.post("/confirm")
        .acting_as(&user)
        .json(json!({"password": "password"}))
        .await
        .assert_no_content();
    Ok(())
}

#[laravel::test]
async fn the_panel_gets_the_header_on_a_page_visit_too(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    app.post(ADD_KEY)
        .acting_as(&user)
        .header("x-inertia", "true")
        .form([("name", "Laptop")])
        .await
        .assert_status(423)
        .assert_header(METHODS, "password");
    Ok(())
}
