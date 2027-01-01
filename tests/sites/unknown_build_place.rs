use crate::support::{FakeRemote, deployed, owner};
use app::actions::{builds, server_builds};
use app::jobs::{BuildSite, DeployWorkflowRun};
use app::models::{BuildsOn, DeploymentStatus, GitHubDelivery, PendingBuild, Release, Runtime, Site, SiteBuild};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::{db, queue};

#[test]
fn newer_name_for_a_build_place() {
    let place: BuildsOn = serde_json::from_value(json!("cloud")).unwrap();
    assert_eq!(json!(place), "unknown");
}

#[laravel::test]
async fn the_site_opens_and_waits_for_a_known_place(app: Application) -> laravel::Result<()> {
    let (user, team) = owner().await?;
    let site = Site::factory()
        .recycle(&team)
        .create()
        .runtime(Runtime::Php)
        .php_version("8.5")
        .await?;
    let id = site.id.cast_signed();
    let queue = queue::fake();
    db::query!("UPDATE sites SET builds_on = 'cloud', next_push = jsonb_build_object('sha', repeat('a', 40), 'message', 'First') WHERE id = {id}")
        .update()
        .await?;
    let url = format!("/sites/{}", site.public_id);
    app.get(format!("{url}/build"))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("site.builds_on", "unknown")
        .equals("build.builds_on", "unknown");
    let plan = app
        .get(format!("{url}/deploy"))
        .acting_as(&user)
        .await
        .assert_ok()
        .json();
    assert!(plan["error"].as_str().unwrap().contains("Update Sokmo"));
    server_builds::move_along().await?;
    queue.assert_not_pushed::<BuildSite>();
    assert!(Site::find_or_fail(site.id).await?.next_push.is_some());
    let server = app::models::Server::find_or_fail(site.server_id).await?;
    app.post("/sites")
        .acting_as(&user)
        .json(json!({
            "server_id": server.public_id, "name": "shop", "repository": "acme/shop", "branch": "main",
            "domain": "shop.example.com", "runtime": "php", "php_version": "8.5", "builds_on":"cloud"
        }))
        .await
        .assert_invalid(&["builds_on"]);
    for place in ["cloud", "unknown"] {
        app.post(format!("{url}/deploy"))
            .acting_as(&user)
            .json(json!({"builds_on":place,"sha":"a".repeat(40)}))
            .await
            .assert_invalid(&["builds_on"]);
    }
    app.put(format!("{url}/build"))
        .acting_as(&user)
        .json(json!({"builds_on":"cloud"}))
        .await
        .assert_invalid(&["builds_on"]);
    app.put(format!("{url}/build"))
        .acting_as(&user)
        .json(json!({"before_live":"php artisan test"}))
        .await
        .assert_invalid(&["build"]);
    app.assert_database_has("sites", json!({"id":id,"builds_on":"cloud"}))
        .await;
    let saved = app
        .put(format!("{url}/build"))
        .acting_as(&user)
        .json(json!({"builds_on":"github"}))
        .await;
    saved.assert_redirect();
    app.get(url)
        .acting_as(&user)
        .with_cookies_from(&saved)
        .await
        .assert_inertia()
        .flash(
            "success",
            "GitHub Actions builds the waiting push now. If it does not go live, press Deploy now.",
        );
    assert_eq!(Site::find_or_fail(site.id).await?.builds_on, BuildsOn::Github);
    Ok(())
}

async fn waiting(site: &Site) -> laravel::Result<SiteBuild> {
    let release = Release::factory().for_(Release::site, site).create().await?;
    let deployment = deployed(site, &release, DeploymentStatus::Queued).await?;
    create!(SiteBuild {
        deployment_id: deployment.id,
        server_id: site.server_id,
        site_id: site.id,
        memory_mib: 600,
    })
    .await
}

#[laravel::test]
async fn neither_queue_starts_a_build_in_the_wrong_place(app: Application) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let queue = queue::fake();
    let future = Site::factory().recycle(&team).create().runtime(Runtime::Php).await?;
    let known = Site::factory()
        .recycle(&team)
        .create()
        .server_id(future.server_id)
        .repository(&future.repository)
        .await?;
    let first = waiting(&future).await?;
    let next = waiting(&known).await?;
    let id = future.id.cast_signed();
    db::query!("UPDATE sites SET builds_on = 'cloud' WHERE id = {id}")
        .update()
        .await?;
    server_builds::move_along().await?;
    queue.assert_pushed_times::<BuildSite>(1);
    queue.assert_pushed_where::<BuildSite>(|job| job.build_id == next.id);
    assert!(server_builds::waits_for(&next).await?.is_none());
    let runner = FakeRemote::new().install(&app);
    app.job(BuildSite { build_id: first.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty());

    let mut delivery = create!(GitHubDelivery {
        delivery_id: "build",
        event: "workflow_run",
        pending_build: Some(PendingBuild {
            team_id: team.id,
            installation_id: 77,
            repository: future.repository.to_lowercase(),
            branch: future.branch,
            sha: "a".repeat(40),
            run_id: 555,
            run_attempt: 1,
            started_at: None,
            message: String::new(),
        }),
    })
    .await?;
    assert_eq!(builds::schedule(&mut delivery).await?, 1);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == known.id);
    assert!(GitHubDelivery::find_or_fail(delivery.id).await?.pending_build.is_some());
    app.assert_database_has("sites", json!({"id":id,"builds_on":"cloud"}))
        .await;
    db::query!("UPDATE sites SET builds_on = 'github' WHERE id = {id}")
        .update()
        .await?;
    assert_eq!(builds::schedule(&mut delivery).await?, 1);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == future.id);
    assert!(delivery.pending_build.is_none());
    Ok(())
}
