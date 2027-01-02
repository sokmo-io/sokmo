//! One GitHub build of one site gives exactly one deployment, whatever is retried or redelivered.

use crate::server_builds::{head, queued, shop};
use crate::support;

use std::sync::Arc;

use app::actions::deployments::{
    Actor, Build, LiveUnknown, SiteBusy, deploy, deploy_build, deploy_target, release_of, rollback,
};
use app::actions::{builds, recovery};
use app::jobs::{CheckLiveRelease, DeployWorkflowRun, RunDeployment};
use app::models::{
    AuditLog, BuildsOn, Deployment, DeploymentStatus, GitHubApp, GitHubDelivery, PendingBuild, Release, Runtime, Site,
    SiteStatus, Trigger, User,
};
use app::services::github::GitHub;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::{db, queue};
use sokmo_github::FakeHttpClient;
use sokmo_github::webhook::sign;

pub(super) const SHA: &str = "4f2a9c1e0b7d3a5f6e8c9b0a1d2e3f4a5b6c7d8e";
pub(super) const RUN_STARTED: &str = "2026-12-19T09:00:00Z";
/// True while the newer build is live, after somebody went back from it, and while it is on its way.
pub(super) const OLDER_BUILD: &str =
    "A newer build was deployed already, or is on its way. To deploy this one, start its run again on GitHub.";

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
            "run_started_at": RUN_STARTED,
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

pub(super) fn build_on_github(app: &Application) -> Arc<FakeHttpClient> {
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_runs(&http, &[], &[]);
    support::github_build(&http, 555, SHA);
    app.swap(GitHub::fake(Arc::clone(&http)));
    http
}

pub(super) fn deploy_run(site: &Site, run_attempt: Option<u64>) -> DeployWorkflowRun {
    DeployWorkflowRun {
        site_id: site.id,
        sha: SHA.to_owned(),
        run_id: 555,
        run_attempt,
        started_at: None,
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
        started_at: None,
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
            started_at: None,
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

/// Somebody went back to GitHub Actions while an older run was still on its way.
#[laravel::test]
async fn a_run_from_before_the_last_build_of_the_server_stays_out(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    build_on_github(&app);
    let started: Timestamp = RUN_STARTED.parse()?;
    for (minutes, status, said, deployed) in [
        (5, DeploymentStatus::Succeeded, Some(started), false),
        // It never went live.
        (5, DeploymentStatus::Failed, Some(started), true),
        // The run began after it.
        (-5, DeploymentStatus::Succeeded, Some(started), true),
        // A panel from before queued it, and nobody can say when the run began.
        (-5, DeploymentStatus::Succeeded, None, false),
        (-5, DeploymentStatus::Failed, None, true),
    ] {
        let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
        let release = &mut releases[0];
        update!(release {
            built_here: true,
            branch: Some("main"),
            created_at: started.plus(minutes.minutes()),
        })
        .await?;
        support::deployed(&site, release, status).await?;
        if status == DeploymentStatus::Failed {
            update!(site {
                current_release_id: None::<u64>
            })
            .await?;
        }
        let job = DeployWorkflowRun {
            started_at: said,
            ..deploy_run(&site, Some(1))
        };
        app.job(job).await.assert_succeeded();
        let builds = site
            .deployments()
            .filter(Deployment::github_run_id.eq(555u64))
            .count()
            .await?;
        assert_eq!(builds, u64::from(deployed), "{minutes} {status:?} {said:?}");
        if deployed {
            continue;
        }
        let skipped = AuditLog::query()
            .filter(AuditLog::result.eq("skipped"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        let reason = match said {
            Some(_) => OLDER_BUILD,
            None => {
                "This may be older than what the server built last, because its start time is missing. Press Deploy \
                 now to deploy it."
            }
        };
        assert_eq!(skipped.meta.as_ref().unwrap()["reason"], reason);
        // Deploy now offers it only when nobody can say that it is older. A person can still choose it, and then it
        // is on offer as long as it is live.
        let offered = async || -> laravel::Result<bool> {
            let site = Site::find_or_fail(site.id).await?;
            Ok(deploy_target(&site).await?.and_then(|target| target.github_run_id) == Some(555))
        };
        assert_eq!(offered().await?, said.is_none());
        if said.is_some() {
            let older = site
                .releases()
                .filter(Release::github_run_id.eq(555u64))
                .first_or_fail()
                .await?;
            let chosen = deploy(&site, &older, Trigger::Manual, Actor::GitHub).await?;
            assert_eq!(chosen.release_id, older.id);
            finish_deployments().await?;
            support::is_live(&site, &older).await?;
            assert!(offered().await?);
            support::is_live(&site, &releases[0]).await?;
            assert!(!offered().await?);
        }
    }
    app.assert_database_has("audit_logs", json!({ "action": "deploy", "result": "skipped" }))
        .await;

    // GitHub's message says when the run began.
    let site = Site::factory().recycle(&team).create().await?;
    deliver(&app, "workflow_run", "d-1", &build_body(&site, 1))
        .await
        .assert_status(202);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == site.id && job.started_at == Some(started));
    Ok(())
}

/// The deploy of the newer code failed its check and did not go back, so that code is live.
#[laravel::test]
async fn a_late_run_does_not_replace_live_code_whose_deploy_failed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let started: Timestamp = RUN_STARTED.parse()?;
    for on_server in [true, false] {
        let http = build_on_github(&app);
        http.always("/compare/", 200, r#"{"status":"ahead"}"#);
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, (run, minutes)) in releases.iter_mut().zip([(553_u64, -5), (556, 5)]) {
            update!(release {
                built_here: on_server,
                branch: Some("main"),
                github_run_id: (!on_server).then_some(run),
                created_at: started.plus(minutes.minutes()),
            })
            .await?;
        }
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        let mut failed = support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
        update!(failed {
            finished_at: Some(laravel::now().timestamp())
        })
        .await?;
        let of_the_run = || site.deployments().filter(Deployment::github_run_id.eq(555_u64));

        let late = DeployWorkflowRun {
            started_at: Some(started),
            ..deploy_run(&site, Some(1))
        };
        app.job(late).await.assert_succeeded();
        assert_eq!(of_the_run().count().await?, 0, "{on_server}");
        let skipped = AuditLog::query()
            .filter(AuditLog::result.eq("skipped"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        assert_eq!(skipped.meta.as_ref().unwrap()["reason"], OLDER_BUILD);

        // Deploy now offers the live one again, and none from before it.
        let plan = app
            .get(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&user)
            .await
            .json();
        assert_eq!(plan["release_id"], releases[1].id, "{on_server} {plan}");

        // Somebody chose the old one under Deployments, and it did not go live.
        let old = site.releases().filter(Release::github_run_id.eq(555_u64));
        let old = old.first_or_fail().await?;
        assert!(old.outdated);
        support::deployed(&site, &old, DeploymentStatus::Failed).await?;
        let plan = app
            .get(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&user)
            .await
            .json();
        let error = plan["error"].as_str().unwrap_or_default();
        assert!(error.contains("older than what is live"), "{on_server} {plan}");

        // Who starts the old run again after that wants it.
        support::github_attempt(&http, 555, 2, SHA);
        app.travel(1.minute());
        let again = DeployWorkflowRun {
            started_at: Some(laravel::now().timestamp()),
            received_at: Some(laravel::now().timestamp()),
            ..deploy_run(&site, Some(2))
        };
        app.job(again).await.assert_succeeded();
        assert_eq!(of_the_run().count().await?, 1, "{on_server}");
    }
    Ok(())
}

/// The deploy of the newer code stopped without a word, so the server is asked which release is live.
#[laravel::test]
async fn a_run_that_may_be_older_waits_until_the_live_release_is_known(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    build_on_github(&app);
    let started: Timestamp = RUN_STARTED.parse()?;
    for (run, minutes, waits) in [
        (Some(556_u64), 5, true),
        (None, 5, true),
        (Some(554), -5, false),
        (None, -5, false),
    ] {
        let case = format!("{run:?} {minutes}");
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        let last = &mut releases[1];
        update!(last {
            built_here: run.is_none(),
            branch: Some("main"),
            github_run_id: run,
            created_at: started.plus(minutes.minutes()),
        })
        .await?;
        support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
        let knows = async |live: Option<&Release>| -> laravel::Result<DeployWorkflowRun> {
            let mut site = Site::find_or_fail(site.id).await?;
            update!(site {
                status: SiteStatus::Down,
                current_release_id: live.map(|live| live.id),
            })
            .await?;
            Ok(DeployWorkflowRun {
                started_at: Some(started),
                ..deploy_run(&site, Some(1))
            })
        };
        let of_the_run = || site.deployments().filter(Deployment::github_run_id.eq(555_u64));

        let outcome = app.job(knows(None).await?).await;
        if !waits {
            outcome.assert_succeeded();
            assert_eq!(of_the_run().count().await?, 1, "{case}");
            continue;
        }
        outcome.assert_released_after(30.seconds());
        assert_eq!(of_the_run().count().await?, 0, "{case}");

        // The newer one is live after all. Or it never went live.
        app.job(knows(Some(&releases[1])).await?)
            .attempt(2)
            .await
            .assert_succeeded();
        assert_eq!(of_the_run().count().await?, 0, "{case}");
        app.job(knows(Some(&releases[0])).await?).await.assert_succeeded();
        assert_eq!(of_the_run().count().await?, 1, "{case}");
    }
    Ok(())
}

/// A server problem made the deploy of the newer code fail, but its release stayed live. Then somebody went back, and the
/// worker of that rollback died, so nobody knows which of the two is live.
#[laravel::test(app = support::single_health_attempt)]
async fn a_late_run_does_not_replace_what_an_interrupted_rollback_can_have_left(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (runs, deployed) in [([553, 556], 0), ([553, 554], 1)] {
        let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip(runs) {
            support::built_by_run(release, run).await?;
        }
        update!(site {
            current_release: &releases[0]
        })
        .await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::fails_and_stays_live(&app, &site, &releases[1]).await?;

        let site = Site::find_or_fail(site.id).await?;
        let mut back = rollback(&site, &releases[0], Actor::User(&user)).await?;
        update!(back {
            status: DeploymentStatus::Running,
            started_at: laravel::now().minus((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes()),
        })
        .await?;
        assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
        assert!(Site::find_or_fail(site.id).await?.release_unknown());

        build_on_github(&app);
        app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
        let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        assert_eq!(started.count().await?, deployed, "{runs:?}");
    }
    Ok(())
}

/// The newest deploy did nothing on the server, so the lost one before it still can have put its release live.
#[laravel::test]
async fn a_deploy_that_never_began_does_not_hide_a_lost_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (lost, waits) in [(556, true), (554, false)] {
        let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip([553, lost]) {
            support::built_by_run(release, run).await?;
        }
        support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
        update!(site {
            status: SiteStatus::Down,
            current_release_id: None::<u64>,
        })
        .await?;
        support::never_begins(&app, &site, &releases[0]).await?;
        assert!(Site::find_or_fail(site.id).await?.release_unknown());

        build_on_github(&app);
        let outcome = app.job(deploy_run(&site, Some(1))).await;
        let started = || site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        if waits {
            outcome.assert_released_after(30.seconds());
            assert_eq!(started().count().await?, 0);
            // The server says that the lost one changed nothing.
            let mut site = Site::find_or_fail(site.id).await?;
            update!(site {
                current_release: &releases[0]
            })
            .await?;
            app.job(deploy_run(&site, Some(1))).attempt(2).await.assert_succeeded();
        } else {
            outcome.assert_succeeded();
        }
        assert_eq!(started().count().await?, 1, "{lost}");
    }
    Ok(())
}

/// The newest deploy failed in its migration, so the one before it still can be live. Its worker died in that step too,
/// but nobody told how it went on.
#[laravel::test]
async fn a_deploy_that_failed_before_the_switch_does_not_hide_a_lost_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (lost, waits) in [(556, true), (554, false)] {
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip([553, lost]) {
            support::built_by_run(release, run).await?;
        }
        support::is_live(&site, &releases[0]).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::loses_its_worker(&site, &releases[1]).await?;
        support::fails_before_the_switch(&app, &site, &releases[0]).await?;

        build_on_github(&app);
        let outcome = app.job(deploy_run(&site, Some(1))).await;
        let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        if waits {
            outcome.assert_released_after(30.seconds());
            assert_eq!(started.count().await?, 0);
            // The server says that the lost one changed nothing.
            support::is_live(&site, &releases[0]).await?;
            app.job(deploy_run(&site, Some(1))).attempt(2).await.assert_succeeded();
        } else {
            outcome.assert_succeeded();
        }
        assert_eq!(started.count().await?, 1, "{lost}");
    }
    Ok(())
}

/// The server was to build a newer release, and a person stopped that before it began. So the lost deploy before it still
/// can be what is live.
#[laravel::test]
async fn a_stopped_build_does_not_hide_a_lost_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (lost, waits) in [(554, false), (556, true)] {
        let mut site = shop(&team).await?;
        let mut before = site.releases().first_or_fail().await?;
        support::built_by_run(&mut before, 553).await?;
        support::deployed(&site, &before, DeploymentStatus::Succeeded).await?;
        let mut release = Release::factory().for_(Release::site, &site).create().await?;
        support::built_by_run(&mut release, lost).await?;
        support::loses_its_worker(&site, &release).await?;

        let build = queued(&site, &"3".repeat(40)).await?;
        let stopped = Deployment::find_or_fail(build.deployment_id).await?;
        app.delete(format!("/deployments/{}/build", stopped.public_id))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_redirect();
        let stopped = Deployment::find_or_fail(stopped.id).await?;
        assert!(stopped.build_stopped && stopped.started_at.is_some());
        update!(site {
            builds_on: BuildsOn::Github
        })
        .await?;
        let site = Site::find_or_fail(site.id).await?;
        assert!(site.release_unknown());

        build_on_github(&app);
        let outcome = app.job(deploy_run(&site, Some(1))).await;
        if waits {
            outcome.assert_released_after(30.seconds());
        } else {
            outcome.assert_succeeded();
        }
        let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        assert_eq!(started.count().await?, u64::from(!waits), "{lost}");
    }
    Ok(())
}

/// Its first deploy failed because of the server and left it live. Then the worker of a redeploy died, and somebody went
/// to the release before while nobody knew what was live. So no later deploy says that it was live.
#[laravel::test(app = support::single_health_attempt)]
async fn a_redeploy_that_died_does_not_hide_that_its_release_was_live(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (run, deployed) in [(556, 0), (554, 1)] {
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip([553, run]) {
            support::built_by_run(release, run).await?;
        }
        support::is_live(&site, &releases[0]).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::fails_and_stays_live(&app, &site, &releases[1]).await?;
        support::loses_its_worker(&site, &releases[1]).await?;
        let unknown = Site::find_or_fail(site.id).await?;
        let mut back = deploy(&unknown, &releases[0], Trigger::Manual, Actor::GitHub).await?;
        assert_eq!(back.previous_release_id, None);
        update!(back {
            status: DeploymentStatus::Succeeded,
            finished_at: laravel::now(),
        })
        .await?;
        let mut site = support::is_live(&site, &releases[0]).await?;
        update!(site { status: SiteStatus::Up }).await?;

        build_on_github(&app);
        app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
        let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        assert_eq!(started.count().await?, deployed, "{run}");
        let skipped = AuditLog::query().filter(AuditLog::result.eq("skipped")).get().await?;
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].meta.as_ref().unwrap()["reason"], OLDER_BUILD);
    }
    Ok(())
}

/// The worker of the newer deploy died, and the server said that its release is live. Then a person went to the release
/// before. Only that last deploy says now what was live when it began.
#[laravel::test]
async fn a_late_run_does_not_replace_a_choice_after_a_lost_deploy_was_found_live(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (run, deployed) in [(556, 0), (554, 1)] {
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip([553, run]) {
            support::built_by_run(release, run).await?;
        }
        support::is_live(&site, &releases[0]).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::loses_its_worker(&site, &releases[1]).await?;
        let known = support::is_live(&site, &releases[1]).await?;
        let mut back = deploy(&known, &releases[0], Trigger::Manual, Actor::GitHub).await?;
        assert_eq!(back.previous_release_id, Some(releases[1].id));
        update!(back {
            status: DeploymentStatus::Succeeded,
            finished_at: laravel::now(),
        })
        .await?;
        support::is_live(&site, &releases[0]).await?;

        build_on_github(&app);
        app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
        let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        assert_eq!(started.count().await?, deployed, "{run}");
    }
    Ok(())
}

/// The person started the old run again after the newer code went live, and then a redeploy of that code changed nothing.
#[laravel::test]
async fn a_redeploy_that_changed_nothing_does_not_skip_a_run_started_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (redeploy, deployed) in [("never began", 1), ("failed before the switch", 1), ("went live", 0)] {
        let (site, mut releases) = support::site_with_releases(&team, 1).await?;
        support::built_by_run(&mut releases[0], 556).await?;
        let mut live = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        update!(live {
            finished_at: laravel::now()
        })
        .await?;
        app.travel(10.minutes());
        let again = DeployWorkflowRun {
            received_at: Some(laravel::now().timestamp()),
            ..deploy_run(&site, Some(2))
        };
        app.travel(1.minute());
        match redeploy {
            "never began" => drop(support::never_begins(&app, &site, &releases[0]).await?),
            "failed before the switch" => support::fails_before_the_switch(&app, &site, &releases[0]).await?,
            _ => {
                let mut again = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
                update!(again {
                    finished_at: laravel::now()
                })
                .await?;
            }
        }
        support::github_attempt(&build_on_github(&app), 555, 2, SHA);
        app.job(again).await.assert_succeeded();
        let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        assert_eq!(started.count().await?, deployed, "{redeploy}");
    }
    Ok(())
}

/// Deploy now offers no new build, and a window that still shows one is refused. Both say why, and nothing begins.
async fn asks_for_the_live_release(
    app: &Application,
    user: &User,
    site: &Site,
    release: Option<&Release>,
) -> laravel::Result<()> {
    let url = format!("/sites/{}/deploy", site.public_id);
    let plan = app.get(&url).acting_as(user).await.json();
    let error = plan["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("still asking the server which release is live"),
        "{plan}"
    );

    let deploys = site.deployments().count().await?;
    let refused = app
        .post(&url)
        .acting_as(user)
        .json(json!({
            "sha": SHA, "release_id": release.map(|release| release.id), "artifact_id": 9001, "branch": site.branch,
        }))
        .await
        .json();
    assert_eq!(refused["errors"]["deploy"], json!([error]), "{refused}");
    assert_eq!(site.deployments().count().await?, deploys);
    Ok(())
}

/// The build was saved before the newer one began, or after that one was lost. Its job has ended, so nobody looks at the
/// build again, and still it is on offer as soon as the server says that the newer one is not live.
#[laravel::test]
async fn a_build_is_on_offer_again_when_the_live_release_is_known(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    for (saved_before, newer_is_live) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("before: {saved_before}, newer: {newer_is_live}");
        let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip([553, 556]) {
            support::built_by_run(release, run).await?;
        }
        support::is_live(&site, &releases[0]).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        let http = build_on_github(&app);
        http.always("/compare/", 200, r#"{"status":"ahead"}"#);
        if saved_before {
            update!(site {
                environment_pending_at: laravel::now()
            })
            .await?;
            app.job(deploy_run(&site, Some(1)))
                .await
                .assert_released_after(30.seconds());
            update!(site {
                environment_pending_at: None::<Timestamp>
            })
            .await?;
        }
        support::loses_its_worker(&site, &releases[1]).await?;
        if !saved_before {
            app.job(deploy_run(&site, Some(1)))
                .await
                .assert_released_after(30.seconds());
        }
        let build = site.releases().filter(Release::github_run_id.eq(555_u64));
        let build = build.first_or_fail().await?;
        asks_for_the_live_release(&app, &user, &site, Some(&build)).await?;

        let live = &releases[usize::from(newer_is_live)];
        support::is_live(&site, live).await?;
        let url = format!("/sites/{}/deploy", site.public_id);
        let plan = app.get(&url).acting_as(&user).await.json();
        assert_eq!(plan["release_id"] == build.id, !newer_is_live, "{case}: {plan}");
        if !newer_is_live {
            let confirmed = json!({
                "sha": SHA, "live_sha": live.sha, "live_id": live.id, "release_id": build.id, "branch": site.branch,
            });
            app.post(&url).acting_as(&user).json(confirmed).await.assert_redirect();
            let started = site.deployments().filter(Deployment::release_id.eq(build.id));
            assert_eq!(started.count().await?, 1, "{case}");
        }
    }
    Ok(())
}

/// The server was away for more than a day, so the checks have ended. Who opens Deploy now reads that Sokmo asks the
/// server, and that is true.
#[laravel::test]
async fn deploy_now_asks_the_server_again_when_the_checks_have_ended(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    build_on_github(&app).always("/compare/", 200, r#"{"status":"ahead"}"#);
    support::FakeRemote::new().refusing("ssh: timed out").install(&app);
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    for (release, run) in releases.iter_mut().zip([553, 555]) {
        support::built_by_run(release, run).await?;
    }
    support::is_live(&site, &releases[0]).await?;
    let queue = queue::fake();
    support::loses_its_worker(&site, &releases[0]).await?;
    let lost = site.deployments().first_or_fail().await?;
    let check = || CheckLiveRelease { deployment_id: lost.id };
    app.job(check()).await.assert_succeeded();
    drop(queue);

    let opened = async || -> laravel::Result<()> {
        let url = format!("/sites/{}/deploy", site.public_id);
        let plan = app.get(url).acting_as(&user).await.json();
        assert_eq!(plan["error"], LiveUnknown.to_string(), "{plan}");
        Ok(())
    };
    let queue = queue::fake();
    opened().await?;
    // The server was asked a moment ago.
    queue.assert_not_pushed::<CheckLiveRelease>();

    app.travel(25.hours());
    recovery::recover_lost_runs().await?;
    queue.assert_not_pushed::<CheckLiveRelease>();
    opened().await?;
    opened().await?;
    queue.assert_pushed_times::<CheckLiveRelease>(1);
    queue.assert_pushed_where::<CheckLiveRelease>(|check| check.deployment_id == lost.id);
    // It is still away, and somebody opens the window again at once.
    app.job(check()).await.assert_succeeded();
    opened().await?;
    queue.assert_pushed_times::<CheckLiveRelease>(1);
    // Much later the sentence has to be true again.
    app.travel(1.hour());
    opened().await?;
    queue.assert_pushed_times::<CheckLiveRelease>(2);
    Ok(())
}

/// What Deploy now offers here needs no answer of the server: a release that was tried before, or the newest commit, which
/// the server of the site builds. The server is asked all the same.
#[laravel::test]
async fn deploy_now_asks_the_server_also_when_its_offer_does_not_wait(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    for on_server in [false, true] {
        let site = shop(&team).await?;
        let mut release = site.releases().first_or_fail().await?;
        support::built_by_run(&mut release, 553).await?;
        let mut row = Site::find_or_fail(site.id).await?;
        if !on_server {
            update!(row {
                builds_on: BuildsOn::Github
            })
            .await?;
        }
        let queue = queue::fake();
        support::loses_its_worker(&site, &release).await?;
        drop(queue);

        app.travel(25.hours());
        let http = build_on_github(&app);
        http.always("/compare/", 200, r#"{"status":"ahead"}"#);
        let queue = queue::fake();
        let url = format!("/sites/{}/deploy", site.public_id);
        for _ in 0..2 {
            if on_server {
                let http = Arc::new(FakeHttpClient::new());
                head(&http, SHA);
                app.swap(GitHub::fake(http));
            }
            let plan = app.get(&url).acting_as(&user).await.json();
            assert_eq!(plan["error"], json!(null), "{plan}");
            let offered = if on_server { SHA } else { release.sha.as_str() };
            assert_eq!(plan["sha"], offered, "{plan}");
        }
        queue.assert_pushed_times::<CheckLiveRelease>(1);
        if on_server {
            let http = Arc::new(FakeHttpClient::new());
            head(&http, SHA);
            app.swap(GitHub::fake(http));
            app.post(&url)
                .acting_as(&user)
                .json(json!({ "sha": SHA, "branch": site.branch, "builds_on": "server" }))
                .await
                .assert_redirect();
            let build = site
                .releases()
                .filter(Release::sha.eq(SHA) & Release::built_here.eq(true));
            assert_eq!(build.count().await?, 1);
        }
    }
    Ok(())
}

/// Who picks a build under Deployments wants it, whatever is live.
#[laravel::test]
async fn a_chosen_build_needs_no_answer_about_the_live_release(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, mut releases) = support::site_with_releases(&team, 3).await?;
    for (release, run) in releases.iter_mut().zip([553, 555, 556]) {
        support::built_by_run(release, run).await?;
    }
    support::is_live(&site, &releases[0]).await?;
    support::loses_its_worker(&site, &releases[2]).await?;
    let url = format!("/sites/{}/deploy", site.public_id);
    let build = &releases[1];
    let plan = app
        .get(format!("{url}?release_id={}", build.id))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(plan["release_id"], build.id, "{plan}");
    app.post(&url)
        .acting_as(&user)
        .json(json!({ "sha": build.sha, "release_id": build.id, "branch": site.branch, "chosen": true }))
        .await
        .assert_redirect();
    let started = site.deployments().filter(Deployment::release_id.eq(build.id));
    assert_eq!(started.count().await?, 1);
    Ok(())
}

/// The message about the build did not come, so only GitHub has it.
#[laravel::test]
async fn a_build_that_only_github_knows_waits_for_the_live_release_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let run = support::workflow_run_json(555, SHA, "main", "push", "success", 4242);
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_runs(
        &http,
        &[serde_json::from_str(&run)?],
        &[(555, 9001, RUN_STARTED.to_owned())],
    );
    http.always("/compare/", 200, r#"{"status":"ahead"}"#);
    app.swap(GitHub::fake(http));
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 556).await?;
    update!(site {
        current_release_id: None::<u64>
    })
    .await?;
    support::loses_its_worker(&site, &releases[0]).await?;
    asks_for_the_live_release(&app, &user, &site, None).await?;
    let saved = site.releases().filter(Release::github_run_id.eq(555_u64));
    assert!(!saved.first_or_fail().await?.outdated);

    // The server says that nothing is live.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        status: SiteStatus::Waiting
    })
    .await?;
    let plan = app
        .get(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(plan["sha"], SHA, "{plan}");
    Ok(())
}

/// The run waits for the answer of the server, and so does Deploy now. The next try of its job knows its age.
#[laravel::test]
async fn deploy_now_does_not_offer_a_run_that_waits_for_the_live_release(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let started: Timestamp = RUN_STARTED.parse()?;
    for newer_is_live in [true, false] {
        let http = build_on_github(&app);
        http.always("/compare/", 200, r#"{"status":"ahead"}"#);
        let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, minutes) in releases.iter_mut().zip([-5, 5]) {
            update!(release {
                built_here: true,
                branch: Some("main"),
                created_at: started.plus(minutes.minutes()),
            })
            .await?;
        }
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
        update!(site {
            status: SiteStatus::Down,
            current_release_id: None::<u64>,
        })
        .await?;
        let run = || DeployWorkflowRun {
            started_at: Some(started),
            ..deploy_run(&site, Some(1))
        };
        app.job(run()).await.assert_released_after(30.seconds());
        let of_the_run = || site.releases().filter(Release::github_run_id.eq(555_u64));
        let waiting = of_the_run().first_or_fail().await?;
        assert!(!waiting.outdated, "nobody knows that yet");
        asks_for_the_live_release(&app, &user, &site, Some(&waiting)).await?;

        let mut now = Site::find_or_fail(site.id).await?;
        update!(now {
            current_release: &releases[usize::from(newer_is_live)]
        })
        .await?;
        app.job(run()).attempt(2).await.assert_succeeded();
        assert_eq!(of_the_run().first_or_fail().await?.outdated, newer_is_live);
        if newer_is_live {
            let url = format!("/sites/{}/deploy", site.public_id);
            let plan = app.get(&url).acting_as(&user).await.json();
            assert_ne!(plan["release_id"], waiting.id, "{plan}");
        }
        let deployed = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        assert_eq!(deployed.exists().await?, !newer_is_live);
    }
    Ok(())
}

/// Both releases are of one run, and the deploy of the second attempt failed its check but stayed live.
#[laravel::test]
async fn the_attempt_before_the_live_one_is_not_offered(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = build_on_github(&app);
    http.always("/compare/", 200, r#"{"status":"ahead"}"#);
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    for release in &mut releases {
        support::built_by_run(release, 555).await?;
    }
    support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
    let plan = app
        .get(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(plan["release_id"], releases[1].id, "{plan}");
    Ok(())
}

/// The live release is of the branch from before, so it says nothing about the age of a build of the new one.
#[laravel::test]
async fn a_live_release_of_another_branch_hides_no_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = build_on_github(&app);
    http.always("/compare/", 200, r#"{"status":"ahead"}"#);
    // The build of the branch worked the last time, or it did not.
    for status in [DeploymentStatus::Succeeded, DeploymentStatus::Failed] {
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        support::built_by_run(&mut releases[0], 553).await?;
        for (release, branch) in releases.iter_mut().zip(["main", "next"]) {
            update!(release {
                built_here: branch == "next",
                branch: Some(branch),
            })
            .await?;
        }
        support::deployed(&site, &releases[0], status).await?;
        support::deployed(&site, &releases[1], DeploymentStatus::Succeeded).await?;
        let plan = app
            .get(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&user)
            .await
            .json();
        assert_eq!(plan["release_id"], releases[0].id, "{status:?} {plan}");
    }
    Ok(())
}

/// Deploy now looks while the job of an old run still waits for its turn.
#[laravel::test]
async fn an_old_run_is_offered_at_no_moment(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = build_on_github(&app);
    http.always("/compare/", 200, r#"{"status":"ahead"}"#);
    let started: Timestamp = RUN_STARTED.parse()?;
    let job = |site: &Site| DeployWorkflowRun {
        started_at: Some(started),
        ..deploy_run(site, Some(1))
    };
    let offered = async |site: &Site| -> laravel::Result<bool> {
        let site = Site::find_or_fail(site.id).await?;
        Ok(deploy_target(&site).await?.and_then(|target| target.github_run_id) == Some(555))
    };
    let of_the_server = async || -> laravel::Result<(Site, Release)> {
        let (site, mut releases) = support::site_with_releases(&team, 1).await?;
        let mut release = releases.remove(0);
        update!(release {
            built_here: true,
            branch: Some("main"),
            created_at: started.plus(5.minutes()),
        })
        .await?;
        Ok((site, release))
    };

    // Something else holds the site up.
    let (mut site, live) = of_the_server().await?;
    support::deployed(&site, &live, DeploymentStatus::Succeeded).await?;
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    app.job(job(&site)).await.assert_released_after(30.seconds());
    assert!(!offered(&site).await?);
    let old = site.releases().filter(Release::github_run_id.eq(555u64));
    let old = old.first_or_fail().await?;

    // Somebody still has a window that offers it.
    update!(site {
        environment_pending_at: None::<Timestamp>
    })
    .await?;
    let confirm = async |chosen: bool| {
        app.post(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&user)
            .json(json!({
                "sha": SHA, "live_sha": live.sha, "live_id": live.id, "release_id": old.id, "branch": site.branch,
                "chosen": chosen,
            }))
            .await
    };
    let refused = confirm(false).await.json();
    assert_eq!(refused["errors"]["deploy"], json!([OLDER_BUILD]), "{refused}");
    assert_eq!(site.deployments().count().await?, 1);
    // Who picks it under Deployments wants it.
    confirm(true).await.assert_redirect();
    assert_eq!(site.deployments().count().await?, 2);

    // The newer code is still on its way. When it fails, the run has its turn.
    let (mut site, mut newer) = of_the_server().await?;
    let mut before = Release::factory().for_(Release::site, &site).create().await?;
    update!(before { branch: Some("next") }).await?;
    update!(site {
        current_release_id: Some(before.id)
    })
    .await?;
    let mut deployment = support::deployed(&site, &newer, DeploymentStatus::Queued).await?;
    app.job(job(&site)).await.assert_released_after(30.seconds());
    assert!(!offered(&site).await?);
    update!(newer {
        kept_position: None::<i32>
    })
    .await?;
    update!(deployment {
        status: DeploymentStatus::Failed
    })
    .await?;
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    app.job(job(&site)).attempt(2).await.assert_released_after(30.seconds());
    assert!(offered(&site).await?);
    Ok(())
}

/// The message about the run never came, so only GitHub's list has it.
#[laravel::test]
async fn a_run_that_only_github_knows_is_not_offered_when_it_is_old(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let started: Timestamp = RUN_STARTED.parse()?;
    let run = support::workflow_run_json(555, SHA, "main", "push", "success", 4242);
    let mut run: serde_json::Value = serde_json::from_str(&run)?;
    run["run_started_at"] = json!(RUN_STARTED);
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_runs(&http, &[run], &[(555, 9001, RUN_STARTED.to_owned())]);
    app.swap(GitHub::fake(Arc::clone(&http)));
    for (minutes, is_old) in [(5, true), (-5, false)] {
        let (site, mut releases) = support::site_with_releases(&team, 1).await?;
        // The server did not say that it keeps the live one.
        let live = &mut releases[0];
        update!(live {
            built_here: true,
            branch: Some("main"),
            kept_position: None::<i32>,
            created_at: started.plus(minutes.minutes()),
        })
        .await?;
        support::deployed(&site, live, DeploymentStatus::Succeeded).await?;
        let url = format!("/sites/{}/deploy", site.public_id);
        let plan = app.get(&url).acting_as(&user).await.json();
        assert_eq!(plan["artifact_id"] == 9001, !is_old, "{plan}");
        let error = plan["error"].as_str().unwrap_or_default();
        assert_eq!(error.contains("older than what is live"), is_old, "{plan}");
        // It was offered a moment before the live one came.
        let confirmed = app
            .post(&url)
            .acting_as(&user)
            .json(json!({
                "sha": SHA, "live_sha": live.sha, "live_id": live.id, "artifact_id": 9001, "branch": "main",
            }))
            .await;
        if is_old {
            let refused = confirmed.json();
            assert_eq!(refused["errors"]["deploy"], json!([OLDER_BUILD]));
        } else {
            confirmed.assert_redirect();
        }
        assert_eq!(site.deployments().count().await?, if is_old { 1 } else { 2 });
    }
    Ok(())
}

/// The site went from GitHub Actions to its server and back, and the server did not say yet that it keeps the live one.
#[laravel::test]
async fn a_build_from_before_the_live_one_of_the_server_is_not_offered(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let started: Timestamp = RUN_STARTED.parse()?;
    let run = support::workflow_run_json(555, SHA, "main", "push", "success", 4242);
    let mut run: serde_json::Value = serde_json::from_str(&run)?;
    run["run_started_at"] = json!(RUN_STARTED);
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    support::github_runs(&http, &[run], &[(555, 9001, RUN_STARTED.to_owned())]);
    app.swap(GitHub::fake(Arc::clone(&http)));
    // The live one is the newer or the older of the two.
    for is_old in [true, false] {
        let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
        let (old, live) = if is_old { (0, 1) } else { (1, 0) };
        support::built_by_run(&mut releases[old], 555).await?;
        for (n, release) in releases.iter_mut().enumerate() {
            let on_server = n == live;
            update!(release {
                sha: if on_server { "b".repeat(40) } else { SHA.to_owned() },
                built_here: on_server,
                branch: Some("main"),
                kept_position: None::<i32>,
                created_at: started.plus(i64::try_from(n)?.hours()),
            })
            .await?;
            support::deployed(&site, release, DeploymentStatus::Succeeded).await?;
        }
        update!(site {
            current_release_id: Some(releases[live].id)
        })
        .await?;
        let url = format!("/sites/{}/deploy", site.public_id);
        let plan = app.get(&url).acting_as(&user).await.json();
        assert_eq!(plan["release_id"] == releases[old].id, !is_old, "{plan}");
        let error = plan["error"].as_str().unwrap_or_default();
        assert_eq!(error.contains("older than what is live"), is_old, "{plan}");

        // Sokmo heard of the old run only after the server had built, and a person chose it in vain.
        let late = &mut releases[old];
        update!(late { outdated: true }).await?;
        support::deployed(&site, late, DeploymentStatus::Failed).await?;
        let plan = app.get(&url).acting_as(&user).await.json();
        let error = plan["error"].as_str().unwrap_or_default();
        assert!(error.contains("older than what is live"), "{plan}");
    }
    Ok(())
}

/// A person started the old run again, and its message never came. What went live after it ended is newer.
#[laravel::test]
async fn a_run_started_again_is_not_offered_after_a_newer_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let ended: Timestamp = RUN_STARTED.parse()?;
    for (updated_at, minutes, offered) in [
        (Some(RUN_STARTED), 5, false),
        // GitHub did not say when it ended, so the time of its artifact counts.
        (None, 5, false),
        (Some(RUN_STARTED), -5, true),
    ] {
        let run = support::workflow_run_json(555, SHA, "main", "push", "success", 4242);
        let mut run: serde_json::Value = serde_json::from_str(&run)?;
        run["run_attempt"] = json!(2);
        run["updated_at"] = json!(updated_at);
        let http = Arc::new(FakeHttpClient::new());
        support::github_branch(&http, "main", SHA);
        support::github_runs(&http, &[run], &[(555, 9001, RUN_STARTED.to_owned())]);
        app.swap(GitHub::fake(http));
        let (site, mut releases) = support::site_with_releases(&team, 1).await?;
        support::built_by_run(&mut releases[0], 556).await?;
        let mut live = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        update!(live {
            finished_at: Some(ended.plus(minutes.minutes()))
        })
        .await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Failed).await?;
        let url = format!("/sites/{}/deploy", site.public_id);
        let plan = app.get(url).acting_as(&user).await.json();
        assert_eq!(plan["artifact_id"] == 9001, offered, "{updated_at:?} {minutes}: {plan}");
    }
    Ok(())
}

/// The newer run goes live at this moment.
#[laravel::test]
async fn a_run_is_not_offered_while_a_newer_one_goes_live(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = build_on_github(&app);
    http.always("/compare/", 200, r#"{"status":"ahead"}"#);
    let (site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 556).await?;
    support::deployed(&site, &releases[0], DeploymentStatus::Running).await?;
    app.job(deploy_run(&site, Some(1)))
        .await
        .assert_released_after(30.seconds());
    let old = site.releases().filter(Release::github_run_id.eq(555u64));
    assert!(old.first_or_fail().await?.outdated);
    Ok(())
}

/// The owner changed the site while the job asked GitHub about the build.
#[laravel::test]
async fn a_run_for_a_site_that_changed_meanwhile_stays_out(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    for (what, reason) in [
        ("place", "The server of the site builds it now."),
        ("branch", "The site deploys another branch now."),
    ] {
        let (seen, releases) = support::site_with_releases(&team, 1).await?;
        let mut site = seen.clone();
        match what {
            "place" => {
                update!(site {
                    builds_on: BuildsOn::Server,
                    runtime: Runtime::Php,
                })
                .await?
            }
            _ => update!(site { branch: "production" }).await?,
        }
        let build = Build {
            run_id: 555,
            run_attempt: 1,
            started_at: None,
            received_at: None,
            found: None,
        };
        let begun = deploy_build(&seen, &releases[0], build).await;
        assert_eq!(begun.map(|_| ()).unwrap_err().to_string(), reason, "{what}");
        assert_eq!(seen.deployments().count().await?, 0, "{what}");
        if what == "branch" {
            // Its age was asked of the other branch, so nothing of it is saved.
            let artifact = serde_json::from_value(json!({
                "id": 9001, "name": "sokmo", "size_in_bytes": 1, "expired": false, "archive_download_url": "",
            }))?;
            let saved = release_of(&seen, SHA, "A change", 77, build, &artifact).await;
            assert_eq!(saved.map(|_| ()).unwrap_err().to_string(), reason);
            assert_eq!(seen.releases().count().await?, 1);
        }
    }
    queue.assert_not_pushed::<RunDeployment>();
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
    // Nobody is asked to deploy it meanwhile.
    let old = site.releases().filter(Release::github_run_id.eq(555u64));
    assert!(old.first_or_fail().await?.outdated);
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
        let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
        support::built_by_run(&mut releases[0], 556).await?;
        let release = &mut releases[0];
        update!(release { branch: Some(branch) }).await?;
        // It was not live before its first deploy.
        if status != DeploymentStatus::Succeeded {
            update!(site {
                current_release_id: None::<u64>
            })
            .await?;
        }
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
    assert_eq!(skipped[0].meta.as_ref().unwrap()["reason"], OLDER_BUILD);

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
