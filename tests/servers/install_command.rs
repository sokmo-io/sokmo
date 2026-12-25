use app::models::{Team, TeamRole, User};
use laravel::testing::prelude::*;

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
    use app::models::OwnerSetup;
    app.get("/setup").await.assert_not_found();
    app.post("/setup/link")
        .form([("token", "wrong")])
        .await
        .assert_not_found();
    let old = OwnerSetup::issue().await?.unwrap();
    let token = OwnerSetup::issue().await?.unwrap();
    app.post("/setup/link").form([("token", old)]).await.assert_not_found();
    let grant = json!({"owner_setup": OwnerSetup::digest(&token)});
    let link = app.post("/setup/link").form([("token", &token)]).await;
    link.assert_redirect_to("/setup").assert_session_present("owner_setup");
    app.get("/setup")
        .with_cookies_from(&link)
        .await
        .assert_inertia()
        .component("Auth/Owner");
    let owner = [
        ("name", "Owner"),
        ("email", "owner@example.test"),
        ("team", "Personal"),
        ("password", "correct horse battery"),
        ("password_confirmation", "correct horse battery"),
    ];
    let mut mistyped = owner;
    mistyped[4].1 = "correct horse batery";
    app.post("/setup")
        .with_session(grant.clone())
        .form(mistyped)
        .await
        .assert_invalid(&["password"]);
    app.assert_database_empty("users").await;
    app.post("/setup").form(owner).await.assert_not_found();
    app.post("/setup")
        .with_session(grant.clone())
        .form(owner)
        .await
        .assert_redirect_to("/login");
    app.get("/setup").with_session(grant.clone()).await.assert_not_found();
    app.post("/setup")
        .with_session(grant)
        .form(owner)
        .await
        .assert_not_found();
    app.post("/setup/link")
        .form([("token", &token)])
        .await
        .assert_not_found();
    assert!(OwnerSetup::issue().await?.is_none());
    app.assert_database_count("users", 1).await;
    Ok(())
}

#[laravel::test]
async fn expiry_or_an_existing_user_closes_setup(app: Application) -> laravel::Result<()> {
    use app::models::OwnerSetup;
    let token = OwnerSetup::issue().await?.unwrap();
    app.travel(24.hours());
    app.post("/setup/link")
        .form([("token", &token)])
        .await
        .assert_not_found();
    app.get("/setup")
        .with_session(json!({"owner_setup":OwnerSetup::digest(&token)}))
        .await
        .assert_not_found();
    let token = OwnerSetup::issue().await?.unwrap();
    User::factory().create().await?;
    app.post("/setup/link")
        .form([("token", &token)])
        .await
        .assert_not_found();
    app.get("/setup")
        .with_session(json!({"owner_setup":OwnerSetup::digest(&token)}))
        .await
        .assert_not_found();
    Ok(())
}
