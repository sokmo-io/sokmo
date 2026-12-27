use std::mem::take;
use std::sync::{Arc, Mutex};

use app::models::{OwnerSetup, Team, TeamRole, User};
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const OWNER: [(&str, &str); 5] = [
    ("name", "Owner"),
    ("email", "Owner@Example.test"),
    ("team", "Personal"),
    ("password", "correct horse battery"),
    ("password_confirmation", "correct horse battery"),
];

/// Opens the private link as a browser does: the token goes out once, and then the page comes.
async fn open(app: &Application, token: &str) -> (TestResponse, TestResponse) {
    let sent = app.post("/setup/link").form([("token", token)]).await;
    let page = app.get("/setup").with_cookies_from(&sent).await;
    (sent, page)
}

fn assert_no_longer_works(page: &TestResponse) {
    page.assert_not_found();
    page.assert_inertia().component("Auth/SetupLink");
}

/// All that a browser gets to see. The id of the request and the secrets in the cookies are other ones each time.
fn seen(answer: &TestResponse) -> (u16, Vec<(String, String)>, String) {
    let id = answer.header("x-request-id").unwrap_or("no id");
    let mut headers: Vec<_> = answer
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = value.to_str().unwrap();
            let shown = match value.split_once('=') {
                Some((cookie, rest)) if name == "set-cookie" => {
                    format!("{cookie} {}", rest.split_once(';').unwrap().1)
                }
                _ => value.replace(id, "id"),
            };
            (name.to_string(), shown)
        })
        .collect();
    headers.sort();
    (answer.status().as_u16(), headers, answer.text().replace(id, "id"))
}

#[laravel::test]
async fn install_creates_the_team_and_its_owner(app: Application) -> laravel::Result<()> {
    app.command_args([
        "sokmo:install",
        "--name",
        "Asyraf",
        "--email",
        "Owner@Example.com",
        "--team",
        "Personal",
    ])
    .expects_password("Choose a password (12 characters or more)", "correct horse battery")
    .expects_password("Type the password again", "correct horse battery")
    .await
    .assert_successful();

    let owner = User::first_where(User::email.eq("owner@example.com"))
        .await?
        .or_abort(404)?;
    let team = Team::find_or_fail(owner.current_team_id).await?;
    assert_eq!(team.name, "Personal");

    let membership = owner.teams().joined().find(team.id).await?.or_abort(404)?;
    assert_eq!(membership.join.role, TeamRole::Owner);

    app.post("/login")
        .form([("email", "owner@example.com"), ("password", "correct horse battery")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&owner);

    Ok(())
}

#[laravel::test]
async fn install_refuses_a_short_password(app: Application) -> laravel::Result<()> {
    app.command_args([
        "sokmo:install",
        "--name",
        "Asyraf",
        "--email",
        "owner@example.com",
        "--team",
        "Personal",
    ])
    .expects_password("Choose a password (12 characters or more)", "short")
    .await
    .assert_failed();

    app.assert_database_empty("users").await;

    Ok(())
}

#[laravel::test]
async fn install_refuses_a_mistyped_password(app: Application) -> laravel::Result<()> {
    app.command_args([
        "sokmo:install",
        "--name",
        "Asyraf",
        "--email",
        "owner@example.com",
        "--team",
        "Personal",
    ])
    .expects_password("Choose a password (12 characters or more)", "correct horse battery")
    .expects_password("Type the password again", "correct horse batery")
    .await
    .assert_exit_code(1)
    .assert_error_output_contains("not the same");

    app.assert_database_empty("users").await;

    Ok(())
}

#[laravel::test]
async fn install_runs_only_on_a_fresh_panel(app: Application) -> laravel::Result<()> {
    User::factory().create().await?;

    app.command_args(["sokmo:install", "--name", "Mallory", "--email", "mallory@example.com"])
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("already has an owner");

    app.assert_database_count("users", 1).await;

    Ok(())
}

#[laravel::test]
async fn setup_requires_the_current_link_and_consumes_it(app: Application) -> laravel::Result<()> {
    assert_no_longer_works(&app.get("/setup").await);
    assert_no_longer_works(&open(&app, "wrong").await.1);
    assert_no_longer_works(&open(&app, "").await.1);
    let old = OwnerSetup::issue().await?.unwrap();
    let token = OwnerSetup::issue().await?.unwrap();
    assert_no_longer_works(&open(&app, &old).await.1);
    let grant = json!({"owner_setup": OwnerSetup::digest(&token)});
    let link = app.post("/setup/link").form([("token", &token)]).await;
    link.assert_redirect_to("/setup").assert_session_present("owner_setup");
    app.get("/setup")
        .with_cookies_from(&link)
        .await
        .assert_inertia()
        .component("Auth/Owner");
    let mut mistyped = OWNER;
    mistyped[4].1 = "correct horse batery";
    app.post("/setup")
        .with_session(grant.clone())
        .form(mistyped)
        .await
        .assert_invalid(&["password"]);
    app.assert_database_empty("users").await;
    app.post("/setup").form(OWNER).await.assert_redirect_to("/setup");
    app.assert_database_empty("users").await;
    app.post("/setup")
        .with_session(grant.clone())
        .form(OWNER)
        .await
        .assert_redirect_to("/settings/security");
    // The sign-in page looks for small letters.
    assert_eq!(User::query().first_or_fail().await?.email, "owner@example.test");
    assert_no_longer_works(&app.get("/setup").with_session(grant.clone()).await);
    app.post("/setup")
        .with_session(grant)
        .form(OWNER)
        .await
        .assert_redirect_to("/setup");
    assert_no_longer_works(&open(&app, &token).await.1);
    assert!(OwnerSetup::issue().await?.is_none());
    app.assert_database_count("users", 1).await;
    Ok(())
}

#[laravel::test]
async fn expiry_or_an_existing_user_closes_setup(app: Application) -> laravel::Result<()> {
    let token = OwnerSetup::issue().await?.unwrap();
    app.travel(24.hours());
    assert_no_longer_works(&open(&app, &token).await.1);
    let grant = json!({"owner_setup": OwnerSetup::digest(&token)});
    assert_no_longer_works(&app.get("/setup").with_session(grant).await);
    let token = OwnerSetup::issue().await?.unwrap();
    User::factory().create().await?;
    assert_no_longer_works(&open(&app, &token).await.1);
    let grant = json!({"owner_setup": OwnerSetup::digest(&token)});
    assert_no_longer_works(&app.get("/setup").with_session(grant.clone()).await);
    app.post("/setup")
        .with_session(grant)
        .form(OWNER)
        .await
        .assert_redirect_to("/setup");
    app.assert_database_count("users", 1).await;
    Ok(())
}

/// Whoever tries a link must not learn whether it ever existed, nor whether the panel has an owner.
#[laravel::test]
async fn every_link_that_does_not_work_gets_the_same_answer(app: Application) -> laravel::Result<()> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&asked);
    db::listen(move |query| heard.lock().unwrap().push(query.sql.to_owned()));
    let look = async |token: &str| {
        take(&mut *asked.lock().unwrap());
        let (sent, page) = open(&app, token).await;
        let questions = take(&mut *asked.lock().unwrap());
        sent.assert_redirect_to("/setup").assert_session_missing("owner_setup");
        assert_no_longer_works(&page);
        (seen(&sent), seen(&page), questions)
    };

    let replaced = OwnerSetup::issue().await?.unwrap();
    let old = OwnerSetup::issue().await?.unwrap();
    let invented = look("invented").await;
    assert_eq!(look(&replaced).await, invented, "a replaced link");
    app.travel(24.hours());
    assert_eq!(look(&old).await, invented, "an old link");

    let used = OwnerSetup::issue().await?.unwrap();
    let (link, _) = open(&app, &used).await;
    app.post("/setup")
        .with_cookies_from(&link)
        .form(OWNER)
        .await
        .assert_redirect_to("/settings/security");
    assert_eq!(look(&used).await, invented, "a used link");
    assert_eq!(
        look("invented").await,
        invented,
        "an invented link on a panel with an owner"
    );
    Ok(())
}

/// Whoever has the form open and then tries an old link sees that this one does not work.
#[laravel::test]
async fn a_link_that_does_not_work_ends_the_one_before(app: Application) -> laravel::Result<()> {
    let old = OwnerSetup::issue().await?.unwrap();
    let token = OwnerSetup::issue().await?.unwrap();
    let (link, form) = open(&app, &token).await;
    form.assert_inertia().component("Auth/Owner");
    let sent = app
        .post("/setup/link")
        .with_cookies_from(&link)
        .form([("token", old)])
        .await;
    sent.assert_redirect_to("/setup").assert_session_missing("owner_setup");
    assert_no_longer_works(&app.get("/setup").with_cookies_from(&sent).await);
    open(&app, &token).await.1.assert_inertia().component("Auth/Owner");
    Ok(())
}
