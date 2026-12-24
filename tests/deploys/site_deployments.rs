use crate::support;

use app::http::handlers::deployments;
use app::jobs::RunDeployment;
use app::models::{AuditLog, Deployment, DeploymentStatus, DeploymentStep, Release, Site, StepStatus, Trigger};
use std::sync::Arc;

use app::services::github::GitHub;
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_github::FakeHttpClient;

#[laravel::test]
async fn deploying_a_commit_queues_a_deployment_with_its_steps(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    support::built_by_run(&mut releases[0], 901).await?;
    let plan = app
        .get(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(plan["sha"], releases[0].sha);
    assert_eq!(plan["message"], releases[0].message);
    assert_eq!(plan["redeploy"], false);
    assert_eq!(plan["branch"], site.branch);
    assert_eq!(plan["name"], site.name);
    assert_eq!(plan["site"], site.domain);
    assert!(plan["server"].is_string());
    queue.assert_nothing_pushed();
    let sha = plan["sha"].as_str().unwrap();

    let response = app
        .post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .form([("sha", sha), ("live_sha", releases[1].sha.as_str())])
        .await;

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::status.eq(DeploymentStatus::Queued))
        .first_or_fail()
        .await?;
    response.assert_redirect_to_route(deployments::show, &deployment);

    deployment_is_queued(&deployment, &user.name, site.team_id);
    let release = deployment.release().first_or_fail().await?;
    assert_eq!(release.sha, sha);
    let entry = AuditLog::first_where(AuditLog::action.eq("deploy")).await?.unwrap();
    assert_eq!(entry.meta.unwrap()["sha"], sha);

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
    queue.assert_pushed_where::<RunDeployment>(|job| job.queue() == "high" && job.deployment.id == deployment.id);
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": site.team_id, "actor_type": "user", "action": "deploy", "target": site.domain, "result": "queued" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn redeploy_is_identified_and_a_missing_sha_cannot_queue_work(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let url = format!("/sites/{}/deploy", site.public_id);
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!(plan["redeploy"], true);
    assert_eq!(plan["sha"], releases[1].sha);
    app.post(&url)
        .acting_as(&user)
        .from("/sites")
        .await
        .assert_redirect_back_with_errors(&["sha"]);
    app.post(&url)
        .acting_as(&user)
        .from("/sites")
        .form([("sha", &releases[1].sha), ("live_sha", &releases[0].sha)])
        .await
        .assert_redirect_back_with_errors(&["deploy"]);
    queue.assert_nothing_pushed();
    app.post(&url)
        .acting_as(&user)
        .form([("sha", &releases[1].sha), ("live_sha", &releases[1].sha)])
        .await
        .assert_redirect();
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
        .form([("sha", NEWEST)])
        .await
        .assert_redirect();

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::status.eq(DeploymentStatus::Queued))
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
    // The newest build came from a pull request, and the oldest one from a fork. Neither may be deployed,
    // also not when somebody asks for its commit.
    for sha in [NEWEST, OLDEST] {
        let http = Arc::new(FakeHttpClient::new());
        http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
        http.respond(200, branch_artifacts(&site.branch));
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
            .form([("sha", sha)])
            .from(&format!("/sites/{}", site.public_id))
            .await
            .assert_redirect_back_with_errors(&["deploy"]);
    }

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
        .form([("sha", NEWEST)])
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
        .form([("sha", NEWEST)])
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
    let (site, releases) = support::site_with_releases(&team, 1).await?;

    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .form([("sha", &releases[0].sha), ("live_sha", &releases[0].sha)])
        .await
        .assert_redirect();
    app.post(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .form([("sha", &releases[0].sha), ("live_sha", &releases[0].sha)])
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
    succeeded(&site, &releases[1]).await?;

    app.post(format!("/sites/{}/rollback", site.public_id))
        .acting_as(&user)
        .form([
            ("release_id", releases[1].id.to_string()),
            ("sha", releases[1].sha.clone()),
            ("live_id", releases[2].id.to_string()),
        ])
        .await
        .assert_redirect();

    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::status.eq(DeploymentStatus::Queued))
        .first_or_fail()
        .await?;
    assert_eq!(deployment.release_id, releases[1].id);
    let steps = deployment
        .steps()
        .order_by(DeploymentStep::position)
        .pluck(DeploymentStep::key)
        .await?;
    assert_eq!(steps, ["switch", "restart", "schedule_interrupt", "health_check"]);
    queue.assert_pushed_times::<RunDeployment>(1);
    queue.assert_pushed_where::<RunDeployment>(|job| job.queue() == "high" && job.deployment.id == deployment.id);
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
            .form([
                ("release_id", release_id.to_string()),
                ("live_id", releases[0].id.to_string()),
                ("sha", releases[0].sha.clone()),
            ])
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

async fn succeeded(site: &app::models::Site, release: &Release) -> laravel::Result<()> {
    laravel::model::create!(Deployment {
        team_id: site.team_id,
        site,
        release,
        trigger: Trigger::Manual,
        actor: "Test",
        status: DeploymentStatus::Succeeded
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn rollback_skips_failures_and_rejects_a_stale_preview(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 3).await?;
    let url = format!("/sites/{}", site.public_id);
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("rollback_target", serde_json::Value::Null);
    succeeded(&site, &releases[0]).await?;
    laravel::model::create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release: &releases[1],
        trigger: Trigger::Manual,
        actor: "Test",
        status: DeploymentStatus::RolledBack
    })
    .await?;
    laravel::model::update!(Release::query().filter(Release::id.eq(releases[0].id)) { built_with: "Go 1.26.9" })
        .await?;
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("rollback_target.sha", &releases[0].sha)
        .equals("rollback_target.built_with", "Go 1.26.9");
    succeeded(&site, &releases[1]).await?;
    app.post(format!("{url}/rollback"))
        .acting_as(&user)
        .from(&url)
        .form([
            ("release_id", releases[0].id.to_string()),
            ("sha", releases[0].sha.clone()),
            ("live_id", releases[2].id.to_string()),
        ])
        .await
        .assert_redirect_back_with_errors(&["release_id"]);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn preview_skips_failed_attempts_and_warns_on_an_explicit_retry(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 3).await?;
    for (i, release) in releases.iter_mut().enumerate() {
        support::built_by_run(release, 901 + i as u64).await?;
    }
    for (release, status) in [
        (&releases[0], DeploymentStatus::Succeeded),
        (&releases[2], DeploymentStatus::RolledBack),
    ] {
        laravel::model::create!(Deployment {
            team_id: team.id,
            site_id: site.id,
            release_id: release.id,
            status,
            trigger: Trigger::Manual,
            actor: "owner"
        })
        .await?;
    }
    let url = format!("/sites/{}/deploy", site.public_id);
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!(plan["sha"], releases[1].sha);
    assert!(plan["rolled_back_at"].is_null());
    let retry = app
        .get(format!("{url}?sha={}", releases[2].sha))
        .acting_as(&user)
        .await
        .json();
    assert!(retry["rolled_back_at"].is_string());
    laravel::model::create!(Deployment {
        team_id: team.id,
        site_id: site.id,
        release_id: releases[1].id,
        status: DeploymentStatus::Failed,
        trigger: Trigger::Manual,
        actor: "owner"
    })
    .await?;
    assert_eq!(app.get(&url).acting_as(&user).await.json()["sha"], releases[0].sha);
    Ok(())
}

#[laravel::test]
async fn preview_recovers_the_commit_message_for_a_workflow_title(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, mut releases) = support::site_with_releases(&team, 1).await?;
    let mut release = releases.pop().unwrap();
    support::built_by_run(&mut release, 702).await?;
    laravel::model::update!(release {
        message: "Deploy #7 on main"
    })
    .await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    let mut run: serde_json::Value = serde_json::from_str(&support::workflow_run_json(
        702,
        &release.sha,
        &site.branch,
        "push",
        "success",
        4242,
    ))
    .unwrap();
    run["head_commit"] = json!({"message":"Fix the sign-in form"});
    http.respond(200, run.to_string());
    app.swap(GitHub::fake(http));
    let preview = app
        .get(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(preview["message"], "Fix the sign-in form");
    Ok(())
}

#[laravel::test]
async fn github_fallback_does_not_suggest_a_failed_sha_again(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    laravel::model::update!(site {
        setup_status: app::models::SetupStatus::Ok
    })
    .await?;
    support::github_app(&team).await?;
    let failed = laravel::model::create!(Release {
        site: &site,
        sha: NEWEST,
        message: "Unhealthy build",
        path: format!("releases/{NEWEST}"),
        github_run_id: Some(702u64)
    })
    .await?;
    laravel::model::create!(Deployment {
        team_id: team.id,
        site: &site,
        release: &failed,
        trigger: Trigger::Manual,
        actor: "Test",
        status: DeploymentStatus::Failed
    })
    .await?;
    let http = Arc::new(FakeHttpClient::new());
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, branch_artifacts(&site.branch));
    http.respond(
        200,
        support::workflow_run_json(700, OLDEST, &site.branch, "push", "success", 4242),
    );
    app.swap(GitHub::fake(http));
    let preview = app
        .get(format!("/sites/{}/deploy", site.public_id))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(preview["sha"], OLDEST);
    Ok(())
}

#[laravel::test]
async fn the_newest_build_is_offered_again_when_none_is_live(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    laravel::model::update!(site {
        setup_status: app::models::SetupStatus::Ok
    })
    .await?;
    let url = format!("/sites/{}/deploy", site.public_id);
    let no_new_build = || {
        let http = Arc::new(FakeHttpClient::new());
        http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
        http.respond(200, r#"{"total_count":0,"artifacts":[]}"#);
        GitHub::fake(http)
    };
    app.swap(no_new_build());
    let nothing = app.get(&url).acting_as(&user).await.json();
    assert_eq!(nothing["error"], format!("No successful build of {} yet.", site.branch));

    let release = laravel::model::create!(Release {
        site: &site,
        sha: NEWEST,
        message: "Resize the pictures",
        path: format!("releases/{NEWEST}"),
        github_run_id: Some(702u64)
    })
    .await?;
    let failed = laravel::model::create!(Deployment {
        team_id: team.id,
        site: &site,
        release: &release,
        trigger: Trigger::Push,
        actor: "GitHub",
        status: DeploymentStatus::Failed
    })
    .await?;
    laravel::model::create!(DeploymentStep {
        deployment_id: failed.id,
        position: 2i16,
        key: "link_shared",
        label: "Link .env and storage",
        command: "ln -s",
        status: StepStatus::Failed
    })
    .await?;
    app.swap(no_new_build());
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!(plan["sha"], NEWEST);
    assert_eq!(plan["release_id"], release.id);
    assert!(plan["failed_at"].is_string());
    assert_eq!(plan["failed_step"]["key"], "link_shared");

    // The page of the site has only the short commit, so it names the release.
    let again = app.get(format!("{url}?release_id={}", release.id)).acting_as(&user);
    assert_eq!(again.await.json()["sha"], NEWEST);
    let (other, _) = support::site_with_releases(&team, 0).await?;
    let foreign = format!("/sites/{}/deploy?release_id={}", other.public_id, release.id);
    laravel::model::update!(Site::query().filter(Site::id.eq(other.id)) {
        setup_status: app::models::SetupStatus::Ok
    })
    .await?;
    app.get(foreign).acting_as(&user).await.assert_not_found();

    app.post(&url)
        .acting_as(&user)
        .form([("sha", NEWEST), ("release_id", &release.id.to_string())])
        .await
        .assert_redirect();
    queue.assert_pushed_times::<RunDeployment>(1);
    Ok(())
}

#[laravel::test]
async fn concurrent_deploys_queue_only_one_run(app: Application) -> laravel::Result<()> {
    use app::actions::deployments::{Actor, SiteBusy, deploy};
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let start = || deploy(&site, &releases[0], Trigger::Push, Actor::GitHub);
    let (first, second) = tokio::join!(start(), start());
    let (queued, conflict) = match (first, second) {
        (Ok(run), Err(error)) | (Err(error), Ok(run)) => (run, error),
        results => panic!("expected one queued run and one conflict: {results:?}"),
    };
    assert!(conflict.is::<SiteBusy>(), "{conflict}");
    app.assert_database_count("deployments", 1).await;
    assert_eq!(
        Deployment::find_or_fail(queued.id).await?.status,
        DeploymentStatus::Queued
    );
    queue.assert_pushed_times::<RunDeployment>(1);
    queue.assert_pushed_where::<RunDeployment>(|job| job.queue() == "high" && job.deployment.id == queued.id);
    Ok(())
}

#[laravel::test]
async fn same_commit_previews_pin_both_the_chosen_and_live_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    let first = &releases[0];
    let mut rebuilt = support::rebuild(&site, first, 42).await?;
    succeeded(&site, first).await?;
    let url = format!("/sites/{}/deploy", site.public_id);
    let preview = format!("{url}?sha={}&release_id={}", first.sha, first.id);
    assert_eq!(app.get(&preview).acting_as(&owner).await.json()["repeated"], false);
    laravel::model::update!(rebuilt { kept_position: 1i32 }).await?;
    laravel::model::update!(site {
        current_release: &rebuilt
    })
    .await?;
    let plan = app.get(&preview).acting_as(&owner).await.json();
    assert_eq!(plan["release_id"], first.id);
    assert_eq!(plan["live_id"], rebuilt.id);
    assert_eq!(plan["redeploy"], false);
    assert_eq!(plan["repeated"], true);
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("rollback_target.release_id", first.id)
        .equals("site.release_id", rebuilt.id)
        .has_count("site.repeated_releases", 2);
    let post = |live_id: u64| {
        app.post(&url).acting_as(&owner).from("/sites").form([
            ("release_id", first.id.to_string()),
            ("sha", first.sha.clone()),
            ("live_id", live_id.to_string()),
            ("live_sha", first.sha.clone()),
        ])
    };
    post(first.id).await.assert_redirect_back_with_errors(&["deploy"]);
    queue.assert_nothing_pushed();
    post(rebuilt.id).await.assert_redirect();
    queue.assert_pushed_where::<RunDeployment>(|job| job.deployment.release_id == first.id);
    Ok(())
}

#[laravel::test]
async fn a_site_that_is_not_set_up_offers_no_deploy_and_says_why(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let mut site = app::models::Site::factory().recycle(&team).create().await?;
    let release = Release::factory().recycle(&site).create().await?;
    for (status, words) in [
        (app::models::SetupStatus::Pending, "still being set up"),
        (app::models::SetupStatus::Running, "still being set up"),
        (app::models::SetupStatus::Failed, "setup of this site failed"),
    ] {
        laravel::model::update!(site { setup_status: status }).await?;
        let plan = app
            .get(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&owner)
            .await;
        plan.assert_ok();
        assert!(plan.json()["error"].as_str().unwrap().contains(words));
        // A page opened earlier, an agent or a script can still ask.
        app.post(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&owner)
            .form([("sha", &release.sha)])
            .from(&format!("/sites/{}", site.public_id))
            .await
            .assert_redirect_back_with_errors(&["deploy"]);
        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("site.setup_status", json!(status))
            .has("site.server_status");
    }
    app.assert_database_empty("deployments").await;
    queue.assert_nothing_pushed();
    Ok(())
}
