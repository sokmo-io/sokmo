use app::models::{AuditLog, TeamRole, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn profile_requires_sign_in(app: Application) {
    app.get("/settings/profile").await.assert_redirect_to("/login");
    app.patch("/settings/profile").await.assert_redirect_to("/login");
    app.put("/settings/password").await.assert_redirect_to("/login");
}

#[laravel::test]
async fn members_can_only_change_their_own_name(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let other = User::factory().with_role(TeamRole::Owner).create().await?;
    app.get("/settings/profile")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("Settings/Profile")
        .equals("ssh_key_count", 0)
        .equals("two_factor", false)
        .etc();
    for name in ["   ", &"a".repeat(256)] {
        app.patch("/settings/profile")
            .acting_as(&user)
            .from("/settings/profile")
            .form([("name", name)])
            .await
            .assert_redirect_back_with_errors(&["name"]);
    }
    app.assert_database_empty("audit_logs").await;
    app.patch("/settings/profile")
        .acting_as(&user)
        .form([
            ("name", "Sam"),
            ("email", "someone@example.com"),
            ("user_id", &other.id.to_string()),
        ])
        .await
        .assert_redirect_to("/settings/profile");
    let saved = User::find_or_fail(user.id).await?;
    assert_eq!(saved.name, "Sam");
    assert_eq!(saved.email, user.email);
    assert_eq!(User::find_or_fail(other.id).await?.name, other.name);
    let audit = AuditLog::query().first_or_fail().await?;
    assert_eq!(audit.team_id, user.current_team_id);
    assert_eq!(audit.action, "profile.update");
    Ok(())
}

#[laravel::test]
async fn password_needs_current_and_confirmed_new_password(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    let other = User::factory().with_role(TeamRole::Owner).create().await?;
    let new = "new long password";
    for (current, password, confirmation, field) in [
        ("wrong", new, new, "current_password"),
        ("password", "short", "short", "password"),
        ("password", new, "different", "password"),
    ] {
        app.put("/settings/password")
            .acting_as(&user)
            .from("/settings/profile")
            .form([
                ("current_password", current),
                ("password", password),
                ("password_confirmation", confirmation),
            ])
            .await
            .assert_redirect_back_with_errors(&[field]);
    }
    app.assert_database_empty("audit_logs").await;
    app.put("/settings/password")
        .acting_as(&user)
        .form([
            ("user_id", &*other.id.to_string()),
            ("current_password", "password"),
            ("password", new),
            ("password_confirmation", new),
        ])
        .await
        .assert_redirect_to("/settings/profile");
    let audit = AuditLog::query().first_or_fail().await?;
    assert_eq!(audit.actor_name, user.name);
    assert_eq!(audit.action, "password.update");
    assert!(audit.meta.is_none());
    app.post("/login")
        .from("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_back_with_errors(&["email"]);
    for (email, password) in [(&user.email, new), (&other.email, "password")] {
        app.post("/login")
            .form([("email", email.as_str()), ("password", password)])
            .await
            .assert_redirect_to("/");
    }
    Ok(())
}

#[laravel::test]
async fn a_stale_team_cannot_receive_profile_changes_or_audit_entries(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    app.patch("/settings/profile")
        .acting_as(&user)
        .form([("name", "Changed")])
        .await
        .assert_redirect_to("/no-team");
    app.put("/settings/password")
        .acting_as(&user)
        .form([
            ("current_password", "password"),
            ("password", "another passphrase"),
            ("password_confirmation", "another passphrase"),
        ])
        .await
        .assert_redirect_to("/no-team");
    assert_eq!(User::find_or_fail(user.id).await?.name, user.name);
    app.assert_database_empty("audit_logs").await;
    Ok(())
}

#[laravel::test]
async fn settings_opens_the_profile(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Viewer).create().await?;
    app.get("/settings").await.assert_redirect_to("/login");
    app.get("/settings")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/profile");
    Ok(())
}

#[laravel::test]
async fn every_settings_page_has_its_own_title(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    for (path, title) in [
        ("/settings/profile", "Profile"),
        ("/settings/appearance", "Appearance"),
        ("/settings/team", "Team"),
        ("/settings/about", "About"),
        ("/audit", "Diary"),
    ] {
        app.get(path)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_see(&format!("<title data-inertia=\"title\">{title}"));
    }
    Ok(())
}
