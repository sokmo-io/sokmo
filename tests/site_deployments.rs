mod support;

use app::http::handlers::deployments;
use app::jobs::RunDeployment;
use app::models::{AuditLog, Deployment, DeploymentStatus, DeploymentStep, StepStatus, Trigger};
use laravel::queue;
use laravel::testing::prelude::*;

#[laravel::test]
async fn deploying_a_commit_queues_a_deployment_with_its_steps(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let sha = "e19c3f4ca9ece4cb3afa8627c1a8f8485117d67a";

    let response = app
        .post(format!("/sites/{}/deploy", site.id))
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

    app.post(format!("/sites/{}/deploy", site.id))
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
async fn a_site_without_a_release_needs_a_sha(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;

    app.post(format!("/sites/{}/deploy", site.id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.id))
        .await
        .assert_redirect_back_with_errors(&["sha"]);

    app.post(format!("/sites/{}/deploy", site.id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.id))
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

    app.post(format!("/sites/{}/deploy", site.id))
        .acting_as(&user)
        .await
        .assert_redirect();
    app.post(format!("/sites/{}/deploy", site.id))
        .acting_as(&user)
        .from(&format!("/sites/{}", site.id))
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

    app.post(format!("/sites/{}/rollback", site.id))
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
        app.post(format!("/sites/{}/rollback", site.id))
            .acting_as(&user)
            .from(&format!("/sites/{}", site.id))
            .form([("release_id", release_id.to_string())])
            .await
            .assert_redirect_back_with_errors(&["release_id"]);
    }

    app.assert_database_empty("deployments").await;
    queue.assert_nothing_pushed();

    Ok(())
}

fn deployment_is_queued(deployment: &Deployment, actor: &str, team_id: u64) {
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    assert_eq!(deployment.trigger, Trigger::Manual);
    assert_eq!(deployment.actor, actor);
    assert_eq!(deployment.team_id, team_id);
    assert!(deployment.started_at.is_none());
}
