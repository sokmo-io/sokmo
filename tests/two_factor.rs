mod support;

use app::models::{TeamRole, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use support::SignsIn as _;
use totp_rs::{Builder, Secret};

fn code_for(secret: &str, time: u64) -> String {
    Builder::new()
        .with_secret(Secret::try_from_base32(secret).unwrap_or_else(|_| Secret::from(Vec::new())))
        .build()
        .map(|totp| totp.generate(time).to_string())
        .unwrap_or_default()
}

fn now() -> u64 {
    laravel::now().timestamp().as_second().try_into().unwrap()
}

/// An owner with two-factor sign-in on, and their secret.
async fn owner_with_two_factor() -> laravel::Result<(User, String)> {
    let mut user = User::factory().with_role(TeamRole::Owner).create().await?;
    let secret = app::services::two_factor::new_secret();
    let hashes = vec![app::services::two_factor::hash_code("aaaaa-bbbbb")];
    update!(user {
        two_factor_secret: Some(secret.as_str()),
        two_factor_confirmed_at: laravel::now(),
        two_factor_recovery_codes: Some(hashes),
    })
    .await?;

    Ok((user, secret))
}

fn pending(user: &User) -> serde_json::Value {
    json!({ "two_factor": { "login": { "user_id": user.id, "remember": false, "challenge_id": laravel::str::random(32) } } })
}

#[laravel::test]
async fn turning_two_factor_on_needs_a_working_code(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;

    app.post("/settings/two-factor")
        .signed_in_as(&user)
        .await
        .assert_redirect_to("/settings/security");
    let started = User::find_or_fail(user.id).await?;
    let secret = started.two_factor_secret.as_deref().or_abort(500)?.clone();
    assert!(!started.has_two_factor());

    app.get("/settings/security")
        .acting_as(&started)
        .await
        .assert_ok()
        // `Settings/Security` has no page file yet (the frontend owns it), so the component is not asserted.
        .assert_inertia()
        .equals("two_factor.pending", true)
        .equals("two_factor.secret", secret.as_str())
        .has("two_factor.qr_svg")
        .etc();

    app.post("/settings/two-factor/confirm")
        .signed_in_as(&started)
        .from("/settings/security")
        .form([("code", "invalid")])
        .await
        .assert_redirect_back_with_errors(&["code"]);

    let confirmed = app
        .post("/settings/two-factor/confirm")
        .signed_in_as(&started)
        .form([("code", code_for(&secret, now()).as_str())])
        .await;
    confirmed.assert_redirect_to("/settings/security");

    let enabled = User::find_or_fail(user.id).await?;
    let shown = app
        .get("/settings/security")
        .acting_as(&enabled)
        .with_cookies_from(&confirmed)
        .await;
    let page = shown.assert_ok().assert_inertia();
    let codes = page
        .page()
        .flash
        .get("recovery_codes")
        .and_then(|codes| codes.as_array())
        .map_or(0, Vec::len);
    assert_eq!(codes, 8, "the recovery codes are shown once");

    assert!(enabled.has_two_factor());
    assert_eq!(enabled.two_factor_recovery_codes.as_deref().map_or(0, Vec::len), 8);

    Ok(())
}

#[laravel::test]
async fn sign_in_asks_for_the_code_and_accepts_it_once(app: Application) -> laravel::Result<()> {
    let (user, secret) = owner_with_two_factor().await?;

    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/two-factor-challenge")
        .assert_guest()
        .assert_session_present("two_factor.login");

    let code = code_for(&secret, now());
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("code", code.as_str())])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    // The same code cannot be replayed.
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .from("/two-factor-challenge")
        .form([("code", code.as_str())])
        .await
        .assert_redirect_back_with_errors(&["code"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn a_recovery_code_signs_in_once(app: Application) -> laravel::Result<()> {
    let (user, _) = owner_with_two_factor().await?;

    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("recovery_code", "AAAAA-BBBBB")])
        .await
        .assert_authenticated_as(&user);

    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .from("/two-factor-challenge")
        .form([("recovery_code", "aaaaa-bbbbb")])
        .await
        .assert_redirect_back_with_errors(&["recovery_code"]);

    Ok(())
}

/// Five wrong codes a minute per user, whichever session they come from; then even the right
/// code is refused until the limit recovers.
#[laravel::test]
async fn the_code_page_is_throttled_per_user(app: Application) -> laravel::Result<()> {
    let (user, secret) = owner_with_two_factor().await?;

    for ip in 1..=5 {
        app.post("/two-factor-challenge")
            .with_ip([198, 51, 100, ip])
            .with_session(pending(&user))
            .form([("code", "not-a-code")])
            .await
            .assert_invalid_messages(&[("code", "not valid")]);
    }

    let code = code_for(&secret, now());
    app.post("/two-factor-challenge")
        .with_ip([198, 51, 100, 6])
        .with_session(pending(&user))
        .form([("code", code.as_str())])
        .await
        .assert_invalid_messages(&[("code", "Too many tries")])
        .assert_guest();
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("recovery_code", "aaaaa-bbbbb")])
        .await
        .assert_invalid_messages(&[("code", "Too many tries")])
        .assert_guest();

    app.travel(2.minutes());
    let code = code_for(&secret, now());
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("code", code.as_str())])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    Ok(())
}

#[laravel::test]
async fn the_challenge_needs_a_password_first(app: Application) -> laravel::Result<()> {
    app.get("/two-factor-challenge").await.assert_redirect_to("/login");

    Ok(())
}

#[laravel::test]
async fn turning_two_factor_off_needs_the_password(app: Application) -> laravel::Result<()> {
    let (user, _) = owner_with_two_factor().await?;

    app.delete("/settings/two-factor")
        .acting_as(&user)
        .from("/settings/security")
        .form([("password", "wrong-password")])
        .await
        .assert_redirect_back_with_errors(&["password"]);
    assert!(User::find_or_fail(user.id).await?.has_two_factor());

    app.delete("/settings/two-factor")
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_redirect_to("/settings/security");
    assert!(!User::find_or_fail(user.id).await?.has_two_factor());

    Ok(())
}

#[laravel::test]
async fn five_failures_require_the_password_again(app: Application) -> laravel::Result<()> {
    let (user, _) = owner_with_two_factor().await?;
    let mut response = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    response.assert_redirect_to("/two-factor-challenge");
    for attempt in 1..=5 {
        response = app
            .post("/two-factor-challenge")
            .with_cookies_from(&response)
            .from("/two-factor-challenge")
            .form([("code", "wrong")])
            .await;
        if attempt < 5 {
            response
                .assert_redirect_back_with_errors(&["code"])
                .assert_session_present("two_factor.login");
        }
    }
    response
        .assert_redirect_to("/login")
        .assert_session_missing("two_factor.login")
        .assert_guest();
    app.travel(2.minutes());
    app.post("/two-factor-challenge")
        .with_cookies_from(&response)
        .form([("recovery_code", "aaaaa-bbbbb")])
        .await
        .assert_redirect_to("/login")
        .assert_guest();
    Ok(())
}

#[laravel::test]
async fn hourly_limit_survives_new_sessions_and_minute_windows(app: Application) -> laravel::Result<()> {
    let (user, _) = owner_with_two_factor().await?;
    for _ in 0..4 {
        for _ in 0..5 {
            app.post("/two-factor-challenge")
                .with_session(pending(&user))
                .form([("code", "wrong")])
                .await
                .assert_invalid_messages(&[("code", "not valid")]);
        }
        app.travel(2.minutes());
    }
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("recovery_code", "aaaaa-bbbbb")])
        .await
        .assert_invalid_messages(&[("code", "Too many tries")])
        .assert_guest();
    app.travel(1.hours());
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("recovery_code", "aaaaa-bbbbb")])
        .await
        .assert_authenticated_as(&user);
    Ok(())
}

#[laravel::test]
async fn a_code_two_steps_old_is_refused(app: Application) -> laravel::Result<()> {
    let (user, secret) = owner_with_two_factor().await?;
    let code = code_for(&secret, now());
    app.travel(60.seconds());
    app.post("/two-factor-challenge")
        .with_session(pending(&user))
        .form([("code", code)])
        .await
        .assert_invalid_messages(&[("code", "not valid")])
        .assert_guest();
    Ok(())
}
