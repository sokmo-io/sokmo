use crate::support;

use crate::support::SignsIn as _;
use app::models::{AccessToken, TeamRole, TokenScope};
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_new_token_is_stored_hashed_and_shown_once(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;

    let created = app
        .post("/agents/tokens")
        .signed_in_as(&user)
        .form([("name", "Claude Code"), ("scope", "deploy")])
        .await;
    created.assert_redirect_to("/agents");

    let token = AccessToken::first_where(AccessToken::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    assert_eq!(token.name, "Claude Code");
    assert!(token.expires_at.unwrap() > laravel::now().plus(89.days()).timestamp());
    assert!(token.expires_at.unwrap() <= laravel::now().plus(90.days()).timestamp());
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
                .equals("sites", json!(null))
                .has("created_at")
                .has("expires_at")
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
        .signed_in_as(&user)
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

#[laravel::test]
async fn token_lifetimes_are_limited_to_the_offered_choices(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let post = |days: &str| {
        app.post("/agents/tokens")
            .signed_in_as(&user)
            .json(json!({"name":days,"scope":"read","expires_in":days}))
    };
    post("365").await.assert_status(422).assert_invalid(&["expires_in"]);
    post("30").await.assert_redirect_to("/agents");
    post("never").await.assert_redirect_to("/agents");
    let short = AccessToken::first_where(AccessToken::name.eq("30")).await?.unwrap();
    let permanent = AccessToken::first_where(AccessToken::name.eq("never")).await?.unwrap();
    assert!(permanent.expires_at.is_none());
    assert!(short.expires_at.unwrap() > laravel::now().plus(29.days()).timestamp());
    assert!(short.expires_at.unwrap() <= laravel::now().plus(30.days()).timestamp());
    Ok(())
}

#[laravel::test]
async fn a_token_can_be_limited_to_sites_of_its_own_team(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mine, _) = support::site_with_releases(&team, 1).await?;
    let other = app::models::Site::factory().create().await?;
    let post = |sites: serde_json::Value| {
        app.post("/agents/tokens")
            .signed_in_as(&user)
            .json(json!({ "name": "ci", "scope": "read", "sites": sites }))
    };

    post(json!([])).await.assert_status(422).assert_invalid(&["sites"]);
    post(json!([mine.public_id, other.public_id]))
        .await
        .assert_status(422)
        .assert_invalid(&["sites"]);
    app.assert_database_empty("access_tokens").await;

    post(json!([mine.public_id])).await.assert_redirect_to("/agents");
    let token = AccessToken::query().first().await?.unwrap();
    assert_eq!(token.allowed_sites().await?, Some(vec![mine.id]));

    app.get("/agents")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("sites", 1)
        .first("tokens", |row| row.equals("sites", json!([mine.domain])).etc());

    mine.delete().await?;
    assert_eq!(
        token.allowed_sites().await?,
        Some(vec![]),
        "a limited token never widens to every site"
    );

    Ok(())
}
