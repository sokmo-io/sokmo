use crate::support::{SignsIn as _, own_database};
use app::http::handlers::two_factor_challenges::PendingLogin;
use app::models::{AuditLog, Team, TeamRole, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use totp_rs::{Builder, Secret};

pub(crate) fn code_for(secret: &str, time: u64) -> String {
    Builder::new()
        .with_secret(Secret::try_from_base32(secret).unwrap_or_else(|_| Secret::from(Vec::new())))
        .build()
        .map(|totp| totp.generate(time).to_string())
        .unwrap_or_default()
}

#[path = "../../database/migrations/2026_12_25_000571_end_unfinished_authenticator_setups.rs"]
mod unfinished_setups;

pub(crate) fn now() -> u64 {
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
    json!({ "two_factor": { "login": PendingLogin::new(user, false) } })
}

const RECOVERY: &str = "/settings/two-factor/recovery-codes";

async fn recovery_version(app: &Application, user: &User) -> String {
    let page = app.get("/settings/security").signed_in_as(user).await;
    page.assert_ok().assert_inertia().page().props["two_factor"]["recovery_version"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn replacement_codes(
    app: &Application,
    user: &User,
    response: &laravel::testing::TestResponse,
) -> laravel::Result<Vec<String>> {
    response.assert_redirect_to("/settings/security");
    let current = User::find_or_fail(user.id).await?;
    let page = app
        .get("/settings/security")
        .acting_as(&current)
        .with_cookies_from(response)
        .await;
    let shown = page.assert_ok().assert_inertia();
    let codes: Vec<String> = serde_json::from_value(shown.page().flash["recovery_codes"].clone())?;
    assert_eq!(codes.len(), 8);
    let hashes: Vec<_> = codes
        .iter()
        .map(|code| app::services::two_factor::hash_code(code))
        .collect();
    assert!(current.two_factor_recovery_codes.as_deref() == Some(&hashes));
    let again = app
        .get("/settings/security")
        .acting_as(&current)
        .with_cookies_from(&page)
        .await;
    assert!(again.assert_inertia().page().flash.get("recovery_codes").is_none());
    Ok(codes)
}

#[laravel::test]
async fn replacing_recovery_codes_retires_the_old_set(app: Application) -> laravel::Result<()> {
    let (user, _) = owner_with_two_factor().await?;
    let version = recovery_version(&app, &user).await;
    let response = app
        .post(RECOVERY)
        .signed_in_as(&user)
        .form([("recovery_version", version)])
        .await;
    let codes = replacement_codes(&app, &user, &response).await?;
    let diary = app.get("/audit?q=two_factor.recovery_codes").signed_in_as(&user).await;
    let entries = diary.assert_inertia().page().props["entries"].clone();
    assert_eq!(entries[0]["meta"]["words"], "replaced their recovery codes.");
    assert_eq!(entries[0]["target"], "");
    let sign_in = async |code: &str| {
        app.post("/two-factor-challenge")
            .with_session(pending(&user))
            .form([("recovery_code", code)])
            .await
    };
    sign_in("aaaaa-bbbbb")
        .await
        .assert_invalid(&["recovery_code"])
        .assert_guest();
    sign_in(&codes[0]).await.assert_authenticated_as(&user);
    sign_in(&codes[0])
        .await
        .assert_invalid(&["recovery_code"])
        .assert_guest();
    Ok(())
}

#[laravel::test]
async fn replacing_recovery_codes_requires_a_factor_and_recent_confirmation(app: Application) -> laravel::Result<()> {
    app.post(RECOVERY).await.assert_redirect_to("/login");
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    app.post(RECOVERY)
        .signed_in_as(&user)
        .json(json!({"recovery_version": "none"}))
        .await
        .assert_invalid_messages(&[("recovery_version", "Turn on two-factor sign-in")]);
    assert!(User::find_or_fail(user.id).await?.two_factor_recovery_codes.is_none());

    let (user, _) = owner_with_two_factor().await?;
    app.post(RECOVERY)
        .acting_as(&user)
        .await
        .assert_status(423)
        .assert_header("x-sokmo-confirm", "password code");
    app.freeze_time();
    for version in [
        String::new(),
        "x".repeat(10_000),
        "<script>".into(),
        "stale".into(),
        "old".into(),
    ] {
        app.post(RECOVERY)
            .signed_in_as(&user)
            .json(json!({"recovery_version": version}))
            .await
            .assert_invalid(&["recovery_version"]);
    }
    app.post(RECOVERY)
        .signed_in_as(&user)
        .json(json!({}))
        .await
        .assert_status(429);
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::action.eq("two_factor.recovery_codes"))
            .count()
            .await?,
        0
    );
    Ok(())
}

fn recovery_database() -> Application {
    own_database::app_at(&own_database::address("recovery_codes")).create()
}

#[laravel::test(app = recovery_database)]
async fn replacing_recovery_codes_twice_shows_only_the_winning_set(app: Application) -> laravel::Result<()> {
    own_database::build(&app, "recovery_codes").await;
    let mut user = User::factory().with_role(TeamRole::Owner).create().await?;
    update!(user {
        passkey_handle: Some(laravel::str::uuid7()),
        two_factor_recovery_codes: Some(Vec::<String>::new()),
    })
    .await?;
    let version = recovery_version(&app, &user).await;
    let request = async || {
        app.post(RECOVERY)
            .signed_in_as(&user)
            .json(json!({"recovery_version": version}))
            .await
    };
    let (one, two) = tokio::join!(Box::pin(request()), Box::pin(request()));
    let (winner, refused) = if one.status().is_redirection() {
        (one, two)
    } else {
        (two, one)
    };
    refused
        .assert_status(422)
        .assert_invalid_messages(&[("recovery_version", "changed")]);
    replacement_codes(&app, &user, &winner).await?;
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::action.eq("two_factor.recovery_codes"))
            .count()
            .await?,
        1
    );
    Ok(())
}

#[laravel::test]
async fn turning_two_factor_on_needs_a_working_code(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;

    let setup = app.post("/settings/two-factor").signed_in_as(&user).await;
    setup.assert_redirect_to("/settings/security");
    let started = User::find_or_fail(user.id).await?;
    let secret = started.two_factor_secret.as_deref().or_abort(500)?.clone();
    assert!(!started.has_two_factor());

    app.get("/settings/security")
        .acting_as(&started)
        .with_cookies_from(&setup)
        .await
        .assert_ok()
        // `Settings/Security` has no page file yet (the frontend owns it), so the component is not asserted.
        .assert_inertia()
        .equals("two_factor.pending", true)
        .has("two_factor.setup_seconds_left")
        .equals("two_factor.secret", secret.as_str())
        .has("two_factor.qr_svg")
        .etc();

    app.post("/settings/two-factor/confirm")
        .acting_as(&started)
        .with_cookies_from(&setup)
        .from("/settings/security")
        .form([("code", "invalid")])
        .await
        .assert_redirect_back_with_errors(&["code"]);

    let confirmed = app
        .post("/settings/two-factor/confirm")
        .acting_as(&started)
        .with_cookies_from(&setup)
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
async fn a_team_on_the_panel_server_lands_on_sites_after_the_code(app: Application) -> laravel::Result<()> {
    let (user, secret) = owner_with_two_factor().await?;
    let team = Team::find_or_fail(user.current_team_id).await?;
    crate::support::server_with_site(&team, true).await?;
    let login = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    login.assert_redirect_to("/two-factor-challenge").assert_guest();

    app.post("/two-factor-challenge")
        .with_cookies_from(&login)
        .form([("code", code_for(&secret, now()))])
        .await
        .assert_authenticated_as(&user)
        .assert_redirect_to("/sites");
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

/// The password page was passed, and the code page waits.
async fn halfway(app: &Application, user: &User) -> laravel::testing::TestResponse {
    let halfway = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    halfway.assert_redirect_to("/two-factor-challenge");
    halfway
}

#[laravel::test]
async fn a_half_finished_sign_in_ends_with_the_password_and_with_every_session(
    app: Application,
) -> laravel::Result<()> {
    let (user, secret) = owner_with_two_factor().await?;
    let finish = async |browser: &laravel::testing::TestResponse| {
        app.post("/two-factor-challenge")
            .with_cookies_from(browser)
            .form([("code", code_for(&secret, now()).as_str())])
            .await
    };

    let waiting = halfway(&app, &user).await;
    app.delete("/settings/security/sessions")
        .signed_in_as(&user)
        .await
        .assert_redirect_to("/login");
    finish(&waiting).await.assert_redirect_to("/login").assert_guest();
    let waiting_page = halfway(&app, &User::find_or_fail(user.id).await?).await;

    let user = User::find_or_fail(user.id).await?;
    let waiting = halfway(&app, &user).await;
    app.put("/settings/password")
        .signed_in_as(&user)
        .form([
            ("current_password", "password"),
            ("password", "not-a-real-secret"),
            ("password_confirmation", "not-a-real-secret"),
        ])
        .await
        .assert_redirect_to("/settings/profile");
    app.get("/two-factor-challenge")
        .with_cookies_from(&waiting_page)
        .await
        .assert_redirect_to("/login");
    finish(&waiting)
        .await
        .assert_redirect_to("/login")
        .assert_guest()
        .assert_session_missing("two_factor.login");
    Ok(())
}

#[laravel::test]
async fn a_half_finished_sign_in_waits_ten_minutes(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, secret) = owner_with_two_factor().await?;
    let slow = halfway(&app, &user).await;
    let late = halfway(&app, &user).await;
    app.travel(10.minutes());
    app.post("/two-factor-challenge")
        .with_cookies_from(&slow)
        .form([("code", code_for(&secret, now()).as_str())])
        .await
        .assert_authenticated_as(&user);
    app.travel(1.minute());
    app.post("/two-factor-challenge")
        .with_cookies_from(&late)
        .form([("code", code_for(&secret, now()).as_str())])
        .await
        .assert_redirect_to("/login")
        .assert_guest();
    Ok(())
}

/// The secret that the page shows while the setup waits for its first code.
async fn shown_secret(app: &Application, browser: &laravel::testing::TestResponse) -> Option<String> {
    let page = app.get("/settings/security").with_cookies_from(browser).await;
    let props = page.assert_ok().assert_inertia().page().props.clone();
    let setup = &props["two_factor"];
    assert_eq!(setup["pending"], json!(setup["secret"].is_string()));
    setup["secret"].as_str().map(str::to_owned)
}

#[laravel::test]
async fn only_the_browser_that_started_the_setup_sees_the_secret_and_not_for_long(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let sign_in = async || {
        app.post("/login")
            .form([("email", user.email.as_str()), ("password", "password")])
            .await
    };
    let (here, there) = (sign_in().await, sign_in().await);
    let started = app.post("/settings/two-factor").with_cookies_from(&here).await;
    started.assert_redirect_to("/settings/security");
    let first = shown_secret(&app, &here).await.or_abort(500)?;
    assert_eq!(shown_secret(&app, &there).await, None);
    let confirm = async |browser, secret: &str| {
        app.post("/settings/two-factor/confirm")
            .with_cookies_from(browser)
            .form([("code", code_for(secret, now()).as_str())])
            .await
    };
    confirm(&there, &first).await.assert_invalid(&["code"]);

    // Whoever starts again gets another secret, and the first one is worth nothing.
    app.post("/settings/two-factor").with_cookies_from(&there).await;
    let second = shown_secret(&app, &there).await.or_abort(500)?;
    assert_ne!(first, second);
    assert_eq!(shown_secret(&app, &here).await, None);
    confirm(&here, &second).await.assert_invalid(&["code"]);

    app.travel(16.minutes());
    assert_eq!(shown_secret(&app, &there).await, None);
    app.post("/confirm")
        .with_cookies_from(&there)
        .json(json!({"password": "password"}))
        .await
        .assert_no_content();
    assert_eq!(shown_secret(&app, &there).await, None);
    confirm(&there, &second).await.assert_invalid(&["code"]);
    assert!(!User::find_or_fail(user.id).await?.has_two_factor());
    Ok(())
}

#[laravel::test]
async fn a_new_password_and_signing_out_everywhere_end_a_waiting_setup(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let start = async || -> laravel::Result<User> {
        let user = User::find_or_fail(user.id).await?;
        app.post("/settings/two-factor").signed_in_as(&user).await;
        let user = User::find_or_fail(user.id).await?;
        assert!(user.two_factor_secret.is_some());
        Ok(user)
    };
    app.delete("/settings/security/sessions")
        .signed_in_as(&start().await?)
        .await
        .assert_redirect_to("/login");
    assert!(User::find_or_fail(user.id).await?.two_factor_secret.is_none());
    app.put("/settings/password")
        .signed_in_as(&start().await?)
        .form([
            ("current_password", "password"),
            ("password", "not-a-real-secret"),
            ("password_confirmation", "not-a-real-secret"),
        ])
        .await
        .assert_redirect_to("/settings/profile");
    assert!(User::find_or_fail(user.id).await?.two_factor_secret.is_none());
    Ok(())
}

#[laravel::test]
async fn setups_from_before_end_and_finished_ones_stay(_app: Application) -> laravel::Result<()> {
    let (finished, secret) = owner_with_two_factor().await?;
    let mut waiting = User::factory().with_role(TeamRole::Owner).create().await?;
    update!(waiting {
        two_factor_secret: Some(secret.as_str())
    })
    .await?;
    laravel::db::transaction(async |tx| unfinished_setups::migrate(tx).await).await?;
    assert!(User::find_or_fail(waiting.id).await?.two_factor_secret.is_none());
    assert!(User::find_or_fail(finished.id).await?.has_totp());
    Ok(())
}

/// The confirmation can end before the setup does. The setup waits, and shows again after a new one.
#[laravel::test]
async fn a_setup_goes_on_after_a_new_confirmation(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let login = json!({"email": user.email, "password": "password"});
    let browser = app.post("/login").json(login).await;
    app.travel(14.minutes());
    app.post("/settings/two-factor")
        .with_cookies_from(&browser)
        .await
        .assert_redirect_to("/settings/security");
    let secret = User::find_or_fail(user.id).await?.two_factor_secret.or_abort(500)?;
    app.travel(2.minutes());
    app.get("/settings/security")
        .with_cookies_from(&browser)
        .await
        .assert_dont_see(&secret)
        .assert_inertia()
        .equals("two_factor.pending", false)
        .equals("two_factor.paused", true);

    let go_on = async || {
        let request = app.post("/settings/two-factor/continue").from("/settings/security");
        request.with_cookies_from(&browser).await
    };
    go_on().await.assert_status(423);
    app.post("/confirm")
        .with_cookies_from(&browser)
        .json(json!({"password": "password"}))
        .await
        .assert_successful();
    go_on().await.assert_redirect_to("/settings/security");
    app.get("/settings/security")
        .with_cookies_from(&browser)
        .await
        .assert_inertia()
        .equals("two_factor.pending", true)
        .equals("two_factor.paused", false)
        .equals("two_factor.setup_seconds_left", 13 * 60)
        .equals("two_factor.secret", secret.as_str());

    app.travel(14.minutes());
    go_on().await.assert_redirect_back_with_errors(&["code"]);
    Ok(())
}
