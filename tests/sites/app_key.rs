//! The app key that the first deploy makes on the server: the panel needs a copy, because a restored
//! database cannot be read without it.

use crate::support;
use crate::support::SignsIn as _;

use app::jobs::{RunDeployment, ServerUpkeep};
use app::models::{AuditLog, Deployment, DeploymentStatus, SetupStatus, Site, TeamRole, User};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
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
    runner.on_key("site.app_key", FakeResponse::exit(4).stderr("unreadable"));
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
async fn upkeep_saves_the_next_key_when_sudo_refuses_one_site(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (mut next, _) = support::site_with_releases(&team, 1).await?;
    update!(next {
        server_id: site.server_id
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    let home = site.base_dir();
    runner.on(
        move |command| command.key == "site.app_key" && command.script.contains(&home),
        FakeResponse::exit(1),
    );
    server_has_a_key(&runner);
    app.job(ServerUpkeep {
        server_id: site.server_id,
    })
    .await
    .assert_succeeded();
    assert!(!saved(&site).await?);
    assert!(saved(&next).await?);
    Ok(())
}

/// Each key is a command of its own, and the rest of the upkeep has to get its turn.
#[laravel::test]
async fn a_server_that_stops_answering_is_not_asked_for_every_key(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    for _ in 0..3 {
        let (mut other, _) = support::site_with_releases(&team, 1).await?;
        update!(other {
            server_id: site.server_id
        })
        .await?;
    }
    let upkeep = || ServerUpkeep {
        server_id: site.server_id,
    };
    let asked = |runner: &sokmo_engine::FakeRunner| runner.keys().iter().filter(|key| *key == "site.app_key").count();
    for (answer, times) in [
        (FakeResponse::exit(4).stderr("unreadable"), 4),
        (FakeResponse::exit(255).stderr("Connection timed out"), 1),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("site.app_key", answer);
        app.job(upkeep()).await.assert_succeeded();
        assert_eq!(asked(&runner), times);
    }

    // It answers, but slowly.
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.app_key");
    let runner = remote.install(&app);
    let slow = async {
        pause.started.notified().await;
        app.travel(6.minutes());
        pause.resume.notify_one();
    };
    let (job, ()) = tokio::join!(async { app.job(upkeep()).await }, slow);
    job.assert_succeeded();
    assert_eq!(asked(&runner), 1);
    Ok(())
}

/// After a setup that failed nothing is sent, so a new key waits in the panel until the next setup.
#[laravel::test]
async fn a_new_app_key_after_a_failed_setup_is_not_on_the_server_yet(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: format!("APP_KEY={KEY}\n"),
        setup_status: SetupStatus::Failed,
    })
    .await?;
    let state = async || {
        app.get(format!("/sites/{}/backups", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
    };
    let change = async |key: &str, value: &str, answer: serde_json::Value| {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key": key, "value": value, "restart": false, "replace_app_key": answer}))
            .await
    };
    change("APP_NAME", "Shop", json!(null)).await.assert_redirect();
    state().await.equals("backups.app_key", "saved");
    let new = "base64:bmV3LW5ldy1uZXctbmV3LW5ldy1uZXctbmV3LW5ldzE=";
    let asked = change("APP_KEY", new, json!(null)).await;
    let answer = asked.json()["errors"]["app_key_revision"][0].clone();
    change("APP_KEY", new, answer).await.assert_redirect();
    state().await.equals("backups.app_key", "changing");

    // The setup writes the whole `.env`. The app still has to start again with it.
    update!(Site::query().filter(Site::id.eq(site.id)) { setup_status: SetupStatus::Ok }).await?;
    state().await.equals("backups.app_key", "waiting");
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("saved"));
    Ok(())
}

/// The panel has the new key at once, and the app goes on with the old one until its server has it too.
#[laravel::test]
async fn a_new_app_key_counts_as_saved_only_when_the_server_has_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    laravel::model::update!(site {
        environment: format!("APP_KEY={KEY}\n")
    })
    .await?;
    let push = async || {
        let site = Site::find_or_fail(site.id).await?;
        app.job(app::jobs::PushEnvironment {
            site_id: site.id,
            environment_id: site.environment_id.or_abort(500)?,
        })
        .await
        .assert_succeeded();
        laravel::Result::<()>::Ok(())
    };
    let state = async || {
        app.get(format!("/sites/{}/backups", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
    };
    state().await.equals("backups.app_key", "saved");

    let new = "base64:bmV3LW5ldy1uZXctbmV3LW5ldy1uZXctbmV3LW5ldzE=";
    let change = async |answer: serde_json::Value| {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key": "APP_KEY", "value": new, "restart": false, "replace_app_key": answer}))
            .await
    };
    let answer = change(json!(null)).await.json()["errors"]["app_key_revision"][0].clone();
    change(answer).await.assert_redirect();
    state().await.equals("backups.app_key", "changing");
    support::FakeRemote::new().refusing("no route to host").install(&app);
    push().await?;
    state().await.equals("backups.app_key", "changing");

    support::FakeRemote::new().install(&app);
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"key": "APP_NAME", "value": "Shop", "restart": false}))
        .await
        .assert_redirect();
    push().await?;
    // The server has it, and the running app still has the old one.
    state().await.equals("backups.app_key", "waiting");

    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"key": "APP_NAME", "value": "Shoes", "restart": true}))
        .await
        .assert_redirect();
    push().await?;
    state().await.equals("backups.app_key", "saved");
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
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.app_key", FakeResponse::exit(3).stderr("private-output"));
    let linked = app.post(&path).acting_as(&owner).json(json!({})).await;
    linked.assert_status(422).assert_invalid(&["app_key"]);
    assert_eq!(
        linked.json()["errors"]["app_key"][0],
        "shared/.env is a link. Replace it with the app’s own file, then retry."
    );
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
