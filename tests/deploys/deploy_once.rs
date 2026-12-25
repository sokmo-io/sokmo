//! One GitHub build of one site gives exactly one deployment, whatever is retried or redelivered.

use crate::support;

use std::sync::Arc;

use app::actions::builds;
use app::actions::deployments::{Actor, Build, SiteBusy, deploy, deploy_build, deploy_target};
use app::jobs::{DeployWorkflowRun, RunDeployment};
use app::models::{
    AuditLog, Deployment, DeploymentStatus, GitHubApp, GitHubDelivery, PendingBuild, Release, Site, Trigger,
};
use app::services::github::GitHub;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};
use sokmo_github::FakeHttpClient;
use sokmo_github::webhook::sign;

const SHA: &str = "4f2a9c1e0b7d3a5f6e8c9b0a1d2e3f4a5b6c7d8e";

fn app_with_queue_table() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

fn build_body(site: &Site, run_attempt: u64) -> String {
    json!({
        "action": "completed",
        "workflow_run": {
            "id": 555,
            "head_branch": site.branch,
            "head_sha": SHA,
            "event": "push",
            "status": "completed",
            "conclusion": "success",
            "head_repository": { "id": 1296269, "full_name": site.repository },
            "artifacts_url": "https://api.github.com/repos/x/y/actions/runs/1/artifacts",
            "html_url": "https://github.com/x/y/actions/runs/1",
            "run_number": 42,
            "run_attempt": run_attempt,
        },
        "repository": { "id": 1296269, "name": "y", "full_name": site.repository },
        "installation": { "id": 77 },
    })
    .to_string()
}

fn installation_body(action: &str) -> String {
    json!({
        "action": action,
        "installation": { "id": 9090, "account": { "login": "acme", "id": 1 }, "repository_selection": "selected", "app_id": 4242 },
    })
    .to_string()
}

async fn deliver(app: &Application, event: &str, delivery: &str, body: &str) -> TestResponse {
    app.post("/webhooks/github")
        .header("content-type", "application/json")
        .header("x-github-event", event)
        .header("x-github-delivery", delivery)
        .header(
            "x-hub-signature-256",
            sign(support::WEBHOOK_SECRET.as_bytes(), body.as_bytes()),
        )
        .body(body.to_owned())
        .await
}

fn build_on_github(app: &Application) -> Arc<FakeHttpClient> {
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_runs(&http, &[], &[]);
    support::github_build(&http, 555, SHA);
    app.swap(GitHub::fake(Arc::clone(&http)));
    http
}

fn deploy_run(site: &Site, run_attempt: Option<u64>) -> DeployWorkflowRun {
    DeployWorkflowRun {
        site: site.clone(),
        sha: SHA.to_owned(),
        run_id: 555,
        run_attempt,
        received_at: None,
        installation_id: 77,
        message: "Build on main".to_owned(),
        branch: Some("main".to_owned()),
        found: None,
    }
}

async fn finish_deployments() -> laravel::Result<()> {
    update!(Deployment::query() {
        status: DeploymentStatus::Succeeded,
        finished_at: laravel::now(),
    })
    .await?;
    Ok(())
}

async fn statement(sql: &'static str) -> laravel::Result<()> {
    db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

async fn queued_jobs(name: &str) -> laravel::Result<i64> {
    let name = format!("%{name}%");
    Ok(db::query!("SELECT count(*) FROM jobs WHERE payload::text LIKE {name}")
        .scalar::<i64>()
        .await?
        .unwrap_or_default())
}

#[laravel::test]
async fn a_retried_job_does_not_deploy_its_build_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = build_on_github(&app);

    app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
    // The retry does not wait for the deploy it started, nor ask GitHub again.
    update!(Deployment::query() {
        status: DeploymentStatus::Running
    })
    .await?;
    app.job(deploy_run(&site, Some(1))).attempt(2).await.assert_succeeded();
    finish_deployments().await?;
    app.job(deploy_run(&site, Some(1))).attempt(3).await.assert_succeeded();

    app.assert_database_count("deployments", 1).await;
    queue.assert_pushed_times::<RunDeployment>(1);
    assert_eq!(http.requests().len(), 4);

    // A job that ends for good after it started the deploy has nothing to report.
    deploy_run(&site, Some(1))
        .failed(&laravel::Error::msg("the worker died"))
        .await?;
    app.assert_database_missing("audit_logs", json!({ "result": "failed" }))
        .await;
    Ok(())
}

#[laravel::test]
async fn a_re_run_and_a_manual_deploy_of_the_same_release_still_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = build_on_github(&app);

    app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
    finish_deployments().await?;
    support::github_attempt(&http, 555, 2, SHA);
    app.job(deploy_run(&site, Some(2))).await.assert_succeeded();
    app.assert_database_count("deployments", 2).await;

    let release = Release::first_where(Release::site_id.eq(site.id))
        .await?
        .or_abort(404)?;
    for expected in [3, 4] {
        finish_deployments().await?;
        deploy(&site, &release, Trigger::Manual, Actor::User(&user)).await?;
        app.assert_database_count("deployments", expected).await;
    }
    Ok(())
}

#[laravel::test]
async fn two_jobs_of_one_build_waiting_for_a_busy_site_deploy_it_once(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    build_on_github(&app);

    for _ in 0..2 {
        app.job(deploy_run(&site, Some(1)))
            .await
            .assert_released_after(30.seconds());
    }
    app.assert_database_count("audit_logs", 1).await;
    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>
    })
    .await?;
    for _ in 0..2 {
        app.job(deploy_run(&site, Some(1))).attempt(2).await.assert_succeeded();
    }

    app.assert_database_count("deployments", 1).await;
    queue.assert_pushed::<RunDeployment>();
    Ok(())
}

#[laravel::test]
async fn one_build_started_twice_at_once_is_one_deployment(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let build = Build {
        run_id: 555,
        run_attempt: 1,
        received_at: None,
        found: None,
    };

    let start = || deploy_build(&site, &releases[0], build);
    let (first, second) = tokio::join!(start(), start());
    // The one that finds the site locked is told to wait, and its retry gets the same deployment.
    for result in [first, second] {
        assert!(result.is_ok() || result.is_err_and(|error| error.is::<SiteBusy>()));
    }
    app.assert_database_count("deployments", 1).await;
    start().await?;
    app.assert_database_count("deployments", 1).await;

    // The database refuses a second one, whatever the code does.
    let copy = create!(Deployment {
        team_id: team.id,
        site: &site,
        release: &releases[0],
        trigger: Trigger::Push,
        github_run_id: Some(555u64),
        github_run_attempt: Some(1u64),
        actor: "GitHub",
    })
    .await;
    assert!(copy.is_err_and(|error| db::is_unique_violation(&error)));
    app.assert_database_count("deployments", 1).await;
    Ok(())
}

#[laravel::test(app = app_with_queue_table)]
async fn a_deployment_whose_job_was_not_queued_is_sent_again_by_the_retry(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    build_on_github(&app);

    statement("ALTER TABLE jobs RENAME TO jobs_away").await?;
    app.job(deploy_run(&site, Some(1))).await.assert_failed();
    statement("ALTER TABLE jobs_away RENAME TO jobs").await?;
    app.job(deploy_run(&site, Some(1))).attempt(2).await.assert_succeeded();

    app.assert_database_count("deployments", 1).await;
    app.assert_database_count("audit_logs", 1).await;
    assert_eq!(queued_jobs("deployments.run").await?, 1);
    Ok(())
}

#[laravel::test(app = app_with_queue_table)]
async fn a_build_is_scheduled_after_the_queue_failed(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let body = build_body(&site, 1);

    statement("ALTER TABLE jobs RENAME TO jobs_away").await?;
    deliver(&app, "workflow_run", "d-1", &body)
        .await
        .assert_status(202)
        .assert_json_path("status", "pending");
    builds::finish_pending().await?;
    statement("ALTER TABLE jobs_away RENAME TO jobs").await?;

    // The webhook request may still be at work, so it gets a minute.
    builds::finish_pending().await?;
    app.assert_database_count("jobs", 0).await;
    app.travel_to(laravel::now().plus(2.minutes()));
    builds::finish_pending().await?;
    builds::finish_pending().await?;
    assert_eq!(queued_jobs("github.deploy_run").await?, 1);

    deliver(&app, "workflow_run", "d-1", &body)
        .await
        .assert_ok()
        .assert_json_path("status", "duplicate");
    assert_eq!(queued_jobs("github.deploy_run").await?, 1);
    Ok(())
}

#[laravel::test(app = app_with_queue_table)]
async fn a_redelivery_finishes_what_the_first_delivery_left(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let first = Site::factory().recycle(&team).create().await?;
    let mut second = Site::factory().recycle(&team).create().await?;
    update!(second {
        repository: first.repository.as_str(),
        branch: first.branch.as_str()
    })
    .await?;
    build_on_github(&app);
    let body = build_body(&first, 1);

    // The queue takes the job of the first site only.
    statement("CREATE UNIQUE INDEX one_job ON jobs (queue)").await?;
    deliver(&app, "workflow_run", "d-1", &body).await.assert_status(202);
    app.assert_database_count("jobs", 1).await;
    statement("DROP INDEX one_job").await?;

    deliver(&app, "workflow_run", "d-1", &body)
        .await
        .assert_status(202)
        .assert_json_path("sites", 2);
    // The first site has two jobs now, and still gets one deployment.
    app.assert_database_count("jobs", 3).await;
    for site in [&first, &first, &second] {
        app.job(deploy_run(site, Some(1))).await.assert_succeeded();
    }
    app.assert_database_count("deployments", 2).await;
    for site in [&first, &second] {
        app.assert_database_has("deployments", json!({ "site_id": site.id, "github_run_id": 555 }))
            .await;
    }
    Ok(())
}

#[laravel::test]
async fn a_late_build_does_not_replace_a_newer_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    build_on_github(&app);
    let (site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 556).await?;
    deploy(&site, &releases[0], Trigger::Manual, Actor::User(&user)).await?;
    app.travel_to(laravel::now().plus(5.minutes()));
    let mut late = create!(GitHubDelivery {
        delivery_id: "d-1",
        event: "workflow_run",
        pending_build: Some(PendingBuild {
            team_id: team.id,
            installation_id: 77,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            sha: SHA.to_owned(),
            run_id: 555,
            run_attempt: 1,
            message: String::new(),
        }),
    })
    .await?;

    // It waits for the newer one, which could still fail.
    assert_eq!(builds::schedule(&mut late).await?, 1);
    assert_eq!(late.pending_build, None);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.received_at == Some(late.created_at));
    let job = || DeployWorkflowRun {
        received_at: Some(late.created_at),
        ..deploy_run(&site, Some(1))
    };
    app.job(job()).await.assert_released_after(30.seconds());
    finish_deployments().await?;
    app.job(job()).attempt(2).await.assert_succeeded();
    app.assert_database_count("deployments", 1).await;
    app.assert_database_has("audit_logs", json!({ "action": "deploy", "result": "skipped" }))
        .await;
    Ok(())
}

#[laravel::test]
async fn an_older_build_that_a_person_starts_again_is_deployed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = build_on_github(&app);
    support::github_attempt(&http, 555, 2, SHA);
    let (site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 556).await?;
    let again = |run_attempt| DeployWorkflowRun {
        received_at: Some(laravel::now().timestamp()),
        ..deploy_run(&site, Some(run_attempt))
    };
    let early = again(2);
    app.travel_to(laravel::now().plus(5.minutes()));
    deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    finish_deployments().await?;

    // This one arrived before the newer build was deployed.
    app.job(early).await.assert_succeeded();
    app.assert_database_count("deployments", 1).await;

    app.travel_to(laravel::now().plus(5.minutes()));
    support::github_attempt(&http, 555, 3, SHA);
    app.job(again(3)).await.assert_succeeded();
    app.assert_database_count("deployments", 2).await;
    Ok(())
}

/// The newer build is on its way already when the older one is ready again.
#[laravel::test]
async fn a_build_started_again_does_not_replace_a_newer_one_that_went_live_while_it_waited(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    support::github_attempt(&build_on_github(&app), 555, 2, SHA);
    let (site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 556).await?;
    deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    app.travel_to(laravel::now().plus(1.minutes()));
    let received_at = Some(laravel::now().timestamp());
    let again = || DeployWorkflowRun {
        received_at,
        ..deploy_run(&site, Some(2))
    };
    app.job(again()).await.assert_released_after(30.seconds());
    app.travel_to(laravel::now().plus(4.minutes()));
    finish_deployments().await?;

    app.job(again()).attempt(2).await.assert_succeeded();
    app.assert_database_count("deployments", 1).await;
    // Its release is in the list, but nobody is asked to deploy it.
    let offered = deploy_target(&site).await?.or_abort(404)?;
    assert_eq!(offered.github_run_id, Some(556));

    // Also not after another try of the newer one failed.
    support::deployed(&site, &releases[0], DeploymentStatus::Failed).await?;
    let offered = app
        .get(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&owner)
        .await
        .json();
    assert_eq!(offered["sha"], releases[0].sha, "{offered}");
    Ok(())
}

#[laravel::test]
async fn only_a_newer_build_of_the_same_branch_that_went_live_holds_one_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    build_on_github(&app);
    for (branch, status) in [
        ("main", DeploymentStatus::Failed),
        ("main", DeploymentStatus::RolledBack),
        ("next", DeploymentStatus::Succeeded),
    ] {
        let (site, mut releases) = support::site_with_releases(&team, 1).await?;
        support::built_by_run(&mut releases[0], 556).await?;
        let release = &mut releases[0];
        update!(release { branch: Some(branch) }).await?;
        let mut newer = deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
        update!(newer { status }).await?;

        app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
        assert!(
            site.deployments()
                .filter(Deployment::github_run_id.eq(555))
                .exists()
                .await?,
            "{branch} {status:?}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_build_that_waited_does_not_replace_a_newer_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 556).await?;
    build_on_github(&app);
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    app.job(deploy_run(&site, Some(1)))
        .await
        .assert_released_after(30.seconds());

    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>
    })
    .await?;
    deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    app.job(deploy_run(&site, Some(1)))
        .attempt(2)
        .await
        .assert_released_after(30.seconds());
    finish_deployments().await?;
    for attempt in [3, 4] {
        app.job(deploy_run(&site, Some(1)))
            .attempt(attempt)
            .await
            .assert_succeeded();
    }

    app.assert_database_count("deployments", 1).await;
    queue.assert_pushed_times::<RunDeployment>(1);
    let skipped = AuditLog::query().filter(AuditLog::result.eq("skipped")).get().await?;
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        skipped[0].meta.as_ref().unwrap()["reason"],
        "A newer build is live already."
    );

    // A person can still deploy it.
    let older = Release::first_where(Release::github_run_id.eq(555))
        .await?
        .or_abort(404)?;
    deploy(&site, &older, Trigger::Manual, Actor::User(&user)).await?;
    app.assert_database_count("deployments", 2).await;
    Ok(())
}

#[laravel::test(app = app_with_queue_table)]
async fn a_job_queued_before_the_upgrade_deploys_the_attempt_it_was_queued_for(
    app: Application,
) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    support::github_attempt(&build_on_github(&app), 555, 2, SHA);
    for delivery_id in ["workflow_run:555:1", "workflow_run:555:2", "workflow_run:5551:3"] {
        create!(GitHubDelivery {
            delivery_id,
            event: "workflow_run"
        })
        .await?;
    }
    deploy_run(&site, None).dispatch().await?;
    statement("UPDATE jobs SET payload = replace(payload::text, '\"run_attempt\":null,', '')").await?;
    assert_eq!(queued_jobs("run_attempt").await?, 0);

    app.command("queue:work --queue=high --max-jobs=1")
        .await
        .assert_successful();

    app.assert_database_has(
        "deployments",
        json!({ "site_id": site.id, "github_run_id": 555, "github_run_attempt": 2 }),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn a_repeated_installation_delivery_changes_nothing(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let github_app = support::github_app(&team).await?;

    for (delivery, action, status, installation) in [
        ("d-1", "created", "ok", Some(9090)),
        ("d-2", "deleted", "ok", None),
        ("d-1", "created", "duplicate", None),
    ] {
        deliver(&app, "installation", delivery, &installation_body(action))
            .await
            .assert_ok()
            .assert_json_path("status", status);
        let stored = GitHubApp::find_or_fail(github_app.id).await?;
        assert_eq!(stored.installation_id, installation);
    }
    Ok(())
}

/// The page of the site says that no build arrives, from the message on and until the app is there again.
#[laravel::test]
async fn a_site_says_that_the_app_was_removed(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        repository_id: 4242_u64
    })
    .await?;
    let url = format!("/sites/{}", site.public_id);
    for (delivery, action, lost) in [
        ("d-1", "created", false),
        ("d-2", "deleted", true),
        ("d-3", "created", false),
        ("d-4", "suspend", true),
    ] {
        deliver(&app, "installation", delivery, &installation_body(action))
            .await
            .assert_ok();
        let page = app.get(&url).acting_as(&owner).await.assert_inertia();
        assert_eq!(page.prop("site.repository_lost"), Some(&json!(lost)), "{action}");
    }
    Ok(())
}

/// GitHub's answer about the run is older than its message. The build is not lost for that.
#[laravel::test]
async fn an_older_answer_about_a_run_is_asked_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = build_on_github(&app);
    app.job(deploy_run(&site, Some(2)))
        .await
        .assert_released_after(1.minutes());
    app.assert_database_count("deployments", 0).await;
    queue.assert_nothing_pushed();

    // It knows the attempt, but not yet that it is done.
    let running = support::workflow_run_json(555, SHA, "main", "push", "success", 4242)
        .replace(r#""run_attempt":1"#, r#""run_attempt":2"#)
        .replace(r#""status":"completed""#, r#""status":"in_progress""#)
        .replace(r#""conclusion":"success""#, r#""conclusion":null"#);
    http.always("/actions/runs/555", 200, running);
    http.always("/runs/555/artifacts", 200, support::artifacts_json(SHA));
    app.job(deploy_run(&site, Some(2)))
        .await
        .assert_released_after(1.minutes());

    support::github_attempt(&http, 555, 2, SHA);
    app.job(deploy_run(&site, Some(2))).attempt(2).await.assert_succeeded();
    app.assert_database_count("deployments", 1).await;
    Ok(())
}

#[laravel::test]
async fn rebuilding_a_commit_records_a_separate_artifact_without_changing_the_first(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    app.swap(GitHub::fake(http.clone()));
    for (attempt, id) in [(1, "9001"), (2, "9002"), (3, "9002")] {
        support::github_attempt(&http, 555, attempt, SHA);
        let artifacts = support::artifacts_json(SHA).replace("9001", id);
        http.always("/runs/555/artifacts", 200, artifacts);
        let mut job = deploy_run(&site, Some(attempt));
        job.message = format!("Build {attempt}");
        app.job(job).await.assert_succeeded();
        finish_deployments().await?;
    }
    let releases = site.releases().order_by(Release::id).get().await?;
    assert_eq!(releases.len(), 2);
    for (index, release) in releases.iter().enumerate() {
        let id = 9001 + index as u64;
        assert_eq!(release.build_id, Some(id));
        assert_eq!(release.github_artifact_id, Some(id));
        assert_eq!(release.message, format!("Build {}", index + 1));
        assert_eq!(release.path, format!("{}/releases/{SHA}-{id}", site.base_dir()));
        assert_eq!(release.kept_position, None);
    }
    assert_eq!(
        site.deployments()
            .order_by(Deployment::id)
            .pluck(Deployment::release_id)
            .await?,
        [releases[0].id, releases[1].id, releases[1].id]
    );
    Ok(())
}
