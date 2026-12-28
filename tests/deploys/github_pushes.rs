use crate::{server_builds, support};
use app::models::{AuditLog, SiteBuild, TeamRole, User};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_github::Method;

const OLD: &str = "https://old.example.com/webhooks/github";
const HERE: &str = "https://panel.example.com/webhooks/github";
const CHANGE: &str = "/github/webhook";

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.example.com/")
        .create()
}

/// The same address, written in another way.
fn panel_with_port() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://Panel.example.com:443")
        .create()
}

async fn pushes(app: &Application, user: &User, path: &str) -> Value {
    let page = app.get(path).acting_as(user).await;
    let loaded = page.assert_ok().assert_inertia().load_deferred_props().await;
    loaded.page().props["pushes"].clone()
}

#[laravel::test(app = panel_with_port)]
async fn reading_never_moves_pushes_or_mistakes_a_failed_check_for_a_move(app: Application) -> laravel::Result<()> {
    let (user, team) = server_builds::team().await?;
    let site = server_builds::shop(&team).await?;
    let (_, http) = server_builds::github(&app);
    let path = format!("/sites/{}/pushes", site.public_id);
    for (status, address, state) in [
        (200, OLD, "elsewhere"),
        (200, HERE, "here"),
        (200, "https://Panel.example.com:443/webhooks/github", "here"),
        (503, OLD, "unknown"),
    ] {
        http.always("/app/hook/config", status, json!({"url": address}).to_string());
        let shown = pushes(&app, &user, "/github").await;
        assert_eq!(shown["state"], state);
        if state == "elsewhere" {
            assert_eq!(shown["address"], OLD);
            assert_eq!(shown["app_id"], 4242);
        }
        assert_eq!(pushes(&app, &user, "/connections").await, state);
        assert_eq!(app.get(&path).acting_as(&user).await.assert_ok().json(), state);
    }
    assert!(http.requests().iter().all(|request| request.method == Method::Get));
    let (other, _) = support::owner().await?;
    app.get(&path).acting_as(&other).await.assert_not_found();
    Ok(())
}

#[laravel::test(app = panel)]
async fn after_restore_an_owner_can_move_pushes_and_a_signed_push_starts_a_build(
    app: Application,
) -> laravel::Result<()> {
    let (user, team) = server_builds::team().await?;
    let site = server_builds::shop(&team).await?;
    let (_, http) = server_builds::github(&app);
    app.command("sokmo:after-restore").await.assert_successful();
    assert!(http.requests().is_empty());
    for url in [OLD, HERE] {
        http.respond(200, json!({"url": url}).to_string());
    }
    app.patch(CHANGE)
        .acting_as(&user)
        .form([("app_id", "4242"), ("from", OLD)])
        .await
        .assert_redirect_to("/github");
    let requests = http.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].method, Method::Patch);
    let body: Value = serde_json::from_slice(requests[1].body.as_ref().unwrap())?;
    assert_eq!(body["url"], HERE);
    assert!(body["secret"] == support::WEBHOOK_SECRET);
    assert_eq!(body["content_type"], "json");
    assert_eq!(body["insecure_ssl"], "0");
    let entry = AuditLog::first_where(AuditLog::action.eq("github.webhook"))
        .await?
        .unwrap();
    assert_eq!(entry.result, "succeeded");
    assert_eq!(entry.team_id, team.id);
    app.get("/audit?q=github.webhook")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("entries.0.meta.words", "moved pushes from Sokmo test to this panel.");
    http.always("/app/hook/config", 200, json!({"url": HERE}).to_string());
    assert_eq!(pushes(&app, &user, "/github").await["state"], "here");
    let _queue = queue::fake();
    // A push from before the restore is not built.
    let sent_at = laravel::now().timestamp().as_second() + 3_600;
    let push = server_builds::push(&site, &site.branch, server_builds::FIRST, sent_at);
    server_builds::deliver(&app, "after-restore", &push)
        .await
        .assert_status(202);
    assert_eq!(SiteBuild::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app = panel)]
async fn only_managers_can_change_the_confirmed_address(app: Application) -> laravel::Result<()> {
    let (_, http) = server_builds::github(&app);
    app.patch(CHANGE).await.assert_redirect_to("/login");
    let change = async |user: &User| {
        app.patch(CHANGE)
            .acting_as(user)
            .form([("app_id", "4242"), ("from", OLD)])
            .await
    };
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let (user, _) = support::member(role).await?;
        change(&user).await.assert_forbidden();
    }
    assert!(http.requests().is_empty());

    let (admin, team) = support::member(TeamRole::Admin).await?;
    support::github_app(&team).await?;
    for from in ["", &"x".repeat(5000)] {
        app.patch(CHANGE)
            .acting_as(&admin)
            .json(json!({"app_id":4242, "from":from}))
            .await
            .assert_status(422);
    }
    app.patch(CHANGE)
        .acting_as(&admin)
        .form([("app_id", "4243"), ("from", OLD)])
        .await
        .assert_not_found();
    assert!(http.requests().is_empty());
    http.respond(200, r#"{"url":"https://third.example.com/webhooks/github"}"#)
        .fail("offline");
    for _ in 0..2 {
        change(&admin).await.assert_redirect_to("/github");
    }
    assert!(http.requests().iter().all(|request| request.method == Method::Get));
    // GitHub refuses the change, and still names the old address afterwards.
    let old = json!({"url": OLD}).to_string();
    http.respond(200, old.as_str())
        .respond(403, "{}")
        .respond(200, old.as_str());
    change(&admin).await.assert_redirect_to("/github");
    let methods: Vec<_> = http.requests().iter().map(|request| request.method).collect();
    assert_eq!(methods[methods.len() - 3..], [Method::Get, Method::Patch, Method::Get]);
    assert_eq!(moves("failed").await?, 3);
    assert_eq!(moves("succeeded").await?, 0);

    // The answer to the change is lost, and GitHub made it.
    http.respond(200, old.as_str())
        .fail("timeout")
        .respond(200, json!({"url": HERE}).to_string());
    change(&admin).await.assert_redirect_to("/github");
    assert_eq!(moves("succeeded").await?, 1);
    Ok(())
}

async fn moves(result: &str) -> laravel::Result<u64> {
    AuditLog::query()
        .filter(AuditLog::action.eq("github.webhook") & AuditLog::result.eq(result))
        .count()
        .await
}
