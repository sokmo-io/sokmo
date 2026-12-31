use crate::support;

use std::sync::Arc;

use app::jobs::{DeployWorkflowRun, RunDeployment};
use app::models::{AuditLog, Deployment, GitHubApp, Release, SetupStatus, Site, Trigger};
use app::services::github::GitHub;
use laravel::model::update;
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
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
        job.queue() == "high" && job.site_id == site.id && job.sha == SHA && job.run_id == 555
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
    support::github_branch(&http, "main", SHA);
    support::github_build(&http, 555, SHA);
    app.swap(GitHub::fake(Arc::clone(&http)));

    app.job(DeployWorkflowRun {
        site_id: site.id,
        sha: SHA.to_owned(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: None,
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
    let asked: Vec<_> = http.requests().iter().map(|request| request.url.clone()).collect();
    assert_eq!(asked.len(), 4, "{asked:?}");

    Ok(())
}

/// GitHub gives the runs of a tag its name, and that can be the name of the branch. The branch itself decides.
#[laravel::test]
async fn only_a_commit_of_the_sites_branch_goes_live(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let tip = "f".repeat(40);
    let missing = r#"{"message":"Not Found"}"#;
    for (reference, compared, deployed) in [
        (200, (200, r#"{"status":"diverged"}"#), false),
        (200, (200, r#"{"status":"behind"}"#), false),
        (200, (404, missing), false),
        // Renamed or deleted on GitHub.
        (404, (200, r#"{"status":"ahead"}"#), false),
        // An older push, or a run that somebody started again: the branch went on.
        (200, (200, r#"{"status":"ahead"}"#), true),
    ] {
        let site = Site::factory().recycle(&team).create().await?;
        let http = Arc::new(FakeHttpClient::new());
        support::github_branch(&http, "main", &tip);
        if reference != 200 {
            http.always("/git/ref/heads/main", reference, missing);
        }
        support::github_build(&http, 555, SHA);
        http.always(format!("/compare/{SHA}...{tip}?"), compared.0, compared.1);
        app.swap(GitHub::fake(http));
        app.job(deploy_run(&site, 555)).await.assert_succeeded();
        assert_eq!(
            site.deployments().count().await?,
            u64::from(deployed),
            "{reference} {compared:?}"
        );
        let skipped = AuditLog::query().filter(AuditLog::target.eq(&site.domain) & AuditLog::result.eq("skipped"));
        let reasons: Vec<_> = skipped
            .get()
            .await?
            .into_iter()
            .map(|row| row.meta.unwrap()["reason"].clone())
            .collect();
        if deployed {
            assert!(reasons.is_empty());
        } else {
            assert_eq!(reasons, ["The branch main on GitHub does not have this commit."]);
        }
    }
    queue.assert_pushed_times::<RunDeployment>(1);
    Ok(())
}

#[laravel::test]
async fn a_build_waits_until_github_answers(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_build(&http, 555, SHA);
    app.swap(GitHub::fake(http.clone()));
    for (n, (part, status, body)) in (1..).zip([
        ("/access_tokens", 503, "{}"),
        ("/runs/555/artifacts", 500, "{}"),
        ("/git/ref/heads/main", 502, "{}"),
        ("/git/ref/heads/main", 403, r#"{"message":"API rate limit exceeded"}"#),
        ("/git/ref/heads/main", 429, "{}"),
    ]) {
        let away = Arc::new(FakeHttpClient::new());
        support::github_branch(&away, "main", SHA);
        support::github_build(&away, 555, SHA);
        away.always(part, status, body);
        app.swap(GitHub::fake(away));
        // More often than a job may fail.
        app.job(deploy_run(&site, 555))
            .attempt(n)
            .await
            .assert_released_after(1.minutes());
    }
    assert_eq!(
        AuditLog::query().filter(AuditLog::result.eq("waiting")).count().await?,
        1
    );
    queue.assert_nothing_pushed();
    app.swap(GitHub::fake(http));
    app.job(deploy_run(&site, 555)).attempt(6).await.assert_succeeded();
    queue.assert_pushed_times::<RunDeployment>(1);

    // An answer that stays the same is an error, and somebody hears about it.
    let refused = Arc::new(FakeHttpClient::new());
    refused.always("/access_tokens", 403, r#"{"message":"Resource not accessible"}"#);
    app.swap(GitHub::fake(refused));
    app.job(deploy_run(&site, 556)).await.assert_failed();
    Ok(())
}

/// The token names the repository by its number, so a name that somebody else has now leads nowhere.
#[laravel::test]
async fn a_site_keeps_its_repository_and_not_only_its_name(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop"
    })
    .await?;
    let token = |repositories: Value| {
        json!({ "token": "ghs_test", "expires_at": "2026-12-19T12:00:00Z", "repositories": repositories }).to_string()
    };
    let github = |app: &Application| {
        let http = Arc::new(FakeHttpClient::new());
        support::github_branch(&http, "main", SHA);
        http.always("/access_tokens", 404, "{}");
        app.swap(GitHub::fake(http.clone()));
        http
    };
    let asked_for = |http: &FakeHttpClient, n: usize| -> Value {
        serde_json::from_slice(http.requests()[n].body.as_ref().unwrap()).unwrap()
    };
    let reload = async || Site::find_or_fail(site.id).await;

    // The app sits on another account, which has a repository of the same short name.
    let http = github(&app);
    http.always(
        "/access_tokens",
        201,
        token(json!([{ "id": 9, "full_name": "other/shop" }])),
    );
    app.job(deploy_run(&site, 551)).await.assert_failed();
    assert_eq!(http.requests().len(), 1);
    assert_eq!(reload().await?.repository_id, None);

    // The first contact keeps the number.
    let http = github(&app);
    http.always(
        "/access_tokens",
        201,
        token(json!([{ "id": 41, "full_name": "Acme/shop" }])),
    );
    support::github_build(&http, 552, SHA);
    app.job(deploy_run(&site, 552)).await.assert_succeeded();
    assert_eq!(asked_for(&http, 0)["repositories"], json!(["shop"]));
    let site_now = reload().await?;
    assert_eq!(
        (site_now.repository.as_str(), site_now.repository_id),
        ("acme/shop", Some(41))
    );
    queue.assert_pushed_times::<RunDeployment>(1);

    // Its owner gave it another name, and the site follows.
    let http = github(&app);
    http.always(
        "/access_tokens",
        201,
        token(json!([{ "id": 41, "full_name": "acme-shops/store" }])),
    );
    http.always(
        "/repos/acme-shops/store/actions/runs/553/artifacts",
        200,
        r#"{"total_count":0,"artifacts":[]}"#,
    );
    app.job(deploy_run(&site_now, 553)).await.assert_succeeded();
    let asked = asked_for(&http, 0);
    assert_eq!(
        (&asked["repository_ids"], &asked["repositories"]),
        (&json!([41]), &Value::Null)
    );
    let site_now = reload().await?;
    assert_eq!(
        (site_now.repository.as_str(), site_now.repository_id),
        ("acme-shops/store", Some(41))
    );

    // The app may not read it any more, and another repository has the name now.
    let http = Arc::new(FakeHttpClient::new());
    http.respond(
        422,
        r#"{"message":"There is at least one repository that does not exist or is not accessible to the parent installation."}"#,
    );
    app.swap(GitHub::fake(http.clone()));
    app.job(deploy_run(&site_now, 554)).await.assert_succeeded();
    assert_eq!(http.requests().len(), 1);
    assert_eq!(reload().await?.repository_id, Some(41));
    queue.assert_pushed_times::<RunDeployment>(1);
    let row = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(row.result, "skipped");
    let reason = row.meta.unwrap()["reason"].as_str().unwrap().to_owned();
    assert!(reason.contains("can no longer reach acme-shops/store"), "{reason}");

    // Asking for something that the app was not allowed is another problem.
    let http = Arc::new(FakeHttpClient::new());
    http.respond(
        422,
        r#"{"message":"The permissions requested are not granted to this installation."}"#,
    );
    app.swap(GitHub::fake(http));
    app.job(deploy_run(&site_now, 554)).await.assert_failed();
    Ok(())
}

/// Two jobs had the site before anybody knew the number. Between their questions the owner gave the name to a new
/// repository.
#[laravel::test]
async fn a_late_first_contact_does_not_change_the_repository(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop"
    })
    .await?;
    let token = |id: u64, name: &str| {
        json!({ "token": "ghs_x", "expires_at": "2027-01-01T00:00:00Z", "repositories": [{ "id": id, "full_name": name }] })
            .to_string()
    };
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_build(&http, 552, SHA);
    http.always("/access_tokens", 201, token(82, "acme/shop"));
    app.swap(GitHub::fake(http.clone()));
    http.hold("/access_tokens");
    let other = async {
        while http.requests().is_empty() {
            tokio::task::yield_now().await;
        }
        let first = update!(Site::query().filter(Site::id.eq(site.id)) { repository_id: 41_u64 });
        first.await.unwrap();
        http.always("/access_tokens", 201, token(41, "acme/shop-before"));
        http.let_go();
    };
    let (job, ()) = tokio::join!(async { app.job(deploy_run(&site, 552)).await }, other);
    job.assert_succeeded();

    let now = Site::find_or_fail(site.id).await?;
    assert_eq!(
        (now.repository.as_str(), now.repository_id),
        ("acme/shop-before", Some(41))
    );
    let requests = http.requests();
    let asked: Value = serde_json::from_slice(requests[1].body.as_ref().unwrap())?;
    assert_eq!(asked["repository_ids"], json!([41]));
    assert!(requests[2..].iter().all(|one| one.url.contains("/acme/shop-before/")));
    Ok(())
}

/// The owner gave the repository two new names in a row, and the answer with the first one came late.
#[laravel::test]
async fn a_late_answer_does_not_bring_an_older_name_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop",
        repository_id: 41_u64
    })
    .await?;
    let called = |name: &str| {
        json!({ "token": "ghs_x", "expires_at": "2027-01-01T00:00:00Z", "repositories": [{ "id": 41, "full_name": name }] })
            .to_string()
    };
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_build(&http, 552, SHA);
    http.always("/access_tokens", 201, called("acme/store"));
    app.swap(GitHub::fake(http.clone()));
    http.hold("/access_tokens");
    let other = async {
        while http.requests().is_empty() {
            tokio::task::yield_now().await;
        }
        let newer = update!(Site::query().filter(Site::id.eq(site.id)) { repository: "acme/catalog" });
        newer.await.unwrap();
        http.always("/access_tokens", 201, called("acme/catalog"));
        http.let_go();
    };
    let (job, ()) = tokio::join!(async { app.job(deploy_run(&site, 552)).await }, other);
    job.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.repository, "acme/catalog");
    let requests = http.requests();
    assert!(requests[2..].iter().all(|one| one.url.contains("/acme/catalog/")));
    Ok(())
}

/// The job has a time limit of its own, and a job that is ended there does not come back by itself.
#[laravel::test]
async fn slow_answers_of_github_end_before_the_job_does(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_build(&http, 555, SHA);
    http.hold("/artifacts");
    app.swap(GitHub::fake(http).answering_within(std::time::Duration::from_millis(50)));
    app.job(deploy_run(&site, 555)).await.assert_released_after(1.minutes());
    queue.assert_nothing_pushed();
    let row = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(row.result, "waiting");
    Ok(())
}

#[laravel::test]
async fn a_run_without_the_sites_artifact_is_not_a_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    http.respond(200, r#"{"total_count":0,"artifacts":[]}"#);
    app.swap(GitHub::fake(http));

    app.job(DeployWorkflowRun {
        site_id: site.id,
        sha: SHA.to_owned(),
        run_id: 556,
        run_attempt: Some(1),
        started_at: None,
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

/// What the page gets about the app after it is there.
async fn connection(app: &Application, user: &app::models::User) -> Value {
    let page = app.get("/github").acting_as(user).await;
    page.assert_ok().assert_inertia().missing("github");
    let loaded = page.assert_inertia().load_deferred_props().await;
    loaded.page().props["github"].clone()
}

#[laravel::test]
async fn the_page_shows_the_repositories_and_their_sites(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (repository, repository_id) in [
        ("Acme-Labs/Shop", None),
        ("acme-labs/shop", Some(1)),
        // Renamed since the site was made.
        ("acme-labs/old-shop", Some(1)),
        // Another repository had this name before.
        ("acme-labs/docs", Some(41)),
    ] {
        let mut site = Site::factory().recycle(&team).create().await?;
        update!(site {
            repository: repository,
            repository_id: repository_id
        })
        .await?;
    }
    let (_, other) = support::owner().await?;
    let mut theirs = Site::factory().recycle(&other).create().await?;
    update!(theirs {
        repository: "acme-labs/docs"
    })
    .await?;
    let repositories = [("shop", 1), ("docs", 2)].map(|(name, id)| {
        json!({ "id": id, "full_name": format!("acme-labs/{name}"), "private": true, "default_branch": "main", "owner": { "type": "Organization" } })
    });
    let http = Arc::new(FakeHttpClient::new());
    http.always(
        "/app/installations/77",
        200,
        json!({ "id": 77, "app_id": 4242, "account": { "login": "acme-labs", "id": 1, "type": "Organization" }, "repository_selection": "selected", "permissions": { "contents": "read" } }).to_string(),
    )
    .always("/access_tokens", 201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#)
    .always(
        "/installation/repositories",
        200,
        json!({ "total_count": 2, "repositories": repositories }).to_string(),
    );
    app.swap(GitHub::fake(Arc::clone(&http)));

    let shown = connection(&app, &user).await;
    assert_eq!(
        shown,
        json!({
            "state": "installed",
            "account": "acme-labs",
            "repositories": [{ "full_name": "acme-labs/docs", "sites": 0 }, { "full_name": "acme-labs/shop", "sites": 3 }],
            "settings_url": "https://github.com/organizations/acme-labs/settings/installations/77",
            "permissions": { "contents": "read" },
        }),
        "only the sites of this team, by the id of the repository"
    );
    Ok(())
}

#[laravel::test]
async fn an_app_that_github_does_not_know_was_deleted(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut stored = support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    let gone = r#"{"message":"Integration not found"}"#;
    http.always("api.github.com/app", 404, gone);
    app.swap(GitHub::fake(Arc::clone(&http)));
    assert_eq!(connection(&app, &user).await, json!({ "state": "deleted" }));

    // The app is there, and somebody removed it from the account.
    http.always("api.github.com/app", 200, "{}")
        .always("/app/installations/77", 404, gone);
    assert_eq!(connection(&app, &user).await, json!({ "state": "not_installed" }));

    // Neither an error nor silence says that the app is gone.
    for status in [401, 403, 500, 503] {
        http.always("api.github.com/app", status, "{}");
        assert_eq!(connection(&app, &user).await, json!({ "state": "unknown" }), "{status}");
    }

    http.always("api.github.com/app", 200, "{}").hold("api.github.com/app");
    app.swap(GitHub::fake(Arc::clone(&http)).answering_within(std::time::Duration::from_millis(200)));
    let asked = tokio::time::timeout(std::time::Duration::from_secs(10), connection(&app, &user)).await;
    assert_eq!(
        asked.expect("the page waits only for a moment"),
        json!({ "state": "unknown" })
    );
    http.let_go();

    // Before the repositories are chosen there is only the app to ask for.
    update!(stored {
        installation_id: None::<u64>
    })
    .await?;
    http.always("api.github.com/app", 404, gone);
    assert_eq!(connection(&app, &user).await, json!({ "state": "deleted" }));
    assert_eq!(
        GitHubApp::query().count().await?,
        1,
        "the panel removes nothing by itself"
    );
    Ok(())
}

/// GitHub leads there after a change of the repositories, also when it did not start in the panel.
#[laravel::test]
async fn a_change_of_the_repositories_on_github_is_no_expired_link(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let stored = support::github_app(&team).await?;
    for (id, error) in [(77, false), (78, true)] {
        let back = app
            .get(format!(
                "/settings/github/installed?installation_id={id}&setup_action=update"
            ))
            .acting_as(&user)
            .await;
        back.assert_redirect_to("/github");
        let page = app.get("/github").acting_as(&user).with_cookies_from(&back).await;
        assert_eq!(
            page.assert_inertia()
                .page()
                .flash
                .get("error")
                .is_some_and(|text| !text.is_null()),
            error,
            "{id}"
        );
        assert_eq!(GitHubApp::find_or_fail(stored.id).await?.installation_id, Some(77));
    }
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
    support::github_branch(&http, &site.branch, &release.sha);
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
        site_id: site.id,
        sha: SHA.to_owned(),
        run_id,
        run_attempt: Some(1),
        started_at: None,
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
    http.respond(400, "ghs_private");
    app.swap(GitHub::fake(http.clone()));

    let failed = app.job(deploy_run(&first, 555)).await;
    failed.assert_failed();
    assert!(!failed.error().unwrap().to_string().contains("ghs_private"));
    app.assert_database_count("audit_logs", 0).await;

    support::github_branch(&http, "main", SHA);
    for (site, run_id, attempt) in [(&first, 555, 2), (&first, 555, 40), (&second, 555, 1), (&first, 556, 1)] {
        support::github_build(&http, run_id, SHA);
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
    support::github_branch(&http, "main", SHA);
    app.swap(GitHub::fake(http.clone()));
    for status in [SetupStatus::Pending, SetupStatus::Failed, SetupStatus::Ok] {
        update!(site { setup_status: status }).await?;
        support::github_build(&http, 555, SHA);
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
            "stayed busy for too long, or GitHub did not answer, so this push was not deployed",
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

#[laravel::test]
async fn workflow_runs_skip_an_unknown_runtime(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let future = Site::factory().recycle(&team).create().await?;
    let mut known = Site::factory().recycle(&team).create().await?;
    update!(known {
        server_id: future.server_id,
        repository: &future.repository
    })
    .await?;
    let id = future.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let body = workflow_run(&known, &known.branch, 555);
    deliver(&app, "workflow_run", "d-1", &body, support::WEBHOOK_SECRET)
        .await
        .assert_status(202);
    queue.assert_pushed_times::<DeployWorkflowRun>(1);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == known.id);
    let mut stale = deploy_run(&future, 555);
    stale.branch = Some("other".into());
    app.job(stale).await.assert_succeeded();
    assert!(
        !AuditLog::query()
            .filter(AuditLog::target.eq(future.domain))
            .exists()
            .await?
    );
    Ok(())
}
