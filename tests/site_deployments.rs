mod support;

use app::http::handlers::deployments;
use app::jobs::RunDeployment;
use app::models::{AuditLog, Deployment, DeploymentStatus, DeploymentStep, StepStatus, Trigger};
use std::sync::Arc;

use app::services::github::GitHub;
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_github::FakeHttpClient;

#[laravel::test]
async fn deploying_a_commit_queues_a_deployment_with_its_steps(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let sha = "e19c3f4ca9ece4cb3afa8627c1a8f8485117d67a";

    let response = app
        .post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .form([("sha", sha)])
        .await;

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .first_or_fail()
        .await?;
    response.assert_redirect_to_route(deployments::show, &deployment);

    deployment_is_queued(&deployment, &user.name, site.team_id);
    let release = deployment.release().first_or_fail().await?;
    assert_eq!(release.sha, sha);

    let steps = deployment
        .steps()
        .order_by(DeploymentStep::position)
        .pluck(DeploymentStep::key)
        .await?;
    assert_eq!(
        steps,
        [
            "download",
            "link_shared",
            "migrate",
            "switch",
            "restart",
            "schedule_interrupt",
            "health_check",
            "rollback",
        ]
    );
    assert!(
        DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.eq(deployment.id))
            .filter(DeploymentStep::status.ne(StepStatus::Pending))
            .count()
            .await?
            == 0
    );

    queue.assert_pushed_times::<RunDeployment>(1);
    queue.assert_pushed_where::<RunDeployment>(|job| job.deployment.id == deployment.id);
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": site.team_id, "actor_type": "user", "action": "deploy", "target": site.domain, "result": "queued" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn deploying_without_a_sha_redeploys_the_current_release(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .assert_redirect();

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .first_or_fail()
        .await?;
    assert_eq!(deployment.release_id, releases[1].id);
    assert_eq!(deployment.steps().count().await?, 8);
    queue.assert_pushed_times::<RunDeployment>(1);

    Ok(())
}

#[laravel::test]
async fn a_site_without_a_release_deploys_the_latest_build_of_its_branch(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, branch_artifacts(&site.branch));
    // The newest build's run checks out: a push to this repository that succeeded.
    http.respond(
        200,
        support::workflow_run_json(702, NEWEST, &site.branch, "push", "success", 4242),
    );
    app.swap(GitHub::fake(Arc::clone(&http)));

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .assert_redirect();

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .first_or_fail()
        .await?;
    let release = deployment.release().first_or_fail().await?;
    assert_eq!(release.sha, NEWEST);
    assert_eq!(release.github_run_id, Some(702));
    assert_eq!(release.github_artifact_id, Some(9102));
    assert_eq!(release.github_installation_id, Some(77));
    queue.assert_pushed_times::<RunDeployment>(1);

    Ok(())
}

#[laravel::test]
async fn builds_from_pull_requests_or_forks_are_skipped(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, branch_artifacts(&site.branch));
    // The newest build came from a pull request, the next one from a fork: neither may deploy, so the
    // oldest, a real push, is the one that ships.
    http.respond(
        200,
        support::workflow_run_json(702, NEWEST, &site.branch, "pull_request", "success", 4242),
    );
    http.respond(
        200,
        support::workflow_run_json(700, OLDEST, &site.branch, "push", "success", 999),
    );
    app.swap(GitHub::fake(Arc::clone(&http)));

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.public_id))
        .await
        .assert_redirect_back_with_errors(&["deploy"]);

    app.assert_database_empty("deployments").await;
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn a_branch_without_a_build_cannot_be_deployed_yet(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, branch_artifacts("some-other-branch"));
    app.swap(GitHub::fake(http));

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.public_id))
        .await
        .assert_redirect_back_with_errors(&["deploy"]);

    app.assert_database_empty("deployments").await;
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn a_first_deploy_needs_the_github_app(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.public_id))
        .await
        .assert_redirect_back_with_errors(&["deploy"]);

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.public_id))
        .form([("sha", "not-a-sha")])
        .await
        .assert_redirect_back_with_errors(&["sha"]);

    app.assert_database_empty("deployments").await;
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn a_second_deploy_waits_for_the_first(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .assert_redirect();
    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.public_id))
        .await
        .assert_redirect_back_with_errors(&["deploy"]);

    app.assert_database_count("deployments", 1).await;
    queue.assert_pushed_times::<RunDeployment>(1);

    Ok(())
}

#[laravel::test]
async fn rolling_back_switches_to_the_release_before_the_current_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 3).await?;

    app.post(format!("/sites/{}/rollback", site.public_id))
        .acting_as(&user)
        .await
        .assert_redirect();

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .first_or_fail()
        .await?;
    assert_eq!(deployment.release_id, releases[1].id);
    let steps = deployment
        .steps()
        .order_by(DeploymentStep::position)
        .pluck(DeploymentStep::key)
        .await?;
    assert_eq!(steps, ["switch", "restart", "schedule_interrupt", "health_check"]);
    queue.assert_pushed_where::<RunDeployment>(|job| job.deployment.id == deployment.id);
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("rollback"))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn a_rollback_target_must_be_a_kept_release_of_the_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let (_, other_releases) = support::site_with_releases(&team, 1).await?;

    for release_id in [other_releases[0].id, releases[0].id] {
        app.post(format!("/sites/{}/rollback", site.public_id))
            .acting_as(&user)
            .from(&format!("/sites/{}", site.public_id))
            .form([("release_id", release_id.to_string())])
            .await
            .assert_redirect_back_with_errors(&["release_id"]);
    }

    app.assert_database_empty("deployments").await;
    queue.assert_nothing_pushed();

    Ok(())
}

const NEWEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OLDEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// GitHub's list of the repository's artifacts: an older and a newer build of `branch`, an
/// expired one, and a test report that is not a build.
fn branch_artifacts(branch: &str) -> String {
    let built = |id: u64, sha: &str, expired: bool| {
        json!({
            "id": id,
            "name": format!("sokmo-{sha}"),
            "size_in_bytes": 18_400_000,
            "expired": expired,
            "archive_download_url": format!("https://api.github.com/repos/acme/app/actions/artifacts/{id}/zip"),
            "workflow_run": { "id": id - 8400, "head_branch": branch, "head_sha": sha },
        })
    };
    json!({
        "total_count": 4,
        "artifacts": [
            built(9103, "cccccccccccccccccccccccccccccccccccccccc", true),
            built(9102, NEWEST, false),
            { "id": 9101, "name": "coverage", "size_in_bytes": 10, "expired": false,
              "archive_download_url": "https://api.github.com/repos/acme/app/actions/artifacts/9101/zip" },
            built(9100, OLDEST, false),
        ],
    })
    .to_string()
}

fn deployment_is_queued(deployment: &Deployment, actor: &str, team_id: u64) {
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    assert_eq!(deployment.trigger, Trigger::Manual);
    assert_eq!(deployment.actor, actor);
    assert_eq!(deployment.team_id, team_id);
    assert!(deployment.started_at.is_none());
}
