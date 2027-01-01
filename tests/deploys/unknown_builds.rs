use app::actions::{recovery, server_builds};
use app::jobs::{BuildSite, RunDeployment};
use app::models::{BuildFailure, BuildState, Deployment, DeploymentStatus, FailedBuild, Release, Site, SiteBuild};
use app::services::jobs::Next;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

use crate::server_builds::{
    FIRST, answer, build_of, code, deliver, deploy_of, github, now, props, push, queued, server_that_builds, sha_of,
    shop, team,
};
use crate::support;

#[test]
fn a_new_build_state_is_unknown() {
    let state: BuildState = serde_json::from_value(json!("dreaming")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[test]
fn a_new_reason_still_means_the_build_failed() {
    let reason: BuildFailure = serde_json::from_value(json!("no_runner")).unwrap();
    assert_eq!(json!(reason), "failed");
}

#[laravel::test]
async fn an_unfamiliar_build_holds_the_server_for_two_hours(app: Application) -> laravel::Result<()> {
    let (user, team) = team().await?;
    let first = shop(&team).await?;
    let mut second = shop(&team).await?;
    update!(second {
        server_id: first.server_id
    })
    .await?;
    let older = {
        let _queue = queue::fake();
        queued(&first, FIRST).await?
    };
    let id = older.id.cast_signed();
    let deploy = deploy_of(&older).await?;
    db::query!("UPDATE site_builds SET state = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    let page = props(&app, &user, &format!("/deployments/{}", deploy.public_id)).await;
    assert_eq!(page["build"]["state"], "unknown");
    assert_eq!(page["build"]["can_stop"], false);
    let settings = props(&app, &user, &format!("/sites/{}/build", first.public_id)).await;
    assert_eq!(settings["build"]["last"][0]["state"], "unknown");
    assert!(SiteBuild::open().find_or_fail(older.id).await?.is_open());

    let job = laravel::str::uuid7();
    db::query!("UPDATE site_builds SET job_id = {job}, sent_at = created_at WHERE id = {id}")
        .update()
        .await?;
    let remote = server_that_builds();
    let (hub, http) = github(&app);
    assert!(server_builds::stop(&remote, &user, &deploy).await?.is_err());
    server_builds::advance(&remote, &hub, older.id).await?;
    assert!(remote.runner.keys().is_empty());
    app.travel(48.hours());
    let queue = queue::fake();
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
    let now = laravel::now().timestamp();
    update!(SiteBuild::query().filter(SiteBuild::id.eq(older.id)) { sent_at: Some(now) }).await?;
    let next = queued(&second, FIRST).await?;
    let other = queued(&shop(&team).await?, FIRST).await?;
    app.travel((BuildSite::TIMEOUT_MINUTES + 2).minutes());
    let before = queue.pushed::<BuildSite>().len();
    server_builds::move_along().await?;
    let sent = queue.pushed::<BuildSite>();
    assert_eq!(
        sent[before..].iter().map(|job| job.build_id).collect::<Vec<_>>(),
        [next.id, other.id]
    );
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Later);
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, other.id).await?, Next::Ask);

    app.assert_database_has("site_builds", json!({"id":id,"state":"dreaming","finished_at":null}))
        .await;
    app.travel(2.hours());
    assert!(SiteBuild::find_or_fail(older.id).await?.is_open());
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Ask);
    db::query!("UPDATE site_builds SET finished_at = now() WHERE id = {id}")
        .update()
        .await?;
    assert!(SiteBuild::open().find(older.id).await?.is_none());
    assert!(!SiteBuild::find_or_fail(older.id).await?.is_open());
    app.assert_database_has("site_builds", json!({"id":id,"state":"dreaming"}))
        .await;
    Ok(())
}

#[laravel::test]
async fn both_failed_builds_are_shown_and_the_new_reason_stays(app: Application) -> laravel::Result<()> {
    let (user, team) = team().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let other = Site::factory().recycle(&team).create().await?;
    for (site, reason) in [(&site, BuildFailure::Failed), (&other, BuildFailure::TimedOut)] {
        create!(FailedBuild {
            site,
            github_run_id: site.id,
            github_run_attempt: 1_u64,
            repository: site.repository.to_lowercase(),
            branch: &site.branch,
            sha: FIRST,
            message: "A change",
            reason,
            failed_at: laravel::now().timestamp(),
        })
        .await?;
    }
    let id = site.id.cast_signed();
    db::query!("UPDATE failed_builds SET reason = 'no_runner' WHERE site_id = {id}")
        .update()
        .await?;
    let shown = props(&app, &user, &format!("/sites/{}", site.public_id)).await;
    assert_eq!(shown["failed_build"]["reason"], "failed");
    let list = props(&app, &user, "/deployments").await;
    let builds = list["failed_builds"].as_array().unwrap();
    assert_eq!(builds.len(), 2);
    for (site, reason) in [(&site, "failed"), (&other, "timed_out")] {
        assert!(
            builds
                .iter()
                .any(|row| row["site"]["id"] == json!(site.public_id) && row["reason"] == reason)
        );
    }
    app.assert_database_has("failed_builds", json!({"site_id":id,"reason":"no_runner"}))
        .await;
    Ok(())
}

async fn unknown_place(site: &Site) -> laravel::Result<()> {
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET builds_on = 'cloud' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn changing_the_branch_stops_the_waiting_push_even_when_the_place_is_unknown(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let build = queued(&site, FIRST).await?;
    unknown_place(&site).await?;

    app.put(format!("/sites/{}/branch", site.public_id))
        .acting_as(&user)
        .json(json!({"branch": "production"}))
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.branch, "production");
    assert_eq!(SiteBuild::find_or_fail(build.id).await?.state, BuildState::Stopped);
    assert!(deploy_of(&build).await?.build_stopped);
    Ok(())
}

#[laravel::test]
async fn a_new_push_waits_until_the_server_can_build_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    unknown_place(&site).await?;
    let body = push(&site, &site.branch, FIRST, 100);
    deliver(&app, "p-1", &body).await.assert_status(202);
    server_builds::move_along().await?;
    queue.assert_not_pushed::<BuildSite>();
    assert_eq!(Site::find_or_fail(site.id).await?.next_push.unwrap().sha, FIRST);

    let (_, http) = github(&app);
    http.always("", 500, "");
    let saved = crate::build_settings::save(&app, &user, &site, json!({"builds_on":"server"})).await;
    saved.assert_redirect();
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .with_cookies_from(&saved)
        .await
        .assert_inertia()
        .flash("success", "The server builds the waiting push now.");
    server_builds::move_along().await?;
    queue.assert_pushed_times::<BuildSite>(1);
    assert_eq!(sha_of(&build_of(&site).await?).await?, FIRST);
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    Ok(())
}

#[laravel::test]
async fn a_sent_build_saves_its_release_and_deploys_even_when_the_place_is_unknown(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let build = queued(&site, FIRST).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    unknown_place(&site).await?;

    let digest = "ab".repeat(32);
    let done = answer(
        "succeeded",
        "packing_release",
        json!({
            "build": {"peak_mib": 340, "release": {"sha256": digest, "bytes": 5000000}}
        }),
    );
    now(&remote.runner, [("build.status", done)]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    let saved = SiteBuild::find_or_fail(build.id).await?;
    assert_eq!((saved.state, saved.peak_mib), (BuildState::Built, Some(340)));
    let deployment = deploy_of(&saved).await?;
    let release = Release::find_or_fail(deployment.release_id).await?;
    assert_eq!(release.artifact_digest, Some(digest));
    assert_eq!(release.artifact_size_bytes, Some(5_000_000));
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    queue.assert_pushed_where::<RunDeployment>(|job| job.deployment.id == deployment.id);
    Ok(())
}

#[laravel::test]
async fn a_queued_deployment_runs_even_when_the_build_place_is_unknown(app: Application) -> laravel::Result<()> {
    let (site, releases, deployment, _) = support::queued_deploy(&app).await?;
    unknown_place(&site).await?;
    let runner = support::FakeRemote::new().install(&app);
    support::switch_from(&runner, &releases[0].sha);
    let _queue = queue::fake();
    let id = deployment.id;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Succeeded);
    assert_eq!(
        Site::find_or_fail(site.id).await?.current_release_id,
        Some(releases[1].id)
    );
    Ok(())
}

#[laravel::test]
async fn a_queued_workflow_run_deploys_when_the_build_place_becomes_unknown(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = team().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let job = crate::deploy_once::deploy_run(&site, Some(1));
    unknown_place(&site).await?;
    crate::deploy_once::build_on_github(&app);
    app.job(job).await.assert_succeeded();
    queue.assert_pushed_where::<RunDeployment>(|job| job.deployment.site_id == site.id);
    Ok(())
}
