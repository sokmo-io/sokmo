use crate::support;

use crate::support::SignsIn as _;
use crate::support::lost_answers::{app_that_loses_answers, ready};
use app::actions::account_rescues::{self, Asked, RescueEmail};
use app::models::{AccessToken, AccountRescue, AuditLog, Membership, Passkey, Team, TeamRole, TokenScope, User};
use app::services::two_factor;
use laravel::db;
use laravel::http::client;
use laravel::mail;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::testing::{TestCommandResult, TestResponse};

const PAGE: &str = "/rescue";
const PASSWORD: &str = "a-new-long-password";

async fn rescue(app: &Application, words: &[&str]) -> TestCommandResult {
    app.command_args(["sokmo:rescue"].iter().chain(words)).await
}

/// The secret of the link that the command printed.
fn secret(printed: &TestCommandResult) -> String {
    printed.assert_exit_code(0);
    let link = printed.output().lines().find(|line| line.contains("/rescue#")).unwrap();
    let secret = link.split_once('#').unwrap().1;
    assert_eq!(secret.len(), 48);
    secret.to_owned()
}

/// A browser that opens the link.
async fn open(app: &Application, secret: &str) -> TestResponse {
    let opened = app.post("/rescue/link").json(json!({ "token": secret })).await;
    opened.assert_redirect_to(PAGE);
    opened
}

async fn shown(app: &Application, browser: &TestResponse) -> serde_json::Value {
    let page = app.get(PAGE).with_cookies_from(browser).await;
    page.assert_ok().assert_inertia().component("Auth/Rescue");
    page.assert_inertia().page().props["rescue"].clone()
}

/// Saves the password on the page as this browser shows it now.
async fn save(app: &Application, browser: &TestResponse) -> TestResponse {
    let rescue = shown(app, browser).await["id"].as_u64().unwrap_or_default();
    save_for(app, browser, rescue).await
}

async fn save_for(app: &Application, browser: &TestResponse, rescue: u64) -> TestResponse {
    app.post(PAGE)
        .with_cookies_from(browser)
        .json(json!({ "rescue": rescue, "password": PASSWORD, "password_confirmation": PASSWORD }))
        .await
}

async fn signs_in(app: &Application, email: &str, password: &str) -> TestResponse {
    app.post("/login")
        .json(json!({ "email": email, "password": password }))
        .await
}

async fn joins(team: &Team, role: TeamRole) -> laravel::Result<User> {
    let user = User::factory().create().current_team_id(team.id).await?;
    user.teams().attach((team.id, joined!(Membership { role }))).await?;
    Ok(user)
}

async fn with_second_factors(user: &mut User) -> laravel::Result<()> {
    let secret = two_factor::new_secret();
    update!(user {
        two_factor_secret: Some(secret.as_str()),
        two_factor_confirmed_at: laravel::now(),
        two_factor_recovery_codes: Some(vec![two_factor::hash_code("aaaaa-bbbbb")]),
    })
    .await?;
    create!(Passkey {
        user_id: user.id,
        name: "Laptop",
        credential_id: "laptop",
        credential: json!({}),
    })
    .await?;
    Ok(())
}

async fn diary(action: &str) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query().filter(AuditLog::action.eq(action)).get().await
}

fn with_mailer() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

#[laravel::test]
async fn a_link_gives_a_new_password_once(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let other = joins(&team, TeamRole::Admin).await?;
    let printed = rescue(&app, &[&user.email]).await;
    let secret = secret(&printed);
    printed
        .assert_output_contains("once, for 15 minutes")
        .assert_output_contains("sends no email");

    // Nothing changes before the new password is saved.
    assert_eq!(User::find_or_fail(user.id).await?.password, user.password);
    let made = diary("account.rescue_link").await?;
    assert_eq!((made.len(), made[0].team_id), (1, team.id));
    assert_eq!(
        (made[0].actor_name.as_str(), made[0].target.as_str()),
        ("Sokmo", user.name.as_str())
    );

    let browser = open(&app, &secret).await;
    let page = shown(&app, &browser).await;
    assert_eq!(
        (&page["email"], &page["second_factor"], &page["signs_out"]),
        (&json!(user.email), &json!(false), &json!(null))
    );
    let saved = save(&app, &browser).await;
    saved.assert_redirect_to("/login").assert_guest();
    assert_eq!(AccountRescue::query().count().await?, 0);

    let now = User::find_or_fail(user.id).await?;
    assert_eq!(now.session_version, user.session_version + 1);
    signs_in(&app, &user.email, "password").await.assert_invalid(&["email"]);
    signs_in(&app, &user.email, PASSWORD)
        .await
        .assert_authenticated_as(&now);
    let after = User::find_or_fail(other.id).await?;
    assert_eq!(
        (after.password, after.session_version),
        (other.password, other.session_version)
    );
    assert_eq!(diary("account.rescue").await?.len(), 1);

    // The same link in another browser, and once more in this one.
    for browser in [&open(&app, &secret).await, &browser] {
        assert!(shown(&app, browser).await.is_null());
        save(&app, browser).await.assert_invalid(&["rescue"]);
    }
    assert_eq!(User::find_or_fail(user.id).await?.password, now.password);
    Ok(())
}

/// Two connections: both saves have found the open link before either may go on.
#[laravel::test(app = app_that_loses_answers)]
async fn two_browsers_with_one_link_save_one_password(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let (user, team) = support::owner().await?;
    let secret = secret(&rescue(&app, &[&user.email]).await);
    let (one, two) = (open(&app, &secret).await, open(&app, &secret).await);
    let id = shown(&app, &one).await["id"].as_u64().unwrap();

    let held = tokio::sync::Notify::new();
    let hold = db::transaction(async |_| {
        User::query()
            .filter(User::id.eq(user.id))
            .lock_for_update()
            .first()
            .await?;
        held.notify_waiters();
        for _ in 0..500 {
            if waiting().await? == 2 {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the two saves did not meet");
    });
    let saves = async |browser: &TestResponse| {
        held.notified().await;
        save_for(&app, browser, id).await.status().as_u16()
    };
    // The saves listen first.
    let (one, two, held) = tokio::join!(biased; Box::pin(saves(&one)), Box::pin(saves(&two)), Box::pin(hold));
    held?;
    let mut answers = [one, two];
    answers.sort_unstable();
    assert_eq!(answers, [302, 422]);
    let saved = AuditLog::query()
        .filter(AuditLog::action.eq("account.rescue"))
        .filter(AuditLog::team_id.eq(team.id))
        .count()
        .await?;
    assert_eq!(saved, 1);
    assert_eq!(
        User::find_or_fail(user.id).await?.session_version,
        user.session_version + 1
    );
    Ok(())
}

/// How many connections wait for a lock. The second save waits behind the first one.
async fn waiting() -> laravel::Result<i64> {
    // PostgreSQL shows a transaction the same list again otherwise.
    statement("SELECT pg_stat_clear_snapshot()").await?;
    let waiting = db::query!(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'"
    )
    .select_as::<(i64,)>()
    .await?;
    Ok(waiting[0].0)
}

/// One browser has one open link. The page says which account it is for, and saves no other.
#[laravel::test]
async fn a_page_saves_only_the_account_that_it_shows(app: Application) -> laravel::Result<()> {
    let (alex, team) = support::owner().await?;
    let mut sam = joins(&team, TeamRole::Admin).await?;
    with_second_factors(&mut sam).await?;
    let of_alex = secret(&rescue(&app, &[&alex.email]).await);
    let of_sam = secret(&rescue(&app, &[&sam.email, "--second-factor"]).await);
    let unchanged = async |user: &User| -> laravel::Result<bool> {
        let now = User::find_or_fail(user.id).await?;
        Ok(now.password == user.password && now.has_two_factor() == user.has_two_factor())
    };

    let first = open(&app, &of_alex).await;
    let alex_page = shown(&app, &first).await["id"].as_u64().unwrap();
    let second = app
        .post("/rescue/link")
        .with_cookies_from(&first)
        .json(json!({ "token": of_sam }))
        .await;
    save_for(&app, &second, alex_page)
        .await
        .assert_invalid_messages(&[("rescue", "Nothing was saved. Another link was opened")]);
    assert!(unchanged(&alex).await? && unchanged(&sam).await?);

    // The page shows the other account now, and saves that one.
    assert_eq!(shown(&app, &second).await["email"], sam.email);
    let saved = save(&app, &second).await;
    saved.assert_redirect_to("/login");
    assert!(unchanged(&alex).await? && !unchanged(&sam).await?);

    // The older tab says that it saved nothing, and its link still works.
    save_for(&app, &saved, alex_page)
        .await
        .assert_invalid_messages(&[("rescue", "Nothing was saved.")]);
    assert!(unchanged(&alex).await?);
    save(&app, &open(&app, &of_alex).await)
        .await
        .assert_redirect_to("/login");
    assert!(!unchanged(&alex).await?);
    Ok(())
}

#[laravel::test]
async fn emails_that_differ_only_in_capitals_get_no_link(app: Application) -> laravel::Result<()> {
    let (mut user, team) = support::owner().await?;
    update!(user {
        email: "Alex@Example.com"
    })
    .await?;
    let link = secret(&rescue(&app, &["alex@example.com"]).await);
    let browser = open(&app, &link).await;

    // The second account appears between the link and the save.
    let mut second = joins(&team, TeamRole::Admin).await?;
    for email in ["alex@example.com", "ALEX@example.com"] {
        update!(second { email }).await?;
        let again = save(&app, &browser).await;
        again.assert_invalid_messages(&[("rescue", "Another account has the same email in other capital letters")]);
        assert_eq!(User::find_or_fail(user.id).await?.password, user.password);

        for asked in ["Alex@Example.com", email] {
            rescue(&app, &[asked])
                .await
                .assert_exit_code(1)
                .assert_error_output_contains("More than one account has this email")
                .assert_error_output_contains("Alex@Example.com")
                .assert_error_output_contains(email);
        }
    }
    assert!(diary("account.rescue").await?.is_empty());
    assert_eq!(diary("account.rescue_link").await?.len(), 1);
    Ok(())
}

/// Somebody who left the last team can sign in, and then starts one or opens an invitation.
#[laravel::test(app = with_mailer)]
async fn an_account_without_a_team_is_opened_again(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let user = User::factory().create().await?;
    let printed = rescue(&app, &[&user.email]).await;
    save(&app, &open(&app, &secret(&printed)).await)
        .await
        .assert_redirect_to("/login");
    mail.assert_sent_times::<RescueEmail>(1);
    mail.assert_sent_where::<RescueEmail>(|sent| sent.has_to(&user.email));
    let signed_in = signs_in(&app, &user.email, PASSWORD).await;
    signed_in.assert_authenticated_as(&user);
    app.get("/")
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect_to("/no-team");
    Ok(())
}

async fn statement(sql: &'static str) -> laravel::Result<()> {
    db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

/// The password is new when the cache fails, so the person hears that and not of an error.
#[laravel::test(app = app_that_loses_answers)]
async fn a_failing_cache_does_not_hide_the_success(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let (user, _) = support::owner().await?;
    let browser = open(&app, &secret(&rescue(&app, &[&user.email]).await)).await;
    signs_in(&app, &user.email, "wrong").await.assert_invalid(&["email"]);
    statement(
        "CREATE OR REPLACE FUNCTION refuse_login_counts() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RAISE EXCEPTION 'the cache fails'; END $$",
    )
    .await?;
    statement(
        "CREATE TRIGGER refuse_login_counts BEFORE DELETE ON cache
         FOR EACH ROW EXECUTE FUNCTION refuse_login_counts()",
    )
    .await?;
    let refused = laravel::rate_limit::clear(&format!("login-email:{}", user.email))
        .await
        .is_err();
    let saved = save(&app, &browser).await;
    statement("DROP FUNCTION refuse_login_counts CASCADE").await?;

    assert!(refused, "this test no longer reaches the counts");
    saved.assert_redirect_to("/login");
    app.get("/login")
        .with_cookies_from(&saved)
        .await
        .assert_inertia()
        .flash("success", "New password saved. Sign in with it.");
    signs_in(&app, &user.email, PASSWORD).await.assert_redirect_to("/");
    Ok(())
}

#[laravel::test]
async fn a_link_ends(app: Application) -> laravel::Result<()> {
    let (mut user, _) = support::owner().await?;
    let dead = async |secret: &str| shown(&app, &open(&app, secret).await).await.is_null();
    assert!(dead("never-made").await);

    // By a newer one.
    let first = secret(&rescue(&app, &[&user.email]).await);
    let second = secret(&rescue(&app, &[&user.email]).await);
    assert!(dead(&first).await && !dead(&second).await);

    // After "Sign out everywhere", also on a page that is open.
    let browser = open(&app, &second).await;
    app::services::trusted_devices::sign_out_everywhere(&mut user).await?;
    assert!(dead(&second).await);
    save(&app, &browser).await.assert_invalid(&["rescue"]);

    // With a new password.
    let third = secret(&rescue(&app, &[&user.email]).await);
    update!(user {
        password: "another-password"
    })
    .await?;
    assert!(dead(&third).await);

    // After its time.
    let fourth = secret(&rescue(&app, &[&user.email]).await);
    let browser = open(&app, &fourth).await;
    app.travel(14.minutes());
    assert!(!dead(&fourth).await);
    app.travel(2.minutes());
    assert!(dead(&fourth).await && shown(&app, &browser).await.is_null());
    save(&app, &browser).await.assert_invalid(&["rescue"]);
    assert!(diary("account.rescue").await?.is_empty());
    Ok(())
}

fn removed(page: &TestResponse) -> serde_json::Value {
    page.assert_ok().assert_inertia().page().props["two_factor"]["removed"].clone()
}

#[laravel::test]
async fn the_second_factor_goes_only_when_asked(app: Application) -> laravel::Result<()> {
    let (mut user, team) = support::owner().await?;
    with_second_factors(&mut user).await?;

    let printed = rescue(&app, &[&user.email]).await;
    printed.assert_output_contains("The second factor stays.");
    save(&app, &open(&app, &secret(&printed)).await)
        .await
        .assert_redirect_to("/login");
    signs_in(&app, &user.email, PASSWORD)
        .await
        .assert_redirect_to("/two-factor-challenge")
        .assert_guest();
    assert_eq!(Passkey::for_user(user.id).await?.len(), 1);

    let printed = rescue(&app, &[&user.email, "--second-factor"]).await;
    printed.assert_output_contains("removes the passkeys and the authenticator app");
    let browser = open(&app, &secret(&printed)).await;
    assert_eq!(shown(&app, &browser).await["second_factor"], true);
    // Making and opening the link removes nothing.
    assert!(User::find_or_fail(user.id).await?.has_two_factor());
    let saved = save(&app, &browser).await;
    saved
        .assert_redirect_to("/login")
        .assert_session_has("url.intended", "http://localhost/settings/security");
    let now = User::find_or_fail(user.id).await?;
    assert!(!now.has_two_factor() && now.two_factor_secret.is_none() && now.two_factor_recovery_codes.is_none());
    assert!(Passkey::for_user(user.id).await?.is_empty());
    let signed_in = app
        .post("/login")
        .with_cookies_from(&saved)
        .json(json!({ "email": user.email, "password": PASSWORD }))
        .await;
    signed_in
        .assert_redirect_to("/settings/security")
        .assert_authenticated_as(&now);

    // The page says why it opened, to this person only and until there is a new one.
    let security = app.get("/settings/security").with_cookies_from(&signed_in).await;
    assert_eq!(removed(&security), true);
    let other = joins(&team, TeamRole::Viewer).await?;
    let security = app
        .get("/settings/security")
        .signed_in_as(&other)
        .with_session(json!({ "second_factor_removed": user.id }))
        .await;
    assert_eq!(removed(&security), false);
    let mut again = now;
    with_second_factors(&mut again).await?;
    let security = app
        .get("/settings/security")
        .signed_in_as(&again)
        .with_session(json!({ "second_factor_removed": user.id }))
        .await;
    assert_eq!(removed(&security), false);
    security.assert_session_missing("second_factor_removed");

    let words: Vec<_> = diary("account.rescue")
        .await?
        .iter()
        .map(|entry| entry.meta.as_ref().unwrap()["second_factor"].clone())
        .collect();
    assert_eq!(words, [false, true]);
    Ok(())
}

fn on_a_new_server() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://new.example.com"),
            ("SOKMO_REQUIRE_TWO_FACTOR", "true"),
        ])
        .create()
}

/// What step 7 of the recovery file promises: the passkey belongs to the old address, and there is no app.
#[laravel::test(app = on_a_new_server)]
async fn an_owner_with_only_a_passkey_as_second_step_gets_in_at_a_new_address(app: Application) -> laravel::Result<()> {
    let (mut user, _) = support::owner().await?;
    update!(user {
        passkey_handle: Some(laravel::str::uuid())
    })
    .await?;
    create!(Passkey {
        user_id: user.id,
        name: "Laptop",
        credential_id: "of-the-old-address",
        credential: json!({}),
    })
    .await?;
    signs_in(&app, &user.email, "password")
        .await
        .assert_redirect_to("/two-factor-challenge")
        .assert_guest();

    let printed = rescue(&app, &[&user.email, "--second-factor"]).await;
    printed.assert_output_contains("https://new.example.com/rescue#");
    save(&app, &open(&app, &secret(&printed)).await)
        .await
        .assert_redirect_to("/login");
    let signed_in = signs_in(&app, &user.email, PASSWORD).await;
    signed_in.assert_authenticated_as(&user);
    assert!(Passkey::for_user(user.id).await?.is_empty());
    // The panel asks for a new second factor first.
    app.get("/")
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect_to("/settings/security");
    Ok(())
}

#[laravel::test]
async fn an_account_without_a_second_factor_goes_on(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let printed = rescue(&app, &["--second-factor", &user.email]).await;
    printed
        .assert_output_contains("has no second factor")
        .assert_output_missing("removes the passkeys");
    let browser = open(&app, &secret(&printed)).await;
    assert_eq!(shown(&app, &browser).await["second_factor"], false);
    save(&app, &browser)
        .await
        .assert_redirect_to("/login")
        .assert_session_missing("url.intended");
    Ok(())
}

#[laravel::test]
async fn who_cannot_be_rescued_changes_nothing(app: Application) -> laravel::Result<()> {
    rescue(&app, &[]).await.assert_exit_code(1);
    let (owner, team) = support::owner().await?;
    let viewer = joins(&team, TeamRole::Viewer).await?;

    rescue(&app, &["nobody@example.com"])
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("No account has the email nobody@example.com");
    app.assert_database_empty("account_rescues").await;
    assert!(diary("account.rescue_link").await?.is_empty());

    rescue(&app, &[])
        .await
        .assert_exit_code(0)
        .assert_output_contains(&owner.email)
        .assert_output_missing(&viewer.email)
        .assert_output_missing("/rescue#");
    app.assert_database_empty("account_rescues").await;
    Ok(())
}

#[laravel::test]
async fn an_email_with_capital_letters_is_found_and_can_sign_in(app: Application) -> laravel::Result<()> {
    let (mut user, _) = support::owner().await?;
    // From before Sokmo saved emails in small letters. The sign-in page never finds it.
    update!(user {
        email: "Alex@Example.com"
    })
    .await?;
    let printed = rescue(&app, &["ALEX@example.com"]).await;
    save(&app, &open(&app, &secret(&printed)).await)
        .await
        .assert_redirect_to("/login");
    signs_in(&app, "Alex@Example.com", PASSWORD)
        .await
        .assert_authenticated_as(&user);
    Ok(())
}

/// The address of the panel is also right without HTTPS, and through a tunnel to the server itself.
async fn opens_at(app: &Application, address: &str) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let printed = rescue(app, &[&user.email]).await;
    assert!(
        printed.output().lines().any(|line| line.starts_with(address)),
        "{}",
        printed.output()
    );
    let browser = open(app, &secret(&printed)).await;
    save(app, &browser).await.assert_redirect_to("/login");
    signs_in(app, &user.email, PASSWORD).await.assert_redirect_to("/");
    Ok(())
}

fn at(address: &str) -> Application {
    app::testing::configure().with_env("APP_URL", address).create()
}

fn with_https() -> Application {
    at("https://panel.example.com/")
}

#[laravel::test(app = with_https)]
async fn the_link_has_the_address_of_the_panel(app: Application) -> laravel::Result<()> {
    opens_at(&app, "https://panel.example.com/rescue#").await
}

fn without_https() -> Application {
    at("http://203.0.113.4:8000")
}

#[laravel::test(app = without_https)]
async fn the_link_works_without_https(app: Application) -> laravel::Result<()> {
    opens_at(&app, "http://203.0.113.4:8000/rescue#").await
}

fn on_localhost() -> Application {
    at("http://localhost:8000")
}

#[laravel::test(app = on_localhost)]
async fn the_link_works_on_localhost(app: Application) -> laravel::Result<()> {
    opens_at(&app, "http://localhost:8000/rescue#").await
}

#[laravel::test]
async fn nothing_keeps_or_shows_the_secret(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let secret = secret(&rescue(&app, &[&user.email]).await);
    let kept = AccountRescue::query().first_or_fail().await?;
    assert_eq!(kept.token_hash, account_rescues::digest(&secret));
    let diary = serde_json::to_string(&AuditLog::query().get().await?)?;
    assert!(!diary.contains(&secret) && !diary.contains(&kept.token_hash));

    let browser = open(&app, &secret).await;
    let page = app.get(PAGE).with_cookies_from(&browser).await;
    assert!(!page.text().contains(&secret) && !page.text().contains(&kept.token_hash));
    for response in [&browser, &page, &save(&app, &browser).await] {
        response.assert_header("cache-control", "no-store");
        response.assert_header("x-frame-options", "DENY");
    }
    Ok(())
}

#[laravel::test]
async fn the_page_has_a_limit_for_each_address(app: Application) -> laravel::Result<()> {
    let from = async |address: &str| {
        app.post("/rescue/link")
            .with_ip(address.parse::<std::net::IpAddr>().unwrap())
            .json(json!({ "token": "guess" }))
            .await
    };
    for _ in 0..30 {
        from("203.0.113.7").await.assert_redirect_to(PAGE);
    }
    from("203.0.113.7").await.assert_status(429);
    from("203.0.113.8").await.assert_redirect_to(PAGE);
    Ok(())
}

#[laravel::test]
async fn a_short_password_keeps_the_link(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let browser = open(&app, &secret(&rescue(&app, &[&user.email]).await)).await;
    let rescue = shown(&app, &browser).await["id"].clone();
    for (password, again) in [("short", "short"), (PASSWORD, "something-else")] {
        app.post(PAGE)
            .with_cookies_from(&browser)
            .json(json!({ "rescue": rescue, "password": password, "password_confirmation": again }))
            .await
            .assert_invalid(&["password"]);
    }
    save(&app, &browser).await.assert_redirect_to("/login");
    Ok(())
}

#[laravel::test]
async fn it_works_in_a_browser_that_is_signed_in(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let other = joins(&team, TeamRole::Admin).await?;
    let secret = secret(&rescue(&app, &[&user.email]).await);
    let signed_in = signs_in(&app, &other.email, "password").await;
    signed_in.assert_authenticated_as(&other);
    let browser = app
        .post("/rescue/link")
        .with_cookies_from(&signed_in)
        .json(json!({ "token": secret }))
        .await;
    browser.assert_redirect_to(PAGE).assert_authenticated_as(&other);
    // The page says so before anything is saved, and only when it is somebody else.
    assert_eq!(shown(&app, &browser).await["signs_out"], other.email);
    let own = app
        .get(PAGE)
        .acting_as(&user)
        .with_cookies_from(&open(&app, &secret).await)
        .await;
    let own = own.assert_inertia().page().props["rescue"].clone();
    assert_eq!((&own["email"], &own["signs_out"]), (&json!(user.email), &json!(null)));
    let saved = save(&app, &browser).await;
    saved.assert_redirect_to("/login").assert_guest();
    assert_eq!(User::find_or_fail(other.id).await?.password, other.password);
    signs_in(&app, &user.email, PASSWORD).await.assert_redirect_to("/");
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn the_person_and_the_other_owners_get_one_email(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let (mut user, team) = support::owner().await?;
    with_second_factors(&mut user).await?;
    let second = joins(&team, TeamRole::Owner).await?;
    let admin = joins(&team, TeamRole::Admin).await?;
    // Both owners are in another team too.
    let shared = Team::factory().create().await?;
    for owner in [&user, &second] {
        owner
            .teams()
            .attach((shared.id, joined!(Membership { role: TeamRole::Owner })))
            .await?;
    }
    AccessToken::issue(&user, "Deploys", TokenScope::Read).await?;

    let printed = rescue(&app, &[&user.email, "--second-factor"]).await;
    printed
        .assert_output_contains("get an email")
        .assert_output_contains("Still working afterwards: 1 access token.");
    let secret = secret(&printed);
    let browser = open(&app, &secret).await;
    mail.assert_nothing_sent();
    save(&app, &browser).await.assert_redirect_to("/login");

    mail.assert_sent_times::<RescueEmail>(2);
    mail.assert_sent_where::<RescueEmail>(|sent| {
        let text = sent.text().unwrap_or_default();
        sent.has_to(&user.email)
            && sent.subject() == "Your account was opened again"
            && text.contains("removed too")
            && text.contains("Still working: 1 access token.")
            && !text.contains(&secret)
    });
    mail.assert_sent_where::<RescueEmail>(|sent| {
        sent.has_to(&second.email) && sent.subject() == format!("{}'s account was opened again", user.name)
    });
    assert!(mail.sent::<RescueEmail>().iter().all(|sent| !sent.has_to(&admin.email)));
    for action in ["account.rescue_link", "account.rescue"] {
        assert_eq!(diary(action).await?.len(), 2, "{action}: one for each team");
    }
    Ok(())
}

#[laravel::test(app = with_mailer)]
async fn a_failing_mail_server_does_not_stop_it(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("api.resend.com/*", 500);
    let (user, team) = support::owner().await?;
    joins(&team, TeamRole::Owner).await?;
    let secret = secret(&rescue(&app, &[&user.email]).await);
    save(&app, &open(&app, &secret).await)
        .await
        .assert_redirect_to("/login");
    // The second one is tried although the first one failed.
    http.assert_sent_count(2);
    signs_in(&app, &user.email, PASSWORD).await.assert_redirect_to("/");
    Ok(())
}

#[laravel::test]
async fn wrong_tries_from_before_do_not_keep_the_person_out(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let mut last = 0;
    // From many addresses, until nobody new can try this email.
    for host in 1..=250_u8 {
        let tried = app
            .post("/login")
            .with_ip([198, 51, host, 1])
            .json(json!({ "email": user.email, "password": "wrong" }))
            .await;
        last = host;
        if tried.text().contains("Too many") || tried.status() == 429 {
            break;
        }
    }
    assert!(last < 250, "the email never reached its limit");
    let Asked::Made(made) = account_rescues::make(&user.email, false).await? else {
        panic!("no link");
    };
    let link = made.link();
    save(&app, &open(&app, link.split_once('#').unwrap().1).await).await;
    signs_in(&app, &user.email, PASSWORD).await.assert_redirect_to("/");
    Ok(())
}

/// In the browser where the person tried and tried, with all its cookies.
#[laravel::test]
async fn the_browser_that_made_the_wrong_tries_can_sign_in_too(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, _) = support::owner().await?;
    let known = signs_in(&app, &user.email, "password").await;
    let left = app.post("/logout").with_cookies_from(&known).await;
    let tries = async |password: &str, cookies: &[&TestResponse], host: u8| {
        let mut request = app.post("/login").with_ip([203, 0, 113, host]);
        for response in cookies {
            request = request.with_cookies_from(response);
        }
        request.json(json!({ "email": user.email, "password": password })).await
    };
    // One browser that signed in before, and one that never did.
    for cookies in [&[&known, &left][..], &[]] {
        for _ in 0..5 {
            tries("wrong", cookies, 7).await.assert_invalid(&["email"]);
        }
        tries("password", cookies, 7)
            .await
            .assert_invalid_messages(&[("email", "Too many")]);
    }

    let secret = secret(&rescue(&app, &[&user.email]).await);
    let opened = app
        .post("/rescue/link")
        .with_ip([203, 0, 113, 7])
        .with_cookies_from(&known)
        .with_cookies_from(&left)
        .json(json!({ "token": secret }))
        .await;
    let rescue = shown(&app, &opened).await["id"].clone();
    let saved = app
        .post(PAGE)
        .with_ip([203, 0, 113, 7])
        .with_cookies_from(&known)
        .with_cookies_from(&opened)
        .json(json!({ "rescue": rescue, "password": PASSWORD, "password_confirmation": PASSWORD }))
        .await;
    saved.assert_redirect_to("/login");
    for cookies in [&[&known, &saved][..], &[]] {
        tries(PASSWORD, cookies, 7).await.assert_authenticated_as(&user);
    }
    Ok(())
}

#[laravel::test]
async fn the_limits_of_a_network_stay(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let (user, _) = support::owner().await?;
    let from = async |email: &str, password: &str| {
        app.post("/login")
            .with_ip([203, 0, 113, 9])
            .json(json!({ "email": email, "password": password }))
            .await
    };
    for person in 0..30 {
        from(&format!("person-{person}@example.com"), "wrong")
            .await
            .assert_invalid(&["email"]);
    }
    let browser = open(&app, &secret(&rescue(&app, &[&user.email]).await)).await;
    let rescue = shown(&app, &browser).await["id"].clone();
    app.post(PAGE)
        .with_ip([203, 0, 113, 9])
        .with_cookies_from(&browser)
        .json(json!({ "rescue": rescue, "password": PASSWORD, "password_confirmation": PASSWORD }))
        .await
        .assert_redirect_to("/login");
    from(&user.email, PASSWORD)
        .await
        .assert_invalid_messages(&[("email", "Too many")]);
    Ok(())
}

/// The copy can have a link that was used after it was made.
#[laravel::test]
async fn an_older_copy_of_the_panel_does_not_bring_a_link_back(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let secret = secret(&rescue(&app, &[&user.email]).await);
    let browser = open(&app, &secret).await;
    app.command("sokmo:after-restore").await.assert_successful();
    app.assert_database_empty("account_rescues").await;
    save_for(&app, &browser, 1).await;
    assert_eq!(User::find_or_fail(user.id).await?.password, user.password);
    app.command("sokmo:after-restore").await.assert_successful();
    Ok(())
}
