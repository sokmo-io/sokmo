use app::actions::{recovery, server_builds};
use app::jobs::BuildSite;
use app::models::{BuildFailure, BuildState, FailedBuild, Site, SiteBuild};
use app::services::jobs::Next;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

use crate::server_builds::{FIRST, code, deploy_of, github, props, queued, server_that_builds, shop, team};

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
