//! After an update of the panel went back, a site can have names that only the newer panel knows. See "New names in the
//! database" in `docs/architecture.md`.

use std::sync::Arc;

use app::actions::deployments::{self, Actor, SiteBusy};
use app::actions::{after_restore, health, recovery};
use app::jobs::{CheckLiveRelease, RunDeployment, SetUpSite};
use app::models::{
    AccessToken, AuditLog, BuildState, Deployment, DeploymentStatus, HealthCheck, Project, Release, Site, SiteBuild,
    SiteStatus, Team, TokenScope, Trigger, User,
};
use app::notifications::Delivery;
use app::services::github::GitHub;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};
use serde_json::Value;
use sokmo_engine::{FakeHealthChecker, FakeResponse};
use sokmo_github::FakeHttpClient;

use crate::support::{self, FakeRemote, SignsIn as _};

async fn new_status(site: &Site) -> laravel::Result<()> {
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

async fn new_setup(site: &Site) -> laravel::Result<()> {
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET setup_status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

/// The status and the one of the setup, without the names of this version.
async fn saved(site: &Site) -> laravel::Result<(String, String)> {
    let id = site.id.cast_signed();
    db::query!("SELECT status, setup_status FROM sites WHERE id = {id}")
        .select_one_as()
        .await?
        .or_abort(404)
}

fn names(status: &str, setup: &str) -> (String, String) {
    (status.to_owned(), setup.to_owned())
}

async fn live(site: &Site) -> laravel::Result<Option<u64>> {
    let id = site.id.cast_signed();
    let live = db::query!("SELECT current_release_id FROM sites WHERE id = {id}")
        .select_as::<Option<i64>>()
        .await?;
    Ok(live[0].map(i64::cast_unsigned))
}

async fn props(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await;
    page.assert_ok();
    json!(page.assert_inertia().page().props)
}

async fn open_everywhere(app: &Application, user: &User, site: &Site) -> laravel::Result<()> {
    let server = site.server().first_or_fail().await?.public_id;
    let project = Project::find_or_fail(site.project_id).await?.public_id;
    let mut urls = [
        "",
        "/projects",
        "/servers",
        "/sites",
        "/sites/protection",
        "/deployments",
        "/audit",
    ]
    .map(str::to_owned)
    .to_vec();
    urls[0] = "/".into();
    urls.push(format!("/projects/{project}"));
    for tab in ["", "/sites", "/databases"] {
        urls.push(format!("/servers/{server}{tab}"));
    }
    for tab in [
        "",
        "/environment",
        "/queue",
        "/logs",
        "/domains",
        "/backups",
        "/settings",
        "/deployments",
        "/redis",
        "/protection",
        "/database",
    ] {
        urls.push(format!("/sites/{}{tab}", site.public_id));
    }
    for url in urls {
        let page = app.get(&url).acting_as(user).await;
        assert!(
            [200, 302, 303, 404].contains(&page.status().as_u16()),
            "{url}: {}",
            page.status()
        );
        // Protection needs another web server than this one has.
        if !url.contains("/database") && !url.ends_with("/protection") && url != "/audit" {
            assert_ne!(page.status().as_u16(), 404, "{url}");
        }
    }
    Ok(())
}

async fn run(app: &Application, site: &Site, release: &Release) -> laravel::Result<Deployment> {
    let http = Arc::new(FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &release.sha);
    app.swap(GitHub::fake(http));
    let now = Site::find_or_fail(site.id).await?;
    let deployment = deployments::deploy(&now, release, Trigger::Manual, Actor::GitHub).await?;
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    Deployment::find_or_fail(deployment.id).await
}

#[laravel::test]
async fn the_check_of_the_other_sites_goes_on_and_an_unknown_status_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (odd, _) = support::site_with_releases(&team, 1).await?;
    let (setup, _) = support::site_with_releases(&team, 1).await?;
    let (good, _) = support::site_with_releases(&team, 1).await?;
    new_status(&odd).await?;
    new_setup(&setup).await?;
    let told = AuditLog::query().count().await?;
    for _ in 0..4 {
        app.travel(1.minute());
        health::check_all(&FakeHealthChecker::always(503)).await?;
    }
    assert_eq!(Site::find_or_fail(good.id).await?.status, SiteStatus::Down);
    assert_eq!(saved(&setup).await?, names("down", "dreaming"));
    assert_eq!(saved(&odd).await?, names("dreaming", "ok"));
    let checks = HealthCheck::query().filter(HealthCheck::site_id.eq(odd.id));
    assert_eq!(checks.count().await?, 0);
    let about = Delivery::query().get().await?;
    assert!(!json!(about).to_string().contains(&odd.domain));
    let lines = AuditLog::query().get().await?;
    assert!(lines.len() as u64 >= told);
    assert!(lines.iter().all(|line| line.target != odd.domain));
    Ok(())
}

#[laravel::test]
async fn the_pages_say_that_a_status_is_unknown(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (other, _) = support::site_with_releases(&team, 1).await?;
    new_status(&site).await?;

    open_everywhere(&app, &user, &site).await?;
    let list = props(&app, &user, "/sites").await;
    let rows = list["sites"].as_array().unwrap();
    let of = |one: &Site| rows.iter().find(|row| row["id"] == json!(one.public_id)).unwrap()["status"].clone();
    assert_eq!((of(&site), of(&other)), (json!("unknown"), json!("up")));
    let shown = props(&app, &user, &format!("/sites/{}", site.public_id)).await;
    assert_eq!(shown["site"]["status"], "unknown");
    let counts = &list["fleet"]["counts"];
    assert_eq!(
        (&counts["sites_up"], &counts["sites_unchecked"]),
        (&json!(1), &json!(1)),
        "{counts}"
    );
    assert_eq!(list["fleet"]["overall"], "unchecked");
    let overview = props(&app, &user, "/").await;
    assert_eq!(overview["summary"]["sites"]["unchecked"], 1, "{}", overview["summary"]);
    let found = app.get("/search").acting_as(&user).await.assert_ok().json();
    assert!(
        found["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|site| site["status"] == "unknown")
    );
    Ok(())
}

#[laravel::test]
async fn a_deploy_does_not_replace_an_unknown_status(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, mut releases) = support::site_with_releases(&team, 3).await?;
    support::built_by_run(&mut releases[0], 555).await?;
    support::built_by_run(&mut releases[1], 556).await?;
    new_status(&site).await?;
    let odd = names("dreaming", "ok");

    support::switch_from(&FakeRemote::new().install(&app), &releases[2].sha);
    let deployment = run(&app, &site, &releases[0]).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert_eq!(saved(&site).await?, odd);
    assert_eq!(live(&site).await?, Some(releases[0].id));

    // Nothing began, and the release of before stays.
    FakeRemote::new().refusing("ssh: timed out").install(&app);
    let deployment = run(&app, &site, &releases[1]).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert_eq!(saved(&site).await?, odd);
    assert_eq!(live(&site).await?, Some(releases[0].id));

    // The worker is gone, and nobody knows what is live.
    support::loses_its_worker(&site, &releases[1]).await?;
    assert_eq!(saved(&site).await?, odd);
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    Ok(())
}

#[laravel::test]
async fn the_server_can_say_which_release_is_live_and_the_status_stays(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    support::loses_its_worker(&site, &releases[0]).await?;
    new_status(&site).await?;
    let lost = Deployment::query().first_or_fail().await?;
    app.travel(30.minutes());
    let sent = queue.pushed::<CheckLiveRelease>().len();
    recovery::recover_lost_runs().await?;
    assert!(
        queue.pushed::<CheckLiveRelease>().len() > sent,
        "nobody asks the server"
    );

    let runner = FakeRemote::new().install(&app);
    runner.on_key(
        "site.current",
        FakeResponse::ok().stdout(format!("releases/{}", releases[0].sha)),
    );
    app.job(CheckLiveRelease { deployment_id: lost.id })
        .await
        .assert_succeeded();
    assert_eq!(saved(&site).await?, names("dreaming", "ok"));
    assert_eq!(live(&site).await?, Some(releases[0].id));
    Ok(())
}

#[laravel::test]
async fn a_site_with_an_unknown_setup_is_busy_and_not_set_up_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let mut waits = Site::find_or_fail(site.id).await?;
    update!(waits {
        setup_waiting_at: laravel::now(),
        setup_started_at: laravel::now(),
    })
    .await?;
    let stale = Site::find_or_fail(site.id).await?;
    new_setup(&site).await?;
    let odd = names("up", "dreaming");
    let runner = FakeRemote::new().install(&app);

    app.job(SetUpSite { site_id: stale.id }).await.assert_succeeded();
    assert!(runner.keys().is_empty(), "{:?}", runner.keys());
    assert_eq!(saved(&site).await?, odd);

    // The checks of each minute, now and long after a setup would be lost.
    app.travel(5.minutes());
    recovery::recover_lost_runs().await?;
    app.travel(72.hours());
    assert_eq!(recovery::recover_lost_runs().await?.setups, 0);
    queue.assert_not_pushed::<SetUpSite>();
    assert_eq!(saved(&site).await?, odd);

    app.post(format!("/sites/{}/setup", site.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["setup"]);
    app.delete(format!("/sites/{}", site.public_id))
        .signed_in_as(&user)
        .form([("confirmation", site.name.as_str()), ("forget", "false")])
        .await
        .assert_invalid(&["confirmation"]);
    app.post(format!("/sites/{}/domains", site.public_id))
        .acting_as(&user)
        .json(json!({ "domain": "more.example.com", "role": "redirect" }))
        .await
        .assert_invalid(&["domain"]);
    let site_now = Site::find_or_fail(site.id).await?;
    let deploy = deployments::deploy(&site_now, &releases[0], Trigger::Push, Actor::GitHub).await;
    assert!(deploy.is_err_and(|error| error.is::<SiteBusy>()));
    queue.assert_not_pushed::<SetUpSite>();
    assert_eq!(saved(&site).await?, odd);
    Ok(())
}

#[laravel::test]
async fn a_queued_deploy_waits_for_the_version_that_knows_the_setup(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    support::built_by_run(&mut releases[0], 555).await?;
    let deployment = deployments::deploy(&site, &releases[0], Trigger::Manual, Actor::GitHub).await?;
    // The server built it, so each minute looks whether its message is still there.
    create!(SiteBuild {
        site_id: site.id,
        server_id: site.server_id,
        deployment_id: deployment.id,
        memory_mib: 600,
        state: BuildState::Built,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    new_setup(&site).await?;

    let runner = FakeRemote::new().install(&app);
    let http = Arc::new(FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &releases[0].sha);
    app.swap(GitHub::fake(http));
    let job = || RunDeployment {
        deployment: deployment.clone(),
    };
    app.job(job()).await.assert_succeeded();
    let sent = queue.pushed::<RunDeployment>().len();
    for hours in [1, 72] {
        app.travel(hours.hours());
        assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
    }
    assert!(runner.keys().is_empty(), "{:?}", runner.keys());
    assert_eq!(queue.pushed::<RunDeployment>().len(), sent);
    let waits = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(waits.status, DeploymentStatus::Queued);
    assert!(waits.started_at.is_none() && waits.finished_at.is_none());
    assert_eq!(saved(&site).await?, names("up", "dreaming"));

    // One that runs has begun on the server, so it still ends as before.
    update!(Deployment::query().filter(Deployment::id.eq(deployment.id)) {
        status: DeploymentStatus::Running,
        started_at: Some(laravel::now().minus((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes()).timestamp()),
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    assert_eq!(saved(&site).await?, names("down", "dreaming"));
    Ok(())
}

#[laravel::test]
async fn the_pages_say_that_a_setup_is_unknown(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    // Before the first deploy, Overview reads the setup too.
    let fresh = Site::factory().recycle(&team).create().await?;
    let id = fresh.id.cast_signed();
    db::query!("UPDATE sites SET status = 'waiting' WHERE id = {id}")
        .update()
        .await?;
    new_setup(&fresh).await?;
    open_everywhere(&app, &user, &fresh).await?;

    let (live, _) = support::site_with_releases(&team, 1).await?;
    new_setup(&live).await?;
    open_everywhere(&app, &user, &live).await?;
    for site in [&fresh, &live] {
        let shown = props(&app, &user, &format!("/sites/{}", site.public_id)).await;
        assert_eq!(shown["site"]["setup_status"], "unknown");
    }
    Ok(())
}

#[laravel::test]
async fn the_other_pages_open_with_a_new_status_or_setup(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = super::site_setup_job::ready_server(&team, app::models::ServerRole::AppDatabase).await?;
    for setup in [false, true] {
        let site = Site::factory()
            .recycle(&team)
            .for_(Site::server, &server)
            .create()
            .runtime(app::models::Runtime::Php)
            .php_version("8.4")
            .await?;
        let name = site.database_name();
        create!(app::models::SiteDatabase {
            site: &site,
            name: &name,
            username: &name
        })
        .await?;
        let release = Release::factory().for_(Release::site, &site).create().await?;
        let deploy = support::deployed(&site, &release, DeploymentStatus::Succeeded).await?;
        let now = laravel::now().timestamp();
        create!(app::notifications::Outage {
            team_id: team.id,
            site_id: site.id,
            started_at: now,
            last_failed_at: now,
        })
        .await?;
        if setup {
            new_setup(&site).await?;
        } else {
            new_status(&site).await?;
        }
        for url in [
            format!("/deployments/{}", deploy.public_id),
            format!("/sites/{}/php", site.public_id),
            format!("/sites/{}/build", site.public_id),
        ] {
            app.get(url).acting_as(&user).await.assert_ok();
        }
    }
    for url in ["/sites/create", "/backups", "/agents", "/notifications"] {
        app.get(url).acting_as(&user).await.assert_ok();
    }
    for tab in ["sites", "databases", "backups", "tuning", "security", "settings"] {
        app.get(format!("/servers/{}/{tab}", server.public_id))
            .acting_as(&user)
            .await
            .assert_ok();
    }
    Ok(())
}

#[laravel::test]
async fn an_assistant_reads_that_the_names_are_unknown(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let (other, _) = support::site_with_releases(&team, 1).await?;
    new_status(&site).await?;
    new_setup(&site).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    let ask = async |tool: &str, arguments: Value| -> Value {
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": arguments }
        });
        let answer = app
            .post("/mcp")
            .token(&token.plain_text)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .body(call.to_string())
            .await
            .json()["result"]
            .clone();
        assert_ne!(answer["isError"], true, "{answer}");
        answer["structuredContent"].clone()
    };
    let list = ask("list_sites", json!({})).await;
    let of = |one: &Site| {
        let rows = list["sites"].as_array().unwrap();
        rows.iter().find(|row| row["id"] == json!(one.id)).unwrap()["status"].clone()
    };
    assert_eq!((of(&site), of(&other)), (json!("unknown"), json!("up")), "{list}");
    let status = ask("site_status", json!({ "site_id": site.id })).await;
    assert_eq!(status["site"]["status"], "unknown", "{status}");
    assert_eq!(status["setup"]["state"], "unknown", "{status}");
    Ok(())
}

#[laravel::test]
async fn an_older_copy_of_the_panel_keeps_the_names(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team): (_, Team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 2).await?;
    let mut deployment = deployments::deploy(&site, &releases[0], Trigger::Push, Actor::GitHub).await?;
    update!(deployment {
        status: DeploymentStatus::Running
    })
    .await?;
    let mut waits = Site::find_or_fail(site.id).await?;
    update!(waits {
        setup_waiting_at: laravel::now()
    })
    .await?;
    new_status(&site).await?;
    new_setup(&site).await?;
    after_restore::close_unfinished().await?;
    assert_eq!(saved(&site).await?, names("dreaming", "dreaming"));
    assert_eq!(live(&site).await?, None);
    Ok(())
}
