//! Builds that fail on GitHub: which runs count, what the site page and Deploys say, and when it goes away.

use crate::build_settings::call;
use crate::support;

use std::sync::Arc;

use app::actions::failed_builds::{self, FailedRun};
use app::jobs::{DeployWorkflowRun, NoteFailedBuild};
use app::models::{
    AccessToken, BuildFailure, Deployment, DeploymentStatus, DeploymentStep, FailedBuild, Release, Site, StepStatus,
    Team, TokenScope, User,
};
use app::services::github::GitHub;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use sokmo_github::FakeHttpClient;
use sokmo_github::webhook::sign;

const SHA: &str = "a1b2c3d0e4f5061728394a5b6c7d8e9f00112233";
const BUILD_WORKFLOW: &str = include_str!("../../ops/github-actions/deploy-rust.yml");
const TEST_WORKFLOW: &str = "on: push\njobs:\n  test:\n    steps:\n      - run: cargo test\n";

fn failed_run(site: &Site, run_id: u64) -> Value {
    json!({
        "action": "completed",
        "workflow_run": {
            "id": run_id,
            "name": "Build",
            "path": ".github/workflows/sokmo.yml",
            "head_branch": site.branch,
            "head_sha": SHA,
            "head_commit": { "message": "Add gift cards\n\nWith a longer text." },
            "event": "push",
            "status": "completed",
            "conclusion": "failure",
            "head_repository": { "id": 1296269, "full_name": site.repository },
            "artifacts_url": "https://api.github.com/repos/x/y/actions/runs/1/artifacts",
            "html_url": "https://github.example/not-this-link",
            "run_number": 42,
            "run_attempt": 1,
            "updated_at": "2026-12-21T09:30:00Z",
        },
        "repository": { "id": 1296269, "name": "y", "full_name": site.repository },
        "installation": { "id": 77 },
    })
}

async fn deliver(app: &Application, delivery: &str, body: &Value, secret: &str) -> TestResponse {
    let body = body.to_string();
    app.post("/webhooks/github")
        .header("content-type", "application/json")
        .header("x-github-event", "workflow_run")
        .header("x-github-delivery", delivery)
        .header("x-hub-signature-256", sign(secret.as_bytes(), body.as_bytes()))
        .body(body)
        .await
}

async fn site() -> laravel::Result<(User, Team, Site)> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().repository("Acme/shop").await?;
    Ok((user, team, site))
}

fn job(site: &Site, run_id: u64, run_attempt: u64) -> NoteFailedBuild {
    NoteFailedBuild {
        site_id: site.id,
        run: FailedRun {
            installation_id: 77,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            sha: format!("{run_id:0<40}"),
            message: "Add gift cards\n\nWith a longer text.".into(),
            workflow: "sokmo.yml".into(),
            run_id,
            run_attempt,
            reason: BuildFailure::Failed,
            failed_at: laravel::now().timestamp(),
        },
    }
}

/// GitHub's answers when a job reads the workflow file: a token, then the file.
fn workflow_on_github(app: &Application, status: u16, yaml: &str) -> Arc<FakeHttpClient> {
    let http = Arc::new(FakeHttpClient::new());
    for _ in 0..4 {
        http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
        http.respond(status, yaml);
    }
    app.swap(GitHub::fake(Arc::clone(&http)));
    http
}

async fn note(app: &Application, site: &Site, run_id: u64, run_attempt: u64) {
    app.job(job(site, run_id, run_attempt)).await.assert_succeeded();
}

async fn noted(site: &Site) -> laravel::Result<Option<(u64, u64)>> {
    let builds = FailedBuild::query()
        .filter(FailedBuild::site_id.eq(site.id))
        .get()
        .await?;
    assert!(builds.len() <= 1, "one failed build for each site");
    Ok(builds
        .first()
        .map(|build| (build.github_run_id, build.github_run_attempt)))
}

async fn on_site_page(app: &Application, user: &User, site: &Site) -> Value {
    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(user).await;
    page.assert_ok().assert_inertia().page().props["failed_build"].clone()
}

async fn on_deploys(app: &Application, user: &User, query: &str) -> Vec<String> {
    let page = app.get(format!("/deployments{query}")).acting_as(user).await;
    let builds = page.assert_ok().assert_inertia().page().props["failed_builds"].clone();
    let builds = builds.as_array().cloned().unwrap_or_default();
    builds
        .iter()
        .map(|build| build["site"]["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[laravel::test]
async fn a_failed_build_of_the_sites_branch_is_checked_and_deploys_nothing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, _, site) = site().await?;

    for (at, (conclusion, reason)) in [
        ("failure", BuildFailure::Failed),
        ("timed_out", BuildFailure::TimedOut),
        ("startup_failure", BuildFailure::NotStarted),
    ]
    .into_iter()
    .enumerate()
    {
        let run_id = 555 + at as u64;
        let mut body = failed_run(&site, run_id);
        body["workflow_run"]["conclusion"] = conclusion.into();
        deliver(&app, &format!("d-{run_id}"), &body, support::WEBHOOK_SECRET)
            .await
            .assert_status(202);
        queue.assert_pushed_where::<NoteFailedBuild>(|job| {
            job.site_id == site.id
                && job.run.run_id == run_id
                && job.run.reason == reason
                && job.run.sha == SHA
                && job.run.workflow == "sokmo.yml"
                && job.run.failed_at.to_string().starts_with("2026-12-21T09:30:00")
        });
    }
    queue.assert_pushed_times::<NoteFailedBuild>(3);
    queue.assert_not_pushed::<DeployWorkflowRun>();
    Ok(())
}

#[laravel::test]
async fn a_repeated_delivery_is_checked_once(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, _, site) = site().await?;
    let body = failed_run(&site, 555);

    deliver(&app, "d-1", &body, support::WEBHOOK_SECRET)
        .await
        .assert_status(202);
    deliver(&app, "d-1", &body, support::WEBHOOK_SECRET).await.assert_ok();
    queue.assert_pushed_times::<NoteFailedBuild>(1);
    Ok(())
}

#[laravel::test]
async fn a_run_that_is_no_failed_build_of_a_site_is_ignored(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, _, site) = site().await?;

    let with = |key: &str, value: Value| {
        let mut body = failed_run(&site, 555);
        body["workflow_run"][key] = value;
        body
    };
    let mut other_repository = failed_run(&site, 555);
    other_repository["repository"]["full_name"] = "acme/docs".into();
    let mut no_installation = failed_run(&site, 555);
    no_installation["installation"] = Value::Null;

    for (at, (label, body)) in [
        ("cancelled", with("conclusion", "cancelled".into())),
        ("skipped", with("conclusion", "skipped".into())),
        ("neutral", with("conclusion", "neutral".into())),
        ("stale", with("conclusion", "stale".into())),
        ("waits for an approval", with("conclusion", "action_required".into())),
        ("a new conclusion", with("conclusion", "something_new".into())),
        ("still running", with("status", "in_progress".into())),
        ("another branch", with("head_branch", "feature".into())),
        ("no branch", with("head_branch", Value::Null)),
        ("a pull request", with("event", "pull_request".into())),
        (
            "a fork",
            with("head_repository", json!({ "id": 777, "full_name": "mallory/shop" })),
        ),
        (
            "a workflow GitHub made",
            with("path", "dynamic/github-code-scanning/codeql".into()),
        ),
        ("no workflow file", with("path", Value::Null)),
        ("another repository", other_repository),
        ("no installation", no_installation),
    ]
    .into_iter()
    .enumerate()
    {
        let response = deliver(&app, &format!("d-{at}"), &body, support::WEBHOOK_SECRET).await;
        assert_eq!(response.status(), 200, "{label}");
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_failed_build_needs_a_valid_signature_and_stays_in_its_team(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, _, site) = site().await?;
    // Another team can have a site of the same repository.
    let (_, stranger) = support::owner().await?;
    Site::factory()
        .recycle(&stranger)
        .create()
        .repository(&site.repository)
        .branch(&site.branch)
        .await?;

    let body = failed_run(&site, 555);
    deliver(&app, "d-1", &body, "not-the-secret").await.assert_status(401);
    queue.assert_nothing_pushed();

    deliver(&app, "d-2", &body, support::WEBHOOK_SECRET)
        .await
        .assert_status(202);
    queue.assert_pushed_times::<NoteFailedBuild>(1);
    queue.assert_pushed_where::<NoteFailedBuild>(|job| job.site_id == site.id);
    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn a_delivery_that_could_not_be_queued_is_not_a_duplicate_later(app: Application) -> laravel::Result<()> {
    let (_, _, site) = site().await?;
    let body = failed_run(&site, 555);

    let response = deliver(&app, "d-1", &body, support::WEBHOOK_SECRET).await;
    assert_eq!(response.status(), 500);
    let recorded = app::models::GitHubDelivery::query().count().await?;
    assert_eq!(recorded, 0, "GitHub's redelivery is handled as new");
    Ok(())
}

#[laravel::test]
async fn only_the_workflow_that_uploads_the_release_counts(app: Application) -> laravel::Result<()> {
    let (_, _, site) = site().await?;

    workflow_on_github(&app, 200, TEST_WORKFLOW);
    note(&app, &site, 10, 1).await;
    assert_eq!(noted(&site).await?, None, "tests that fail are not a failed build");

    workflow_on_github(&app, 404, "{}");
    note(&app, &site, 11, 1).await;
    assert_eq!(noted(&site).await?, None, "the file is not there");

    let http = workflow_on_github(&app, 200, BUILD_WORKFLOW);
    note(&app, &site, 12, 1).await;
    assert_eq!(noted(&site).await?, Some((12, 1)));
    let read = http.requests()[1].url.clone();
    assert!(
        read.contains("/repos/acme/shop/contents/.github/workflows/sokmo.yml"),
        "{read}"
    );
    assert!(
        read.contains(&format!("{:0<40}", 12)),
        "read at the commit that ran: {read}"
    );
    Ok(())
}

#[laravel::test]
async fn a_repeated_or_late_run_changes_nothing(app: Application) -> laravel::Result<()> {
    let (_, _, site) = site().await?;
    workflow_on_github(&app, 200, BUILD_WORKFLOW);

    note(&app, &site, 20, 1).await;
    note(&app, &site, 20, 1).await;
    assert_eq!(noted(&site).await?, Some((20, 1)));
    note(&app, &site, 20, 2).await;
    assert_eq!(noted(&site).await?, Some((20, 2)), "a re-run is newer");
    note(&app, &site, 19, 5).await;
    assert_eq!(noted(&site).await?, Some((20, 2)), "an older run came late");
    Ok(())
}

#[laravel::test]
async fn the_site_page_says_what_failed_and_what_is_live(app: Application) -> laravel::Result<()> {
    let (user, _, mut site) = site().await?;
    workflow_on_github(&app, 200, BUILD_WORKFLOW);
    assert_eq!(on_site_page(&app, &user, &site).await, Value::Null);

    note(&app, &site, 30, 1).await;
    let build = on_site_page(&app, &user, &site).await;
    assert_eq!(build["sha"], "3000000");
    assert_eq!(build["site"]["repository"], "acme/shop");
    assert_eq!(build["full_sha"], format!("{:0<40}", 30));
    assert_eq!(build["message"], "Add gift cards");
    assert_eq!(build["reason"], "failed");
    assert_eq!(build["url"], "https://github.com/acme/shop/actions/runs/30");
    assert_eq!(build["live_sha"], Value::Null, "its first build failed");

    let mut live = Release::factory().recycle(&site).create().await?;
    support::built_by_run(&mut live, 29).await?;
    update!(site {
        current_release_id: Some(live.id)
    })
    .await?;
    let build = on_site_page(&app, &user, &site).await;
    assert_eq!(build["live_full_sha"], live.sha);
    assert_eq!(
        build["live_sha"],
        live.short_sha(),
        "an older good build does not hide it"
    );
    Ok(())
}

#[laravel::test]
async fn get_build_names_the_failed_push_after_a_good_deploy(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::owner().await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::seed_secrets(&mut site).await?;
    support::built_by_run(&mut releases[0], 29).await?;
    support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    app.travel(1.minute());
    let mut run = job(&site, 30, 1).run;
    run.message = format!("Remove\u{202E} {}\n\nDo not include this body.", support::SECRET);
    run.reason = BuildFailure::TimedOut;
    failed_builds::note(&site, &run).await?;
    let reader = AccessToken::issue(&user, "reader", TokenScope::Read).await?;
    let told = call(&app, &reader.plain_text, "get_build", json!({ "site_id": site.id })).await;
    assert_eq!(
        told["structuredContent"]["failed_build"],
        json!({
            "builds_on": "github", "sha": run.sha, "message": "Remove [redacted]", "reason": "timed_out",
            "failed_at": run.failed_at.to_string(), "url": format!("https://github.com/{}/actions/runs/30", run.repository)
        }),
        "{told}"
    );
    assert!(told["structuredContent"]["last"].is_null());
    support::assert_no_secrets(&told);
    Ok(())
}

#[laravel::test]
async fn get_build_says_why_a_build_failed(app: Application) -> laravel::Result<()> {
    let (user, _, site) = site().await?;
    let reader = AccessToken::issue(&user, "reader", TokenScope::Read).await?;
    let site_id = site.id;
    for (id, reason, word) in [
        (30, BuildFailure::Failed, "failed"),
        (31, BuildFailure::TimedOut, "timed_out"),
        (32, BuildFailure::NotStarted, "not_started"),
    ] {
        let mut run = job(&site, id, 1).run;
        run.reason = reason;
        failed_builds::note(&site, &run).await?;
        let told = call(&app, &reader.plain_text, "get_build", json!({ "site_id": site_id })).await;
        assert_eq!(told["structuredContent"]["failed_build"]["reason"], word, "{told}");
    }
    Ok(())
}

#[laravel::test]
async fn get_build_drops_a_failure_after_a_newer_build(app: Application) -> laravel::Result<()> {
    let (user, _, site) = site().await?;
    failed_builds::note(&site, &job(&site, 30, 1).run).await?;
    let mut release = Release::factory().recycle(&site).create().await?;
    support::built_by_run(&mut release, 31).await?;
    let reader = AccessToken::issue(&user, "reader", TokenScope::Read).await?;
    let told = call(&app, &reader.plain_text, "get_build", json!({ "site_id": site.id })).await;
    assert_eq!(told["structuredContent"]["builds_on"], "github", "{told}");
    assert!(told["structuredContent"].get("failed_build").is_none());
    Ok(())
}

#[laravel::test]
async fn get_build_keeps_a_hidden_sites_failure_out_of_both_answers(app: Application) -> laravel::Result<()> {
    let (user, team, hidden) = site().await?;
    let allowed = Site::factory().recycle(&team).create().await?;
    let run = job(&hidden, 30, 1).run;
    failed_builds::note(&hidden, &run).await?;
    let mut reader = AccessToken::issue(&user, "limited", TokenScope::Read).await?;
    reader.token.limit_to_sites(&[allowed.id]).await?;
    let ask = |id| call(&app, &reader.plain_text, "get_build", json!({ "site_id": id }));
    let told = ask(allowed.id).await;
    assert_eq!(told["structuredContent"]["builds_on"], "github", "{told}");
    assert!(told["structuredContent"].get("failed_build").is_none());
    let denied = ask(hidden.id).await;
    assert_eq!(denied["isError"], true, "{denied}");
    assert!(denied["structuredContent"].is_null());
    assert!(!denied.to_string().contains(&run.sha));
    Ok(())
}

#[laravel::test]
async fn a_good_build_of_the_same_run_or_a_newer_one_hides_it(app: Application) -> laravel::Result<()> {
    let (user, _, site) = site().await?;
    workflow_on_github(&app, 200, BUILD_WORKFLOW);
    note(&app, &site, 30, 1).await;

    let mut release = Release::factory().recycle(&site).create().await?;
    for run_id in [30, 31] {
        support::built_by_run(&mut release, run_id).await?;
        assert_eq!(on_site_page(&app, &user, &site).await, Value::Null, "run {run_id}");
        assert!(on_deploys(&app, &user, "").await.is_empty(), "run {run_id}");
    }

    note(&app, &site, 32, 1).await;
    assert_eq!(on_site_page(&app, &user, &site).await["sha"], "3200000");
    Ok(())
}

#[laravel::test]
async fn it_goes_away_when_the_site_deploys_from_another_branch(app: Application) -> laravel::Result<()> {
    let (user, _, mut site) = site().await?;
    workflow_on_github(&app, 200, BUILD_WORKFLOW);
    note(&app, &site, 30, 1).await;

    update!(site { branch: "production" }).await?;
    assert_eq!(on_site_page(&app, &user, &site).await, Value::Null);
    Ok(())
}

#[laravel::test]
async fn deploys_lists_failed_builds_within_its_filters(app: Application) -> laravel::Result<()> {
    let (user, team, site) = site().await?;
    let other = Site::factory()
        .recycle(&team)
        .create()
        .name("docs")
        .repository("acme/docs")
        .await?;
    workflow_on_github(&app, 200, BUILD_WORKFLOW);
    note(&app, &site, 30, 1).await;
    note(&app, &other, 31, 1).await;

    assert_eq!(on_deploys(&app, &user, "").await.len(), 2);
    assert_eq!(on_deploys(&app, &user, "?result=failed").await.len(), 2);
    assert!(on_deploys(&app, &user, "?result=succeeded").await.is_empty());
    assert!(on_deploys(&app, &user, "?result=running").await.is_empty());
    assert_eq!(
        on_deploys(&app, &user, &format!("?site={}", other.public_id)).await,
        ["docs"]
    );

    let (stranger, _) = support::owner().await?;
    assert!(on_deploys(&app, &stranger, "").await.is_empty());
    Ok(())
}

#[laravel::test]
async fn the_deploy_page_offers_a_rollback_only_on_the_newest_deploy(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    update!(site {
        environment: Some("APP_URL=https://shop.example.com\n")
    })
    .await?;
    let deploy = async |release: &Release, status: DeploymentStatus| {
        Deployment::factory()
            .recycle(&team)
            .recycle(&site)
            .recycle(release)
            .create()
            .status(status)
            .await
    };
    let good = deploy(&releases[0], DeploymentStatus::Succeeded).await?;
    let older = deploy(&releases[1], DeploymentStatus::Failed).await?;
    let newest = deploy(&releases[1], DeploymentStatus::Failed).await?;
    for deployment in [&older, &newest] {
        create!(DeploymentStep {
            deployment_id: deployment.id,
            position: 1i16,
            key: "health_check",
            label: "Check the site is up",
            command: "",
            status: StepStatus::Failed,
            output: "No 200 from https://shop.example.com/up",
        })
        .await?;
    }

    let props = async |deployment: &Deployment| {
        let page = app
            .get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&user)
            .await;
        page.assert_ok().assert_inertia().page().props.clone()
    };
    let shown = props(&newest).await;
    assert_eq!(shown["newest"], true);
    assert_eq!(shown["rollback_sha"], releases[0].short_sha());
    assert_eq!(shown["env_keys"], json!(["APP_URL"]), "names only");

    for overtaken in [&older, &good] {
        let shown = props(overtaken).await;
        assert_eq!(shown["newest"], false);
        assert_eq!(shown["rollback_sha"], Value::Null);
        assert_eq!(shown["env_keys"], json!([]));
    }
    Ok(())
}

#[laravel::test]
async fn failed_builds_skip_an_unknown_runtime(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team, known) = site().await?;
    let mut future = Site::factory().recycle(&team).create().await?;
    update!(future {
        server_id: known.server_id,
        repository: &known.repository
    })
    .await?;
    let id = future.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;

    assert_eq!(failed_builds::check(team.id, &job(&known, 12, 1).run).await?, 1);
    queue.assert_pushed_where::<NoteFailedBuild>(|job| job.site_id == known.id);
    let http = workflow_on_github(&app, 200, BUILD_WORKFLOW);
    note(&app, &future, 12, 1).await;
    assert!(http.requests().is_empty());
    note(&app, &known, 12, 1).await;
    assert_eq!(noted(&known).await?, Some((12, 1)));
    assert_eq!(noted(&future).await?, None);
    Ok(())
}

#[laravel::test]
async fn an_accepted_failure_is_recorded_when_the_build_place_becomes_unknown(app: Application) -> laravel::Result<()> {
    let (_, _, site) = site().await?;
    let accepted = job(&site, 12, 1);
    let id = site.id.cast_signed();
    laravel::db::query!("UPDATE sites SET builds_on = 'cloud' WHERE id = {id}")
        .update()
        .await?;
    workflow_on_github(&app, 200, BUILD_WORKFLOW);
    app.job(accepted).await.assert_succeeded();
    assert_eq!(noted(&site).await?, Some((12, 1)));
    Ok(())
}
