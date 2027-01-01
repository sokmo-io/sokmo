//! After an update that went back: a newer Sokmo saved a name that this one does not know.

use app::models::{BuildState, Deployment, DeploymentStatus, Site, SiteBuild, Team, Trigger};
use laravel::db;
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;

use crate::server_builds::{
    FIRST, SECOND, code, deliver, deploy_of, github, props, push, queued, server_that_builds, shop, team,
};

const TEXT: &str = "The new release needs more file handles than the server gives.";

/// A build that a person started, and that failed for a reason of a newer Sokmo.
async fn failed_for_a_new_reason(team: &Team) -> laravel::Result<(Site, SiteBuild, Deployment)> {
    let site = shop(team).await?;
    let mut build = queued(&site, FIRST).await?;
    let mut deployment = deploy_of(&build).await?;
    let now = Some(laravel::now().timestamp());
    update!(build {
        state: BuildState::Failed,
        finished_at: now
    })
    .await?;
    update!(deployment {
        trigger: Trigger::Manual,
        status: DeploymentStatus::Failed,
        finished_at: now,
    })
    .await?;
    let (id, problem) = (
        i64::try_from(build.id)?,
        json!({ "code": "file_handles", "text": TEXT }).to_string(),
    );
    db::query!("UPDATE site_builds SET problem = {problem}::jsonb WHERE id = {id}")
        .update()
        .await?;
    Ok((site, build, deployment))
}

async fn saved_reason(build: &SiteBuild) -> laravel::Result<String> {
    let id = i64::try_from(build.id)?;
    let (code,): (String,) = db::query!("SELECT problem ->> 'code' FROM site_builds WHERE id = {id}")
        .select_one_as()
        .await?
        .or_abort(500)?;
    Ok(code)
}

#[laravel::test]
async fn a_build_that_failed_for_an_unknown_reason_still_has_its_page(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let (_, build, deployment) = failed_for_a_new_reason(&team).await?;

    let props = props(&app, &user, &format!("/deployments/{}", deployment.public_id)).await;

    assert_eq!(props["build"]["state"], "failed");
    assert_eq!(props["build"]["problem"]["code"], "unknown");
    assert_eq!(props["build"]["problem"]["text"], TEXT);
    // Nobody here knows what helps, so a person may only try the same again.
    assert_eq!(props["build"]["offer"], json!({ "kind": "again" }));
    assert_eq!(saved_reason(&build).await?, "file_handles");
    Ok(())
}

#[laravel::test]
async fn a_push_after_an_unknown_reason_is_still_built(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let (site, build, _) = failed_for_a_new_reason(&team).await?;
    let at = laravel::now().timestamp().as_second() + 60;

    deliver(&app, "later", &push(&site, "main", SECOND, at))
        .await
        .assert_successful();
    app::actions::server_builds::move_along().await?;

    let newest = crate::server_builds::build_of(&site).await?;
    assert_ne!(newest.id, build.id);
    assert_eq!(crate::server_builds::sha_of(&newest).await?, SECOND);
    let (hub, http) = github(&app);
    code(&http);
    let remote = server_that_builds();
    app::actions::server_builds::advance(&remote, &hub, newest.id).await?;
    assert_eq!(SiteBuild::find_or_fail(newest.id).await?.state, BuildState::Running);
    assert_eq!(saved_reason(&build).await?, "file_handles");
    Ok(())
}
