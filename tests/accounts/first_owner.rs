//! The private link of the installer makes the first account and signs that person in, once.

use app::models::{OwnerSetup, Team, User};
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use totp_rs::{Builder, Secret};

use crate::support::own_database;

const OWNER: [(&str, &str); 5] = [
    ("name", "Owner"),
    ("email", "owner@example.test"),
    ("team", "Personal"),
    ("password", "correct horse battery"),
    ("password_confirmation", "correct horse battery"),
];

fn requiring_two_factor() -> Application {
    app::testing::configure()
        .with_env("SOKMO_REQUIRE_TWO_FACTOR", "true")
        .create()
}

/// A database of its own in which writes stay, so two requests really wait for each other.
fn with_commits() -> Application {
    own_database::app_at(&own_database::address("owner"))
        .with_env("SOKMO_REQUIRE_TWO_FACTOR", "true")
        .create()
}

/// Its address is right, and its writes go somewhere else.
fn with_a_writer_elsewhere() -> Application {
    let own = own_database::address("owner");
    let mut other = own.clone();
    other.set_path("postgres");
    own_database::app_at(&own)
        .with_env("DB_WRITE_URL", other.as_str())
        .create()
}

/// Opens the link as a browser does.
async fn open(app: &Application, token: &str) -> TestResponse {
    let opened = app.post("/setup/link").form([("token", token)]).await;
    opened.assert_redirect_to("/setup");
    opened
}

async fn create(app: &Application, browser: &TestResponse) -> TestResponse {
    app.post("/setup").with_cookies_from(browser).form(OWNER).await
}

fn session_cookie(app: &Application, response: &TestResponse) -> String {
    response.cookie(&app.config().session.cookie).unwrap()
}

/// The panel refused the link. Nobody is signed in with this answer, and nobody is with its cookies.
async fn assert_nobody(app: &Application, answer: &TestResponse) {
    answer.assert_redirect_to("/setup").assert_guest();
    app.get("/")
        .with_cookies_from(answer)
        .await
        .assert_redirect_to("/login");
}

#[laravel::test(app = requiring_two_factor)]
async fn the_new_owner_goes_on_to_the_second_factor(app: Application) -> laravel::Result<()> {
    let token = OwnerSetup::issue().await?.unwrap();
    let opened = open(&app, &token).await;
    let made = create(&app, &opened).await;

    let owner = User::first_where(User::email.eq("owner@example.test"))
        .await?
        .or_abort(404)?;
    made.assert_redirect_to("/settings/security")
        .assert_authenticated_as(&owner)
        .assert_session_missing("owner_setup");
    app.get("/settings/security")
        .with_cookies_from(&made)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("two_factor.required", true)
        .equals("two_factor.enabled", false)
        .etc();

    // The password was typed a moment ago, so nothing asks for it again.
    app.post("/settings/two-factor")
        .with_cookies_from(&made)
        .await
        .assert_redirect_to("/settings/security");
    let secret = User::find_or_fail(owner.id).await?.two_factor_secret.unwrap();
    app.get("/")
        .with_cookies_from(&made)
        .await
        .assert_redirect_to("/settings/security");
    let now = laravel::now().timestamp().as_second().try_into()?;
    let code = Builder::new()
        .with_secret(Secret::try_from_base32(&secret).unwrap())
        .build()
        .unwrap()
        .generate(now)
        .to_string();
    let confirmed = app
        .post("/settings/two-factor/confirm")
        .with_cookies_from(&made)
        .form([("code", code)])
        .await;
    confirmed.assert_redirect_to("/settings/security");
    app.get("/").with_cookies_from(&confirmed).await.assert_ok();
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn the_session_is_a_new_one_and_nothing_from_before_is_in_it(app: Application) -> laravel::Result<()> {
    let token = OwnerSetup::issue().await?.unwrap();
    // The person looked at a page of the panel first. Signing in would go there.
    let visited = app.get("/servers").await;
    visited
        .assert_redirect_to("/login")
        .assert_session_present("url.intended");
    let opened = app
        .post("/setup/link")
        .with_cookies_from(&visited)
        .form([("token", &token)])
        .await;
    opened
        .assert_redirect_to("/setup")
        .assert_session_present("url.intended");

    let made = create(&app, &opened).await;
    made.assert_redirect_to("/settings/security")
        .assert_authenticated()
        .assert_session_missing("url.intended")
        .assert_session_missing("owner_setup");
    assert_ne!(session_cookie(&app, &opened), session_cookie(&app, &made));
    // Whoever had the session of before has nothing.
    for old in [&visited, &opened] {
        app.get("/settings/security")
            .with_cookies_from(old)
            .await
            .assert_redirect_to("/login")
            .assert_guest();
        assert_nobody(&app, &create(&app, old).await).await;
    }
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn every_other_page_stays_closed_until_the_second_factor_is_there(app: Application) -> laravel::Result<()> {
    let token = OwnerSetup::issue().await?.unwrap();
    let opened = open(&app, &token).await;
    let made = create(&app, &opened).await;
    made.assert_redirect_to("/settings/security");

    let (mut closed, mut others) = (0, Vec::new());
    for route in app.routes().iter() {
        let parts = route
            .uri
            .split('/')
            .map(|part| if part.starts_with('{') { "1" } else { part });
        let address = format!("/{}", parts.collect::<Vec<_>>().join("/").trim_start_matches('/'));
        // The page itself, what it sends, the way out, and an invitation to another team.
        let open = [
            "/settings/security",
            "/settings/two-factor",
            "/confirm",
            "/logout",
            "/invitation",
            "/two-factor-challenge",
        ];
        if open.iter().any(|allowed| address.starts_with(allowed)) {
            continue;
        }
        for method in route.methods.iter().filter(|method| *method != "HEAD") {
            let answer = app
                .request(method.parse()?, address.as_str())
                .with_cookies_from(&made)
                .await;
            match answer.header("location") {
                Some(to) if to.ends_with("/settings/security") => closed += 1,
                _ => others.push(format!("{method} {address}")),
            }
        }
    }
    others.sort();
    assert!(closed > 200, "only {closed} routes were closed");
    // None of these knows the session: they are for everybody, or ask for a token or a signature of their own.
    assert_eq!(
        others,
        [
            "ANY /mcp",
            "GET /.well-known/oauth-authorization-server",
            "GET /.well-known/oauth-protected-resource",
            "GET /.well-known/oauth-protected-resource/mcp",
            "GET /_workflow/resume",
            "GET /connect/1",
            "GET /internal/certificates",
            "GET /rescue",
            "GET /status/1",
            "GET /status/1/badge.svg",
            "GET /status/1/history",
            "GET /status/1/images/1",
            "GET /up",
            "OPTIONS /oauth/token",
            "POST /_workflow/resume",
            "POST /connect/1/report",
            "POST /oauth/register",
            "POST /oauth/revoke",
            "POST /oauth/token",
            "POST /rescue",
            "POST /rescue/link",
            "POST /webhooks/github",
        ]
    );
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn a_used_an_old_a_replaced_and_an_invented_link_sign_nobody_in(app: Application) -> laravel::Result<()> {
    let grant = |token: &str| json!({ "owner_setup": OwnerSetup::digest(token) });
    let try_with = async |token: &str| {
        let answer = app.post("/setup").with_session(grant(token)).form(OWNER).await;
        assert_nobody(&app, &answer).await;
    };

    try_with("invented").await;
    let replaced = OwnerSetup::issue().await?.unwrap();
    let old = OwnerSetup::issue().await?.unwrap();
    try_with(&replaced).await;
    app.travel(24.hours());
    try_with(&old).await;
    app.assert_database_empty("users").await;
    app.assert_database_empty("teams").await;

    let token = OwnerSetup::issue().await?.unwrap();
    let opened = open(&app, &token).await;
    create(&app, &opened).await.assert_authenticated();
    try_with(&token).await;
    app.assert_database_count("users", 1).await;
    app.assert_database_count("teams", 1).await;
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn a_panel_with_an_owner_signs_nobody_in_this_way(app: Application) -> laravel::Result<()> {
    let token = OwnerSetup::issue().await?.unwrap();
    let opened = open(&app, &token).await;
    // Somebody made an account on the server's terminal while the page was open.
    let owner = User::factory()
        .state(|user, _| user.password("battery horse correct"))
        .create()
        .await?;

    let answer = create(&app, &opened).await;
    assert_nobody(&app, &answer).await;
    app.assert_database_count("users", 1).await;

    // Also not with the owner's own email and password.
    let same = OWNER.map(|(name, value)| match name {
        "email" => (name, owner.email.as_str()),
        "password" | "password_confirmation" => (name, "battery horse correct"),
        _ => (name, value),
    });
    let answer = app.post("/setup").with_cookies_from(&opened).form(same).await;
    assert_nobody(&app, &answer).await;
    app.assert_database_count("users", 1).await;
    Ok(())
}

#[laravel::test(app = requiring_two_factor)]
async fn a_mistake_in_the_form_signs_nobody_in_and_keeps_the_link(app: Application) -> laravel::Result<()> {
    let token = OwnerSetup::issue().await?.unwrap();
    let opened = open(&app, &token).await;
    let mut mistyped = OWNER;
    mistyped[4].1 = "correct horse batery";
    let answer = app.post("/setup").with_cookies_from(&opened).form(mistyped).await;
    answer.assert_invalid(&["password"]).assert_guest();
    app.assert_database_empty("users").await;
    create(&app, &opened).await.assert_authenticated();
    Ok(())
}

#[laravel::test(app = with_a_writer_elsewhere)]
async fn a_database_of_somebody_else_is_never_emptied(_app: Application) -> laravel::Result<()> {
    assert_eq!(
        own_database::another_database("owner").await?.as_deref(),
        Some("postgres")
    );
    Ok(())
}

#[laravel::test(app = with_commits)]
async fn two_people_at_once_end_with_one_owner_and_one_session(app: Application) -> laravel::Result<()> {
    own_database::build(&app, "owner").await;
    let token = OwnerSetup::issue().await?.unwrap();
    let (here, there) = (open(&app, &token).await, open(&app, &token).await);
    // Nothing but the link stands between them: not the email, and not the name of the team.
    let send = async |browser: &TestResponse, email: &str, team: &str| {
        let form = OWNER.map(|(name, value)| match name {
            "email" => (name, email.to_owned()),
            "team" => (name, team.to_owned()),
            _ => (name, value.to_owned()),
        });
        Ok(app.post("/setup").with_cookies_from(browser).form(form).await)
    };

    // Both have sent the form before either of them can have the link.
    let (locked, both_wait) = (tokio::sync::Notify::new(), tokio::sync::Notify::new());
    let hold = db::transaction(async |_| {
        db::query!("SELECT id FROM owner_setups FOR UPDATE").statement().await?;
        locked.notify_one();
        both_wait.notified().await;
        Ok(())
    });
    let race = async {
        locked.notified().await;
        let seen = async {
            loop {
                let waiting = db::query!(
                    "SELECT count(*) FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'"
                )
                .scalar::<i64>()
                .await?;
                if waiting >= Some(2) {
                    both_wait.notify_one();
                    return Ok::<_, laravel::Error>(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        tokio::try_join!(
            send(&here, "here@example.test", "Here"),
            send(&there, "there@example.test", "There"),
            seen
        )
    };
    // An error on one side ends the other one too, and so does the time.
    let both = async { tokio::try_join!(hold, race) };
    let ((), (first, second, ())) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("both requests should wait for the link")?;

    assert_eq!(User::query().count().await?, 1);
    assert_eq!(Team::query().count().await?, 1);
    assert_eq!(OwnerSetup::query().count().await?, 0);
    let owner = User::query().first_or_fail().await?;
    let team = Team::query().first_or_fail().await?;
    let (winner, other, email, name) = if first
        .header("location")
        .is_some_and(|to| to.ends_with("/settings/security"))
    {
        (first, second, "here@example.test", "Here")
    } else {
        (second, first, "there@example.test", "There")
    };
    assert_eq!((owner.email.as_str(), team.name.as_str()), (email, name));
    winner
        .assert_redirect_to("/settings/security")
        .assert_authenticated_as(&owner);
    assert_nobody(&app, &other).await;
    Ok(())
}
