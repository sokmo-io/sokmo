mod support;

use app::models::{AccessToken, TeamRole, TokenScope};
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_new_token_is_stored_hashed_and_shown_once(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    let created = app
        .post("/agents/tokens")
        .acting_as(&user)
        .form([("name", "Claude Code"), ("scope", "deploy")])
        .await;
    created.assert_redirect_to("/agents");

    let token = AccessToken::first_where(AccessToken::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    assert_eq!(token.name, "Claude Code");
    assert_eq!(token.scope, TokenScope::Deploy);
    assert_eq!(token.user_id, user.id);
    assert_eq!(token.token_hash.len(), 64);

    let shown = app.get("/agents").acting_as(&user).with_cookies_from(&created).await;
    let page = shown.assert_ok().assert_inertia();
    let plain_text = page
        .page()
        .flash
        .get("token")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned();

    assert!(
        plain_text.starts_with("sokmo_"),
        "the page should show the new token once"
    );
    assert_ne!(plain_text, token.token_hash);
    assert_eq!(AccessToken::hash(&plain_text), token.token_hash);
    page.component("Agents/Index")
        .has_flash("success")
        .has_count("tokens", 1)
        .first("tokens", |row| {
            row.equals("id", token.public_id)
                .equals("name", "Claude Code")
                .equals("scope", "deploy")
                .has("created_at")
                .has_count("calls_per_day", 14)
        });

    app.get("/agents")
        .acting_as(&user)
        .with_cookies_from(&shown)
        .await
        .assert_ok()
        .assert_dont_see(&plain_text)
        .assert_inertia()
        .missing_flash("token");

    app.assert_database_has(
        "audit_logs",
        json!({ "action": "token.create", "target": "Claude Code" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn a_token_needs_a_name_and_a_known_scope(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.post("/agents/tokens")
        .acting_as(&user)
        .from("/agents")
        .form([("name", ""), ("scope", "root")])
        .await
        .assert_redirect_back_with_errors(&["name", "scope"]);

    app.assert_database_empty("access_tokens").await;

    Ok(())
}

#[laravel::test]
async fn admins_can_revoke_a_token(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let token = AccessToken::issue(&owner, "Claude Code", TokenScope::Read).await?.token;
    let admin = app::models::User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .await?;

    app.delete(format!("/agents/tokens/{}", token.public_id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/agents");

    app.assert_model_missing(&token).await;
    app.assert_database_has(
        "audit_logs",
        json!({ "action": "token.revoke", "actor_name": admin.name }),
    )
    .await;

    Ok(())
}
