use app::actions::{builds, server_builds};
use app::jobs::{BuildSite, DeployWorkflowRun, RunDeployment};
use app::models::{BuildState, BuildsOn, GitHubDelivery, NextPush, PendingBuild, Site, SiteBuild};
use app::services::jobs::Next;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};
use sokmo_engine::FakeResponse;

use crate::server_builds::{
    FIRST, SECOND, answer, code, deploy_of, github, now, queued, server_that_builds, shop, team,
};

async fn neighbours() -> laravel::Result<(Site, Site)> {
    let (_, team) = team().await?;
    let future = shop(&team).await?;
    let mut known = shop(&team).await?;
    update!(known {
        server_id: future.server_id,
        repository: &future.repository,
        branch: &future.branch,
    })
    .await?;
    Ok((future, known))
}

async fn newer(site: &Site) -> laravel::Result<()> {
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn waiting_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    let first = queued(&future, FIRST).await?;
    let next = queued(&known, FIRST).await?;
    let commit = NextPush {
        sha: SECOND.into(),
        message: "Another change".into(),
        unsure_since: None,
    };
    update!(Site::query().filter(Site::id.eq(future.id)) { next_push: Some(db::Json(commit.clone())) }).await?;
    newer(&future).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    app.travel((BuildSite::TIMEOUT_MINUTES + 2).minutes());
    let sent = || {
        queue
            .pushed::<BuildSite>()
            .iter()
            .filter(|job| job.build_id == first.id)
            .count()
    };
    let before = sent();
    server_builds::move_along().await?;
    assert_eq!(sent(), before);
    server_builds::begin(future.id).await?;
    assert!(server_builds::drop_waiting(future.id).await?.is_none());
    server_builds::advance(&remote, &hub, first.id).await?;
    assert!(remote.runner.keys().is_empty());
    assert_eq!(SiteBuild::find_or_fail(first.id).await?.state, BuildState::Waiting);
    assert!(
        Site::query()
            .filter(Site::id.eq(future.id) & Site::next_push.is_not_null())
            .exists()
            .await?
    );
    assert!(server_builds::waits_for(&next).await?.is_none());
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Ask);
    let push = server_builds::Push {
        team_id: known.team_id,
        repository_id: 1296269,
        repository: known.repository.to_lowercase(),
        branch: known.branch.clone(),
        commit,
        pushed_at: laravel::now().timestamp().as_second(),
    };
    assert_eq!(
        server_builds::taken(&server_builds::take_push(&push).await?),
        [known.id]
    );
    Ok(())
}

#[laravel::test]
async fn sent_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    let first = queued(&future, FIRST).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    code(&http);
    server_builds::advance(&remote, &hub, first.id).await?;
    let before = deploy_of(&first).await?;
    let next = queued(&known, SECOND).await?;
    newer(&future).await?;
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Later);
    assert_eq!(server_builds::waits_for(&next).await?.unwrap().id, first.id);
    now(
        &remote.runner,
        [("build.status", answer("failed", "preparing_app", json!({})))],
    );
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Over);
    assert!(server_builds::waits_for(&next).await?.is_none());
    let after = deploy_of(&first).await?;
    assert_eq!((after.status, after.finished_at), (before.status, before.finished_at));
    queue.assert_not_pushed::<RunDeployment>();
    Ok(())
}

#[laravel::test]
async fn a_sent_build_without_an_answer_gives_its_place_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (future, known) = neighbours().await?;
    let first = queued(&future, FIRST).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    code(&http);
    server_builds::advance(&remote, &hub, first.id).await?;
    let next = queued(&known, SECOND).await?;
    newer(&future).await?;
    now(&remote.runner, [("build.status", FakeResponse::exit(255))]);
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Later);
    app.travel(119.minutes());
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Later);
    assert!(server_builds::waits_for(&next).await?.is_some());
    app.travel(2.minutes());
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Over);
    assert!(server_builds::waits_for(&next).await?.is_none());
    assert!(deploy_of(&first).await?.finished_at.is_none());
    Ok(())
}

/// The first site keeps the build waiting. Its neighbour never was to have it.
#[laravel::test]
async fn a_site_that_uses_github_later_gets_no_older_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    update!(Site::query().filter(Site::id.eq(future.id)) { builds_on: BuildsOn::Github }).await?;
    // GitHub's name is in small letters here, and the one of a site as somebody typed it.
    update!(Site::query().filter(Site::id.is_in([future.id, known.id])) { repository: "Acme/Inventory" }).await?;
    newer(&future).await?;
    create!(GitHubDelivery {
        delivery_id: "d-2",
        event: "workflow_run",
        pending_build: Some(PendingBuild {
            team_id: future.team_id,
            installation_id: 77,
            repository: "acme/inventory".into(),
            branch: future.branch.clone(),
            sha: FIRST.into(),
            run_id: 556,
            run_attempt: 1,
            started_at: None,
            message: String::new(),
        }),
    })
    .await?;
    app.travel(2.minutes());
    builds::finish_pending().await?;
    update!(Site::query().filter(Site::id.eq(known.id)) { builds_on: BuildsOn::Github }).await?;
    builds::finish_pending().await?;
    queue.assert_not_pushed::<DeployWorkflowRun>();
    Ok(())
}

#[laravel::test]
async fn pending_build(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (future, known) = neighbours().await?;
    update!(Site::query().filter(Site::id.is_in([future.id, known.id])) { builds_on: BuildsOn::Github }).await?;
    newer(&future).await?;
    let delivery = create!(GitHubDelivery {
        delivery_id: "d-1",
        event: "workflow_run",
        pending_build: Some(PendingBuild {
            team_id: future.team_id,
            installation_id: 77,
            repository: future.repository.to_lowercase(),
            branch: future.branch.clone(),
            sha: FIRST.into(),
            run_id: 555,
            run_attempt: 1,
            started_at: None,
            message: String::new(),
        }),
    })
    .await?;
    app.travel(2.minutes());
    builds::finish_pending().await?;
    builds::finish_pending().await?;
    queue.assert_pushed_times::<DeployWorkflowRun>(1);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == known.id);
    assert_eq!(
        GitHubDelivery::find_or_fail(delivery.id).await?.pending_build,
        delivery.pending_build
    );
    let id = future.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'php' WHERE id = {id}")
        .update()
        .await?;
    builds::finish_pending().await?;
    queue.assert_pushed_times::<DeployWorkflowRun>(2);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == future.id);
    assert!(GitHubDelivery::find_or_fail(delivery.id).await?.pending_build.is_none());
    Ok(())
}
