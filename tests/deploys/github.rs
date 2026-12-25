use crate::support;

use std::sync::Arc;

use app::jobs::{DeployWorkflowRun, RunDeployment};
use app::models::{Deployment, GitHubApp, Release, SetupStatus, Site, Trigger};
use app::services::github::GitHub;
use laravel::model::update;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_github::FakeHttpClient;
use sokmo_github::webhook::sign;

const SHA: &str = "4f2a9c1e0b7d3a5f6e8c9b0a1d2e3f4a5b6c7d8e";

fn workflow_run(site: &Site, branch: &str, run_id: u64) -> String {
    json!({
        "action": "completed",
        "workflow_run": {
            "id": run_id,
            "name": "Sokmo",
            "head_branch": branch,
            "head_sha": SHA,
            "event": "push",
            "status": "completed",
            "conclusion": "success",
            "head_repository": { "id": 1296269, "full_name": site.repository },
            "artifacts_url": "https://api.github.com/repos/x/y/actions/runs/1/artifacts",
            "html_url": "https://github.com/x/y/actions/runs/1",
            "run_number": 42,
            "run_attempt": 1,
        },
        "repository": { "id": 1296269, "name": "y", "full_name": site.repository },
        "installation": { "id": 77 },
    })
    .to_string()
}

async fn deliver(app: &Application, event: &str, delivery: &str, body: &str, secret: &str) -> TestResponse {
    app.post("/webhooks/github")
        .header("content-type", "application/json")
        .header("x-github-event", event)
        .header("x-github-delivery", delivery)
        .header("x-hub-signature-256", sign(secret.as_bytes(), body.as_bytes()))
        .body(body.to_owned())
        .await
}

#[laravel::test]
async fn a_successful_build_on_the_sites_branch_queues_its_deploy(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let body = workflow_run(&site, &site.branch, 555);

    deliver(&app, "workflow_run", "d-1", &body, support::WEBHOOK_SECRET)
        .await
        .assert_status(202);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| {
        job.queue() == "high" && job.site.id == site.id && job.sha == SHA && job.run_id == 555
    });

    // The same delivery is not scheduled twice.
    deliver(&app, "workflow_run", "d-1", &body, support::WEBHOOK_SECRET)
        .await
        .assert_ok();
    queue.assert_pushed_times::<DeployWorkflowRun>(1);

    // Another branch deploys nothing.
    deliver(
        &app,
        "workflow_run",
        "d-3",
        &workflow_run(&site, "feature", 556),
        support::WEBHOOK_SECRET,
    )
    .await
    .assert_status(202);
    queue.assert_pushed_times::<DeployWorkflowRun>(1);

    Ok(())
}

#[laravel::test]
async fn deliveries_without_a_valid_signature_are_rejected(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let body = workflow_run(&site, &site.branch, 555);

    deliver(&app, "workflow_run", "d-1", &body, "not-the-secret")
        .await
        .assert_status(401);
    app.post("/webhooks/github")
        .header("x-github-event", "workflow_run")
        .header("x-github-delivery", "d-2")
        .body(body)
        .await
        .assert_status(401);
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn an_installation_webhook_records_the_installation(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let github_app = support::github_app(&team).await?;
    let body = json!({
        "action": "created",
        "installation": { "id": 9090, "account": { "login": "acme", "id": 1 }, "repository_selection": "selected", "app_id": 4242 },
    })
    .to_string();

    deliver(&app, "installation", "d-9", &body, support::WEBHOOK_SECRET)
        .await
        .assert_ok();

    assert_eq!(
        GitHubApp::find_or_fail(github_app.id).await?.installation_id,
        Some(9090)
    );

    Ok(())
}

#[laravel::test]
async fn the_run_job_records_the_release_and_starts_the_deploy(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, support::artifacts_json(SHA));
    app.swap(GitHub::fake(Arc::clone(&http)));

    app.job(DeployWorkflowRun {
        site: site.clone(),
        sha: SHA.to_owned(),
        run_id: 555,
        run_attempt: Some(1),
        received_at: None,
        installation_id: 77,
        message: "Sokmo #42 on main".to_owned(),
        branch: Some("main".to_owned()),
        found: None,
    })
    .await
    .assert_succeeded();

    let release = Release::first_where(Release::site_id.eq(site.id) & Release::sha.eq(SHA))
        .await?
        .or_abort(404)?;
    assert_eq!(release.github_run_id, Some(555));
    assert_eq!(release.github_artifact_id, Some(9001));
    // GitHub's digest is kept in lowercase hex, for the download to be checked against.
    assert_eq!(
        release.artifact_digest.as_deref(),
        Some("cfc3236bdad15b5898bca8408945c9e19e1917da8704adc20eaa618444290a8c")
    );
    let deployment = Deployment::first_where(Deployment::site_id.eq(site.id))
        .await?
        .or_abort(404)?;
    assert_eq!(deployment.trigger, Trigger::Push);
    assert_eq!(deployment.actor, "GitHub");
    queue.assert_pushed_times::<RunDeployment>(1);
    // The signed download URL is fetched later, right before the download, not here.
    assert_eq!(http.requests().len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_run_without_the_sites_artifact_is_not_a_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, r#"{"total_count":0,"artifacts":[]}"#);
    app.swap(GitHub::fake(http));

    app.job(DeployWorkflowRun {
        site: site.clone(),
        sha: SHA.to_owned(),
        run_id: 556,
        run_attempt: Some(1),
        received_at: None,
        installation_id: 77,
        message: "Lint #7 on main".to_owned(),
        branch: Some("main".to_owned()),
        found: None,
    })
    .await
    .assert_succeeded();

    assert_eq!(Deployment::query().count().await?, 0);
    assert_eq!(Release::query().filter(Release::site_id.eq(site.id)).count().await?, 0);
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn registering_the_app_checks_the_state_and_stores_secrets_encrypted(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(
        201,
        json!({
            "id": 4242,
            "slug": "sokmo-panel",
            "name": "Sokmo panel",
            "client_id": "Iv1.abc",
            "client_secret": "client-secret-value",
            "webhook_secret": "webhook-secret-value",
            "pem": include_str!("../fixtures/github-app-key.pem"),
            "html_url": "https://github.com/apps/sokmo-panel",
        })
        .to_string(),
    );
    app.swap(GitHub::fake(Arc::clone(&http)));

    app.get("/github")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_session_present("github.manifest_state")
        .assert_inertia()
        .component("GitHub/Show")
        .has("register_url")
        .has("manifest")
        .has("webhook_url")
        .equals("can_manage", true)
        .equals("app", Value::Null);

    let state = json!({ "github": { "manifest_state": { "value": "the-right-state", "team_id": team.id, "expires_at": u64::MAX } } });
    app.get("/settings/github/callback?code=abc123&state=wrong-state")
        .acting_as(&user)
        .with_session(state.clone())
        .await
        .assert_redirect_to("/github");
    assert_eq!(GitHubApp::query().count().await?, 0);
    assert!(http.requests().is_empty());

    let api = laravel::http::client::fake()
        .with(
            "https://api.github.com/app/installations/9191",
            json!({"id":9191,"app_id":4242}),
        )
        .with("*", 404);
    let callback = app
        .get("/settings/github/callback?code=abc123&state=the-right-state")
        .acting_as(&user)
        .with_session(state)
        .await;
    callback
        .assert_redirect_contains("https://github.com/apps/sokmo-panel/installations/new?state=")
        .assert_session_missing("github.manifest_state");

    let stored = GitHubApp::first_where(GitHubApp::team_id.eq(team.id))
        .await?
        .or_abort(404)?;
    assert_eq!(stored.app_id, 4242);
    assert_eq!(stored.webhook_secret.as_str(), "webhook-secret-value");
    let raw: Option<String> = laravel::db::table("github_apps")
        .filter(laravel::db::col("id").eq(stored.id))
        .value("private_key")
        .await?;
    assert!(!raw.unwrap_or_default().contains("PRIVATE KEY"));

    let state = callback.header("location").unwrap().split_once("?state=").unwrap().1;
    let url = format!("/settings/github/installed?installation_id=9191&setup_action=install&state={state}");
    let done = app.get(&url).acting_as(&user).with_cookies_from(&callback).await;
    done.assert_redirect_to("/github")
        .assert_session_missing("github.install_state");
    app.get(&url)
        .acting_as(&user)
        .with_cookies_from(&done)
        .await
        .assert_redirect_to("/github");
    api.assert_sent_count(1);
    api.assert_sent(|request| {
        request.method() == "GET"
            && request.url() == "https://api.github.com/app/installations/9191"
            && request
                .header("authorization")
                .is_some_and(|value| value.starts_with("Bearer ") && value.split('.').count() == 3)
    });
    let mut stored = GitHubApp::find_or_fail(stored.id).await?;
    assert_eq!(stored.installation_id, Some(9191));
    update!(stored {
        installation_id: None::<u64>
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn the_manifest_state_survives_a_refresh(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    let first = app.get("/github").acting_as(&user).await;
    let first_url = first.assert_ok().assert_inertia().page().props["register_url"].clone();
    let second = app.get("/github").acting_as(&user).with_cookies_from(&first).await;
    let second_url = second.assert_ok().assert_inertia().page().props["register_url"].clone();

    assert!(first_url.as_str().is_some_and(|url| url.contains("state=")));
    assert_eq!(
        first_url, second_url,
        "a refresh should keep the form that is already open valid"
    );

    Ok(())
}

/// Somebody opens the page in one team, switches on another device, and comes back from GitHub.
#[laravel::test]
async fn a_registration_belongs_to_the_team_it_started_in(app: Application) -> laravel::Result<()> {
    let (mut user, mut studio) = support::owner().await?;
    update!(studio { name: "Studio" }).await?;
    let client = app::models::Team::factory().create().name("Client").await?;
    let owner = laravel::model::joined!(app::models::Membership {
        role: app::models::TeamRole::Owner
    });
    user.teams().attach((client.id, owner)).await?;
    let theirs = support::github_app(&client).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(Arc::clone(&http)));

    let state_of = |page: &laravel::testing::TestResponse| {
        let url = page.assert_inertia().page().props["register_url"].clone();
        url.as_str().unwrap().split_once("state=").unwrap().1.to_owned()
    };
    let page = app.get("/github").acting_as(&user).await;
    let state = state_of(&page);
    update!(user {
        current_team_id: client.id
    })
    .await?;
    let back = app
        .get(format!("/settings/github/callback?code=abc123&state={state}"))
        .acting_as(&user)
        .with_cookies_from(&page)
        .await;
    back.assert_redirect_to("/github");
    let shown = app.get("/github").acting_as(&user).with_cookies_from(&back).await;
    assert_eq!(
        shown.assert_inertia().page().flash["info"],
        "Nothing was changed: you work in Client now. Switch back to Studio, then register the app again."
    );
    assert!(http.requests().is_empty());
    assert_eq!(GitHubApp::query().pluck(GitHubApp::id).await?, [theirs.id]);

    // The page of another team starts a registration of its own.
    let other = app.get("/github").acting_as(&user).with_cookies_from(&page).await;
    assert_ne!(state_of(&other), state);
    Ok(())
}

#[laravel::test]
async fn an_expired_manifest_state_is_replaced_and_rejected(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let expired = json!({ "github": { "manifest_state": { "value": "old-state", "team_id": 0, "expires_at": 1 } } });

    let page = app.get("/github").acting_as(&user).with_session(expired.clone()).await;
    let url = page.assert_ok().assert_inertia().page().props["register_url"].clone();
    assert!(!url.as_str().unwrap_or_default().contains("old-state"));

    let callback = app
        .get("/settings/github/callback?code=abc123&state=old-state")
        .acting_as(&user)
        .with_session(expired)
        .await;
    callback.assert_redirect_to("/github");
    app.get("/github")
        .acting_as(&user)
        .with_cookies_from(&callback)
        .await
        .assert_inertia()
        .has_flash("error");
    assert_eq!(GitHubApp::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn installing_before_registering_goes_back_to_the_settings_page(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    let response = app
        .get("/settings/github/installed?installation_id=9191&setup_action=install")
        .acting_as(&user)
        .from("/somewhere-else")
        .await;
    response.assert_redirect_to("/github");
    app.get("/github")
        .acting_as(&user)
        .with_cookies_from(&response)
        .await
        .assert_inertia()
        .flash("error", "Register the GitHub App first.");

    Ok(())
}

#[laravel::test]
async fn a_release_from_a_commit_finds_its_build_anywhere_in_the_repository(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, mut releases) = support::site_with_releases(&team, 1).await?;
    let mut release = releases.remove(0);
    assert_eq!(release.github_run_id, None);
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(
        200,
        json!({
            "total_count": 1,
            "artifacts": [{
                "id": 9300,
                "name": release.artifact_name(),
                "size_in_bytes": 1234,
                "expired": false,
                "archive_download_url": "https://api.github.com/repos/acme/app/actions/artifacts/9300/zip",
                "workflow_run": { "id": 880, "head_branch": site.branch, "head_sha": release.sha },
            }],
        })
        .to_string(),
    );
    http.respond(
        200,
        support::workflow_run_json(880, &release.sha, &site.branch, "push", "success", 4242),
    );
    http.redirect(302, "https://pipelines.actions.example/artifact.zip?sig=very-secret");
    let github = GitHub::fake(Arc::clone(&http));

    let url = github.artifact_url(&site, &mut release).await?;

    assert!(url.expose().starts_with("https://pipelines.actions.example/"));
    let release = Release::find_or_fail(release.id).await?;
    assert_eq!(release.github_run_id, Some(880));
    assert_eq!(release.github_artifact_id, Some(9300));
    assert_eq!(release.artifact_size_bytes, Some(1234));
    assert!(
        http.requests()[1]
            .url
            .contains("/actions/artifacts?per_page=100&name=sokmo-")
    );

    Ok(())
}

#[laravel::test]
async fn installs_require_local_state_and_a_verified_app(app: Application) -> laravel::Result<()> {
    let api = laravel::http::client::fake()
        .with("api.github.com/app/installations/99", json!({"id":99,"app_id":111}))
        .with("*", 404);
    let (user, team) = support::owner().await?;
    let github = support::github_app(&team).await?;
    for (id, supplied) in [(99, None), (99, Some("wrong")), (99, Some("")), (100, Some(""))] {
        let page = app.get("/github").acting_as(&user).await;
        let link = page.assert_ok().assert_inertia().page().props["app"]["install_url"]
            .as_str()
            .unwrap()
            .to_owned();
        let state = link.split_once("?state=").unwrap().1;
        let query = match supplied {
            None => String::new(),
            Some("") => format!("&state={state}"),
            Some(s) => format!("&state={s}"),
        };
        app.get(format!("/settings/github/installed?installation_id={id}{query}"))
            .acting_as(&user)
            .with_cookies_from(&page)
            .await
            .assert_redirect_to("/github")
            .assert_session_missing("github.install_state");
        assert_eq!(GitHubApp::find_or_fail(github.id).await?.installation_id, Some(77));
    }
    api.assert_sent_count(2);
    Ok(())
}

fn deploy_run(site: &Site, run_id: u64) -> DeployWorkflowRun {
    DeployWorkflowRun {
        site: site.clone(),
        sha: SHA.to_owned(),
        run_id,
        run_attempt: Some(1),
        received_at: None,
        installation_id: 77,
        message: "Build on main".to_owned(),
        branch: Some(site.branch.clone()),
        found: None,
    }
}

#[laravel::test]
async fn busy_runs_wait_once_per_site_even_after_a_github_error(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut first = Site::factory().recycle(&team).create().await?;
    let mut second = Site::factory().recycle(&team).create().await?;
    update!(first {
        environment_pending_at: laravel::now()
    })
    .await?;
    update!(second {
        environment_pending_at: laravel::now()
    })
    .await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(500, "ghs_private");
    app.swap(GitHub::fake(http.clone()));

    let failed = app.job(deploy_run(&first, 555)).await;
    failed.assert_failed();
    assert!(!failed.error().unwrap().to_string().contains("ghs_private"));
    app.assert_database_count("audit_logs", 0).await;

    for (site, run_id, attempt) in [(&first, 555, 2), (&first, 555, 40), (&second, 555, 1), (&first, 556, 1)] {
        http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
        http.respond(200, support::artifacts_json(SHA));
        app.job(deploy_run(site, run_id))
            .attempt(attempt)
            .await
            .assert_released_after(30.seconds());
    }
    queue.assert_nothing_pushed();
    app.get("/audit?actor=github&q=waiting")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("entries", 3)
        .equals("entries.0.result", "waiting");
    let entries = app::models::AuditLog::query().get().await?;
    let diary = app::http::resources::DiaryEntry::for_team(team.id, entries, true).await?;
    assert!(diary.iter().all(|entry| entry.text.contains("waiting to deploy")));

    update!(first {
        environment_pending_at: None::<laravel::time::Timestamp>
    })
    .await?;
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, support::artifacts_json(SHA));
    app.travel(3.hours());
    app.job(deploy_run(&first, 555)).attempt(361).await.assert_succeeded();
    queue.assert_pushed_times::<RunDeployment>(1);
    Ok(())
}

#[laravel::test]
async fn a_first_push_waits_for_the_setup_and_then_deploys(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    for status in [SetupStatus::Pending, SetupStatus::Failed, SetupStatus::Ok] {
        update!(site { setup_status: status }).await?;
        http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
        http.respond(200, support::artifacts_json(SHA));
        let ran = app.job(deploy_run(&site, 555)).await;
        if status == SetupStatus::Ok {
            ran.assert_succeeded();
        } else {
            ran.assert_released_after(30.seconds());
            queue.assert_nothing_pushed();
        }
    }
    queue.assert_pushed_times::<RunDeployment>(1);
    Ok(())
}

/// Nothing starts this push again after that, so the message must say what to do.
#[laravel::test]
async fn a_push_that_waited_too_long_for_a_switch_says_so(_app: Application) -> laravel::Result<()> {
    use app::models::{AuditLog, BackupRestore, RestoreStatus};
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    laravel::model::create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored_20261223_040506",
        actor: "Test",
        status: RestoreStatus::Switching,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 4096,
    })
    .await?;
    let error = laravel::Error::msg("`github.deploy_run` has been attempted more than its 480 `tries` allow");
    deploy_run(&site, 555).failed(&error).await?;
    let row = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    let reason = row.meta.unwrap()["reason"].as_str().unwrap().to_owned();
    assert!(reason.contains("databases of the site"), "{reason}");
    assert!(
        reason.contains("was not deployed") && reason.contains("Deploy now"),
        "{reason}"
    );
    Ok(())
}

#[laravel::test]
async fn giving_up_on_a_run_records_and_notifies_once_without_the_raw_error(app: Application) -> laravel::Result<()> {
    use app::notifications::{Channel, ChannelKind, ChannelSecrets, DeliverNotification, Delivery, EventType};
    use laravel::model::create;

    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    for event in [EventType::DeployFailed, EventType::DeploySucceeded] {
        let secrets = ChannelSecrets::Email {
            address: "alerts@example.com".into(),
        };
        create!(Channel {
            team_id: team.id,
            kind: ChannelKind::Email,
            name: event.label(),
            target: "alerts@example.com",
            secrets,
            events: vec![event],
        })
        .await?;
    }

    for (run_id, error, reason) in [
        (
            555,
            "`github.deploy_run` has been attempted more than its 480 `tries` allow",
            "stayed busy for too long, so this push was not deployed",
        ),
        (556, "GitHub: {\"token\":\"ghs_private\"}", "repeated errors"),
    ] {
        let error = laravel::Error::msg(error);
        for _ in 0..2 {
            deploy_run(&site, run_id).failed(&error).await?;
        }
        let delivery = Delivery::query().order_by(Delivery::id.desc()).first_or_fail().await?;
        assert_eq!(delivery.event, EventType::DeployFailed);
        assert!(delivery.message.text.contains(reason));
        assert!(!serde_json::to_string(&delivery.message)?.contains("ghs_private"));
        let row = app::models::AuditLog::query()
            .order_by(app::models::AuditLog::id.desc())
            .first_or_fail()
            .await?;
        let meta = row.meta.unwrap();
        assert_eq!(meta["reason"], delivery.message.text);
        assert_eq!(meta["run_id"], run_id);
        assert!(!meta.to_string().contains("ghs_private"));
    }
    queue.assert_pushed_times::<DeliverNotification>(2);
    app.assert_database_count("notification_deliveries", 2).await;
    app.get("/audit?actor=github&result=failed")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("entries", 2)
        .equals("entries.0.result", "failed")
        .has("entries.0.meta.reason");
    Ok(())
}
