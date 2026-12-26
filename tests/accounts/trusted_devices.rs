use crate::support;

use crate::support::SignsIn as _;
use app::actions::retention::delete_old_history;
use app::models::{AccessToken, AuditLog, Membership, RememberedDevice, TeamRole, TokenScope, User};
use app::services::trusted_devices::cookie_name;
use app::services::two_factor;
use laravel::model::update;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use totp_rs::{Builder, Secret};

const SECURITY: &str = "/settings/security";
const EVERYWHERE: &str = "/settings/security/sessions";

async fn owner() -> laravel::Result<User> {
    Ok(support::owner().await?.0)
}

async fn sign_in(app: &Application, user: &User, remember: bool) -> TestResponse {
    let response = app
        .post("/login")
        .header("user-agent", "Mozilla/5.0 (Macintosh) Chrome/143.0.0.0 Safari/537.36")
        .json(json!({"email": user.email, "password": "password", "remember": remember}))
        .await;
    response.assert_redirect_to("/").assert_authenticated_as(user);
    response
}

fn device_cookie(response: &TestResponse) -> String {
    response.assert_cookie_present(&cookie_name());
    response.cookie(&cookie_name()).unwrap()
}

/// A browser whose session is gone and that still has this device cookie.
async fn reopen(app: &Application, cookie: &str) -> TestResponse {
    app.get(SECURITY).cookie(&cookie_name(), cookie).await
}

/// The same browser as in `response`, a moment later.
async fn carry_on(app: &Application, response: &TestResponse) -> TestResponse {
    app.get(SECURITY).with_cookies_from(response).await
}

async fn devices(user: &User) -> laravel::Result<Vec<RememberedDevice>> {
    RememberedDevice::query()
        .filter(RememberedDevice::user_id.eq(user.id))
        .order_by(RememberedDevice::id)
        .get()
        .await
}

async fn diary(action: &str) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query().filter(AuditLog::action.eq(action)).get().await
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
async fn staying_signed_in_is_off_unless_asked_for(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_authenticated_as(&user)
        .assert_cookie_expired(&cookie_name())
        .assert_cookie_missing("remember_web");
    assert!(devices(&user).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_remembered_device_signs_in_again_with_a_new_secret_each_time(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let first = sign_in(&app, &user, true).await;
    first.assert_cookie_missing("remember_web");
    let cookie = device_cookie(&first);
    let (id, secret) = cookie.split_once('.').unwrap();

    let saved = devices(&user).await?.remove(0);
    assert_eq!(saved.public_id.to_string(), id);
    assert_eq!(saved.name, "Chrome on macOS");
    assert_eq!(secret.len(), 64);
    assert_ne!(saved.token_hash, secret, "only the hash is stored");
    assert_eq!(saved.token_hash.len(), 64);
    assert_eq!(diary("device.remember").await?.len(), 1);

    app.travel(3.days());
    let back = reopen(&app, &cookie).await;
    back.assert_ok().assert_authenticated_as(&user);
    let next = device_cookie(&back);
    assert_ne!(next, cookie);
    assert!(next.starts_with(id), "it is still the same device");

    carry_on(&app, &back)
        .await
        .assert_ok()
        .assert_cookie_missing(&cookie_name());
    app.travel(3.days());
    reopen(&app, &next).await.assert_ok().assert_authenticated_as(&user);
    assert_eq!(devices(&user).await?.len(), 1);
    Ok(())
}

fn on_https() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.example.com")
        .with_env("SESSION_DOMAIN", "example.com")
        .create()
}

#[laravel::test(app = on_https)]
async fn the_cookie_is_secure_and_for_this_host_only(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let signed_in = sign_in(&app, &user, true).await;
    let header = |response: &TestResponse| {
        response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with("__Host-sokmo_device="))
            .unwrap()
            .to_owned()
    };
    let attributes = |set: &str| -> Vec<String> { set.split("; ").skip(1).map(str::to_owned).collect() };

    let set = header(&signed_in);
    let secret = signed_in.cookie("__Host-sokmo_device").unwrap();
    assert!(
        !set.contains(secret.split_once('.').unwrap().1),
        "the value is encrypted"
    );
    let given = attributes(&set);
    for expected in ["Secure", "HttpOnly", "SameSite=Lax", "Path=/"] {
        assert!(given.iter().any(|value| value == expected), "{expected} in {given:?}");
    }
    // Counted from the moment the device was saved, so a second or two may have passed.
    let max_age = given.iter().find_map(|value| value.strip_prefix("Max-Age=")).unwrap();
    assert!(
        (2_591_940..=2_592_000).contains(&max_age.parse::<i64>().unwrap()),
        "{given:?}"
    );
    assert!(!set.contains("example.com"), "no domain: {given:?}");

    // A browser ignores a removal without the same flags.
    let gone = app.post("/logout").with_cookies_from(&signed_in).await;
    let removed = attributes(&header(&gone));
    for expected in ["Secure", "Path=/", "Max-Age=0"] {
        assert!(
            removed.iter().any(|value| value == expected),
            "{expected} in {removed:?}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn two_tabs_opened_together_both_sign_in_without_an_alarm(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let cookie = device_cookie(&sign_in(&app, &user, true).await);
    app.travel(1.day());

    let first = reopen(&app, &cookie).await;
    let second = reopen(&app, &cookie).await;
    first.assert_ok().assert_authenticated_as(&user);
    second
        .assert_ok()
        .assert_authenticated_as(&user)
        .assert_cookie_missing(&cookie_name());

    // Both go on, and the browser keeps the first tab's cookie.
    carry_on(&app, &first).await.assert_ok();
    carry_on(&app, &second).await.assert_ok();
    app.travel(1.day());
    reopen(&app, &device_cookie(&first)).await.assert_ok();
    assert!(diary("device.reuse").await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn an_old_token_forgets_the_device_and_goes_in_the_diary(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let stolen = device_cookie(&sign_in(&app, &user, true).await);
    let other = device_cookie(&sign_in(&app, &user, true).await);
    app.travel(1.day());
    let thief = reopen(&app, &stolen).await;
    carry_on(&app, &thief).await.assert_ok();

    app.travel(2.minutes());
    reopen(&app, &stolen)
        .await
        .assert_redirect_to("/login")
        .assert_guest()
        .assert_cookie_expired(&cookie_name());

    // Whoever holds the newer copy is out as well, in the open session and later.
    carry_on(&app, &thief).await.assert_redirect_to("/login");
    reopen(&app, &device_cookie(&thief)).await.assert_redirect_to("/login");
    // The user's other device is not touched.
    reopen(&app, &other).await.assert_ok();

    let entries = diary("device.reuse").await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].actor_name, "Sokmo");
    app.get("/").signed_in_as(&user).await.assert_ok().assert_see(&format!(
        "signed out Chrome on macOS ({}), because an old copy of its sign-in was used.",
        user.name
    ));
    Ok(())
}

#[laravel::test]
async fn a_lost_response_is_not_mistaken_for_theft(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let cookie = device_cookie(&sign_in(&app, &user, true).await);
    app.travel(1.day());
    // The connection drops, so the browser never gets this one.
    let lost = reopen(&app, &cookie).await;

    app.travel(10.minutes());
    let back = reopen(&app, &cookie).await;
    back.assert_ok().assert_authenticated_as(&user);
    assert_ne!(device_cookie(&back), device_cookie(&lost));
    assert!(diary("device.reuse").await?.is_empty());

    // If someone did keep that answer, its session ends, and using its secret is the alarm.
    app.get(SECURITY)
        .with_cookies_from(&lost)
        .await
        .assert_redirect_to("/login");
    assert_eq!(diary("device.reuse").await?.len(), 1);
    assert!(devices(&user).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn thirty_days_count_from_the_sign_in_however_often_it_is_used(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = owner().await?;
    let mut cookie = device_cookie(&sign_in(&app, &user, true).await);
    let ends = devices(&user).await?[0].expires_at;
    assert_eq!(ends, laravel::now().timestamp() + 720.hours());

    for _ in 0..2 {
        app.travel(10.days());
        cookie = device_cookie(&reopen(&app, &cookie).await);
        assert_eq!(devices(&user).await?[0].expires_at, ends);
    }
    app.travel((10 * 24 * 60 - 1).minutes());
    let last = reopen(&app, &cookie).await;
    last.assert_ok();

    // A session it started ends with it, even while it is in use.
    app.travel(2.minutes());
    carry_on(&app, &last).await.assert_redirect_to("/login");
    reopen(&app, &device_cookie(&last))
        .await
        .assert_redirect_to("/login")
        .assert_cookie_expired(&cookie_name());
    assert!(diary("device.reuse").await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_planted_cookie_is_never_taken_over_at_sign_in(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let attacker = owner().await?;
    let planted = device_cookie(&sign_in(&app, &attacker, true).await);
    RememberedDevice::query().delete().await?;

    let response = app
        .post("/login")
        .cookie(&cookie_name(), &planted)
        .json(json!({"email": user.email, "password": "password", "remember": true}))
        .await;
    let fresh = device_cookie(&response);
    assert_ne!(fresh.split_once('.').unwrap().0, planted.split_once('.').unwrap().0);
    assert_ne!(fresh.split_once('.').unwrap().1, planted.split_once('.').unwrap().1);
    reopen(&app, &planted).await.assert_redirect_to("/login");

    for broken in ["", ".", "x.y", "00000000-0000-0000-0000-000000000000.", &fresh[..40]] {
        reopen(&app, broken)
            .await
            .assert_redirect_to("/login")
            .assert_cookie_expired(&cookie_name());
    }
    Ok(())
}

#[laravel::test]
async fn signing_out_forgets_the_device(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let here = sign_in(&app, &user, true).await;
    let there = sign_in(&app, &user, true).await;
    app.post("/logout")
        .with_cookies_from(&here)
        .await
        .assert_redirect_to("/login")
        .assert_guest()
        .assert_cookie_expired(&cookie_name());

    reopen(&app, &device_cookie(&here)).await.assert_redirect_to("/login");
    reopen(&app, &device_cookie(&there)).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn a_new_password_forgets_every_device_and_the_last_confirmation(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let here = sign_in(&app, &user, true).await;
    let there = sign_in(&app, &user, true).await;
    let plain = sign_in(&app, &user, false).await;

    let changed = app
        .put("/settings/password")
        .with_cookies_from(&here)
        .form([
            ("current_password", "password"),
            ("password", "a-much-longer-password"),
            ("password_confirmation", "a-much-longer-password"),
        ])
        .await;
    changed
        .assert_redirect_to("/settings/profile")
        .assert_cookie_expired(&cookie_name());
    assert!(devices(&user).await?.is_empty());

    carry_on(&app, &changed).await.assert_ok();
    for other in [&there, &plain] {
        carry_on(&app, other).await.assert_redirect_to("/login");
    }
    reopen(&app, &device_cookie(&there)).await.assert_redirect_to("/login");
    app.post("/settings/ssh-keys")
        .with_cookies_from(&changed)
        .json(json!({}))
        .await
        .assert_status(423);
    Ok(())
}

#[laravel::test]
async fn a_password_changed_outside_the_panel_also_ends_the_device(app: Application) -> laravel::Result<()> {
    let mut user = owner().await?;
    let cookie = device_cookie(&sign_in(&app, &user, true).await);
    update!(user {
        password: "another-password"
    })
    .await?;
    reopen(&app, &cookie).await.assert_redirect_to("/login").assert_guest();
    assert!(devices(&user).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn changing_two_factor_forgets_every_device_but_not_this_session(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let here = sign_in(&app, &user, true).await;
    let there = sign_in(&app, &user, true).await;
    app.post("/settings/two-factor").with_cookies_from(&here).await;
    let secret = User::find_or_fail(user.id)
        .await?
        .two_factor_secret
        .unwrap()
        .to_string();
    assert_eq!(devices(&user).await?.len(), 2, "only a finished setup changes anything");

    let turned_on = app
        .post("/settings/two-factor/confirm")
        .with_cookies_from(&here)
        .form([("code", code_for(&secret))])
        .await;
    turned_on
        .assert_redirect_to(SECURITY)
        .assert_cookie_expired(&cookie_name());
    assert!(devices(&user).await?.is_empty());
    carry_on(&app, &turned_on).await.assert_ok();
    carry_on(&app, &there).await.assert_redirect_to("/login");
    reopen(&app, &device_cookie(&there)).await.assert_redirect_to("/login");

    let turned_off = app
        .delete("/settings/two-factor")
        .with_cookies_from(&turned_on)
        .form([("password", "password")])
        .await;
    turned_off.assert_redirect_to(SECURITY);
    carry_on(&app, &turned_off).await.assert_ok();
    carry_on(&app, &turned_on).await.assert_redirect_to("/login");
    Ok(())
}

/// A sign-in with "Stay signed in" by someone who is out of their only team a moment later.
async fn remembered_then_out(app: &Application) -> laravel::Result<TestResponse> {
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let signed_in = sign_in(app, &user, true).await;
    user.teams().detach(team.id).await?;
    Ok(signed_in)
}

#[laravel::test]
async fn leaving_every_team_forgets_the_devices(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let signed_in = sign_in(&app, &user, true).await;
    let cookie = device_cookie(&signed_in);
    user.teams().detach(team.id).await?;

    // The session goes on, to the page that says they are in no team.
    let page = carry_on(&app, &signed_in).await;
    page.assert_redirect_to("/no-team").assert_authenticated_as(&user);
    assert!(devices(&user).await?.is_empty());
    carry_on(&app, &page).await.assert_redirect_to("/no-team");

    // The device alone no longer starts one, whether or not it was used since.
    for cookie in [cookie, device_cookie(&remembered_then_out(&app).await?)] {
        reopen(&app, &cookie)
            .await
            .assert_redirect_to("/login")
            .assert_guest()
            .assert_cookie_expired(&cookie_name());
    }
    assert!(RememberedDevice::query().get().await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_member_of_one_remaining_team_stays_remembered(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let (_, second) = support::owner().await?;
    user.teams()
        .attach((
            second.id,
            laravel::model::joined!(Membership { role: TeamRole::Viewer }),
        ))
        .await?;
    let cookie = device_cookie(&sign_in(&app, &user, true).await);
    user.teams().detach(team.id).await?;
    reopen(&app, &cookie).await.assert_authenticated_as(&user);
    Ok(())
}

#[laravel::test]
async fn devices_are_listed_and_signed_out_one_by_one(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let stranger = owner().await?;
    let here = sign_in(&app, &user, true).await;
    let there = sign_in(&app, &user, true).await;
    sign_in(&app, &stranger, true).await;
    let saved = devices(&user).await?;
    let path = |device: &RememberedDevice| format!("/settings/security/devices/{}", device.public_id);

    let page = carry_on(&app, &here).await;
    let props = page.assert_inertia().page().props.clone();
    assert_eq!(props["devices"].as_array().unwrap().len(), 2);
    let mine = props["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["is_current"] == true)
        .unwrap();
    assert_eq!(mine["id"], saved[0].public_id.to_string());
    assert!(mine.get("token_hash").is_none());

    app.delete(path(&devices(&stranger).await?[0]))
        .with_cookies_from(&here)
        .await
        .assert_not_found();
    assert_eq!(devices(&stranger).await?.len(), 1);
    app.delete(path(&saved[1])).await.assert_redirect_to("/login");

    app.delete(path(&saved[1]))
        .with_cookies_from(&here)
        .await
        .assert_redirect_to(SECURITY);
    carry_on(&app, &there).await.assert_redirect_to("/login");
    carry_on(&app, &here).await.assert_ok();

    app.delete(path(&saved[0]))
        .with_cookies_from(&here)
        .await
        .assert_redirect_to("/login")
        .assert_guest()
        .assert_cookie_expired(&cookie_name());
    assert!(devices(&user).await?.is_empty());
    assert_eq!(diary("device.forget").await?.len(), 2);
    Ok(())
}

#[laravel::test]
async fn signing_out_everywhere_ends_every_session_but_no_token(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let stranger = owner().await?;
    let token = AccessToken::issue(&user, "ci", TokenScope::Read).await?;
    let here = sign_in(&app, &user, true).await;
    let there = sign_in(&app, &user, true).await;
    let plain = sign_in(&app, &user, false).await;
    let strangers = sign_in(&app, &stranger, true).await;

    app.delete(EVERYWHERE)
        .with_cookies_from(&here)
        .await
        .assert_redirect_to("/login")
        .assert_guest()
        .assert_cookie_expired(&cookie_name());
    for other in [&here, &there, &plain] {
        carry_on(&app, other).await.assert_redirect_to("/login");
    }
    assert!(devices(&user).await?.is_empty());
    assert_eq!(diary("sessions.revoke").await?.len(), 1);

    carry_on(&app, &strangers).await.assert_ok();
    app.post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(&token.plain_text)
        .body(
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_sites","arguments":{}}})
                .to_string(),
        )
        .await
        .assert_ok();
    // Signing in again works at once.
    let again = sign_in(&app, &User::find_or_fail(user.id).await?, true).await;
    carry_on(&app, &again).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn a_new_device_is_remembered_only_after_the_second_factor(app: Application) -> laravel::Result<()> {
    let mut user = owner().await?;
    let secret = turn_on_two_factor(&mut user).await?;
    let password = app
        .post("/login")
        .json(json!({"email": user.email, "password": "password", "remember": true}))
        .await;
    password
        .assert_redirect_to("/two-factor-challenge")
        .assert_guest()
        .assert_cookie_missing(&cookie_name());
    assert!(devices(&user).await?.is_empty());

    let finished = app
        .post("/two-factor-challenge")
        .with_cookies_from(&password)
        .form([("code", code_for(&secret))])
        .await;
    finished.assert_authenticated_as(&user);
    reopen(&app, &device_cookie(&finished)).await.assert_ok();

    // One remembered device does not open the door for another.
    app.post("/login")
        .json(json!({"email": user.email, "password": "password", "remember": true}))
        .await
        .assert_redirect_to("/two-factor-challenge")
        .assert_guest();
    assert_eq!(devices(&user).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn the_diary_reads_as_sentences(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    for (action, target, sentence) in [
        (
            "device.remember",
            "Chrome on macOS",
            "chose to stay signed in on Chrome on macOS.",
        ),
        ("device.forget", "Safari on iPhone", "signed out Safari on iPhone."),
        ("sessions.revoke", user.email.as_str(), "signed out everywhere."),
    ] {
        AuditLog::user(&user, action, target, "succeeded", None).await?;
        app.get("/").signed_in_as(&user).await.assert_ok().assert_see(sentence);
    }
    Ok(())
}

#[laravel::test]
async fn expired_devices_are_deleted_once_a_day(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    sign_in(&app, &user, true).await;
    app.travel(20.days());
    sign_in(&app, &user, true).await;
    app.travel(11.days());
    delete_old_history().await?;
    assert_eq!(devices(&user).await?.len(), 1);
    Ok(())
}
