//! The app key that the first deploy makes on the server: the panel needs a copy, because a restored
//! database cannot be read without it.

use crate::support;

use app::jobs::{RunDeployment, ServerUpkeep};
use app::models::{AuditLog, Deployment, DeploymentStatus, Site, TeamRole, User};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

const KEY: &str = "base64:VGhlIGtleSBvZiB0aGUgYXBwIG9uIHRoZSBzZXJ2ZXI=";

fn server_has_a_key(runner: &sokmo_engine::FakeRunner) {
    runner.on_key("site.app_key", FakeResponse::ok().stdout(format!("APP_KEY={KEY}")));
}

async fn saved(site: &Site) -> laravel::Result<bool> {
    let site = Site::find_or_fail(site.id).await?;
    Ok(site.environment.is_some_and(|text| text.contains(KEY)))
}

#[laravel::test]
async fn a_good_deploy_brings_the_app_key_to_the_panel(app: Application) -> laravel::Result<()> {
    let (site, releases, deployment, _http) = support::queued_deploy(&app).await?;
    let _queue = queue::fake();
    // A key that cannot be read does not fail the deploy.
    let runner = support::FakeRemote::new().install(&app);
    support::switch_from(&runner, &releases[0].sha);
    runner.on_key("site.app_key", FakeResponse::exit(2).stderr("unreadable"));
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let first = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(first.status, DeploymentStatus::Succeeded);
    assert!(!saved(&site).await?);

    // The next one tries again.
    let runner = support::FakeRemote::new().install(&app);
    support::switch_from(&runner, &releases[0].sha);
    server_has_a_key(&runner);
    runner.on_key("deploy.cached", FakeResponse::ok().stdout("cached"));
    let mut again = first;
    update!(again {
        status: DeploymentStatus::Queued
    })
    .await?;
    app.job(RunDeployment {
        deployment: again.clone(),
    })
    .await
    .assert_succeeded();
    let second = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(second.status, DeploymentStatus::Succeeded);
    assert!(saved(&site).await?);
    let steps = again.steps().get().await?;
    let diary = AuditLog::query().get().await?;
    assert!(!json!([steps, diary]).to_string().contains(KEY));
    Ok(())
}

#[laravel::test]
async fn sites_that_are_live_already_give_their_key_once(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut never_deployed = Site::factory().create().await?;
    update!(never_deployed {
        server_id: site.server_id
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    server_has_a_key(&runner);
    let asked = || runner.keys().iter().filter(|key| *key == "site.app_key").count();
    for _ in 0..2 {
        app.job(ServerUpkeep {
            server_id: site.server_id,
        })
        .await
        .assert_succeeded();
        assert_eq!(asked(), 1);
    }
    assert!(saved(&site).await?);
    assert!(!saved(&never_deployed).await?);
    Ok(())
}

#[laravel::test]
async fn the_backups_page_says_where_the_app_key_is_and_saves_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let state = async || {
        app.get(format!("/sites/{}/backups", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
    };
    state().await.equals("backups.app_key", "server");
    let path = format!("/sites/{}/app-key", site.public_id);

    let (stranger, _) = support::owner().await?;
    app.post(&path).acting_as(&stranger).await.assert_status(404);
    let viewer = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Viewer)
        .create()
        .await?;
    app.post(&path).acting_as(&viewer).await.assert_status(403);

    // Nothing there, and a server that does not answer.
    support::FakeRemote::new().install(&app);
    app.post(&path)
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_status(422)
        .assert_invalid(&["app_key"]);
    support::FakeRemote::new().refusing("no route to host").install(&app);
    app.post(&path)
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_status(422)
        .assert_invalid(&["app_key"]);
    state().await.equals("backups.app_key", "server");

    let runner = support::FakeRemote::new().install(&app);
    server_has_a_key(&runner);
    app.post(&path).acting_as(&owner).await.assert_redirect();
    assert!(saved(&site).await?);
    state().await.equals("backups.app_key", "saved");
    let diary = AuditLog::query()
        .filter(AuditLog::action.eq("site.app_key"))
        .get()
        .await?;
    assert_eq!(diary.len(), 1);
    assert!(!json!(diary).to_string().contains(KEY));
    Ok(())
}
