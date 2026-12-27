//! What was found in the code belongs to its commit: it decides which agent a build needs and what it gets, and no
//! answer about another commit stands in for it.

use std::sync::atomic::{AtomicBool, Ordering};

use app::actions::deployments::Actor;
use app::actions::server_builds::{self, Help};
use app::models::{BuildState, BuildsOn, FoundFrontend, Release, Site, Trigger};
use app::services::jobs::Next;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;
use sokmo_engine::build::PackageManager;
use sokmo_github::FakeHttpClient;

use crate::build_settings::save;
use crate::frontend_builds::{REACT, agent, frontend, holds, keys, sent, takes, work};
use crate::server_builds::{
    FIRST, SECOND, answer, build_of, code, count, deploy_of, github, on_agent, queued, server_that_builds, shop, team,
};
use crate::support::FakeRemote;

/// What an earlier commit had.
async fn had(site: &mut Site, found: Value) -> laravel::Result<()> {
    let found: FoundFrontend = serde_json::from_value(found)?;
    update!(site {
        frontend_found: Some(Json(found))
    })
    .await
}

fn asked_for_files(http: &FakeHttpClient) -> usize {
    let asked = http.requests();
    asked.iter().filter(|one| one.url.contains("graphql")).count()
}

#[laravel::test]
async fn a_commit_without_a_frontend_needs_no_newer_agent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    had(&mut site, json!({ "builds": true })).await?;
    let (hub, http) = github(&app);
    // It has 0.17.0, and no newer one can be installed.
    let remote = server_that_builds();
    let build = queued(&site, SECOND).await?;
    code(&http);
    holds(&http, &["composer.json"], None, None);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 1);
    assert!(work(&sent(&remote).0).frontend.is_none());
    Ok(())
}

/// An update of the agent can take longer than the link to the code lives, so only that one is asked for again.
#[laravel::test]
async fn one_answer_about_a_commit_is_kept(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    let updated = AtomicBool::new(false);
    remote.runner.on(
        move |ran| {
            if ran.key == "agent.update" {
                updated.store(true, Ordering::Relaxed);
            }
            ran.key == "agent.version" && !updated.load(Ordering::Relaxed)
        },
        agent("0.17.0").1,
    );
    for (key, response) in [
        agent("0.19.0"),
        ("build.start", answer("running", "starting", json!({}))),
    ] {
        remote.runner.on_key(key, response);
    }
    let build = queued(&site, FIRST).await?;
    code(&http);
    holds(&http, &["package.json", "package-lock.json"], Some(REACT), None);
    code(&http);
    // Whoever asks a second time hears nothing.
    http.respond(500, "");
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(count(&remote, "agent.update"), 1);
    assert_eq!(asked_for_files(&http), 1);
    assert_eq!(frontend(&sent(&remote).0).node, "26");
    let links = http.requests();
    assert_eq!(links.iter().filter(|one| one.url.contains("/tarball/")).count(), 2);
    Ok(())
}

#[laravel::test]
async fn an_answer_about_another_commit_is_never_used(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let before = json!({ "builds": true, "node": { "text": "22", "file": ".nvmrc" }, "locks": ["yarn.lock"] });
    had(&mut site, before).await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    let build = queued(&site, SECOND).await?;
    code(&http);
    http.respond(500, "");
    http.respond(500, "");
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let (request, _) = sent(&remote);
    // The server looks at the code itself, and says it when it needs Node.js.
    assert!(work(&request).frontend.is_none());
    assert_eq!((keys(&build).await?.len(), request.limits.memory_mib), (4, 600));
    // The page still has what it knew about the commit before.
    let known = Site::find_or_fail(site.id).await?.frontend_found;
    assert_eq!(known.unwrap().locks, ["yarn.lock"]);
    Ok(())
}

/// The server was busy, so the same build is sent once more.
#[laravel::test]
async fn a_build_that_waits_again_keeps_what_its_commit_said(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    let busy = json!({ "answer": "busy", "running": laravel::str::uuid7().to_string() }).to_string();
    takes(&remote.runner, [("build.start", FakeResponse::ok().stdout(busy))]);
    let build = queued(&site, FIRST).await?;
    code(&http);
    holds(&http, &["package.json", "bun.lock"], Some(REACT), Some("24"));
    server_builds::advance(&remote, &hub, build.id).await?;
    assert_eq!(build_of(&site).await?.state, BuildState::Waiting);

    takes(&remote.runner, []);
    code(&http);
    http.respond(500, "");
    http.respond(500, "");
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let (request, _) = sent(&remote);
    let got = frontend(&request);
    assert_eq!((got.node.as_str(), got.manager), ("24", PackageManager::Bun));
    assert_eq!((keys(&build).await?.len(), request.limits.memory_mib), (6, 1024));
    Ok(())
}

/// A push takes the place of the commit that waits, and the build stays the same row.
#[laravel::test]
async fn a_newer_commit_forgets_what_the_one_before_said(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    let busy = json!({ "answer": "busy", "running": laravel::str::uuid7().to_string() }).to_string();
    takes(&remote.runner, [("build.start", FakeResponse::ok().stdout(busy))]);
    let build = queued(&site, FIRST).await?;
    code(&http);
    holds(&http, &["package.json", "bun.lock"], Some(REACT), Some("24"));
    server_builds::advance(&remote, &hub, build.id).await?;
    assert!(build_of(&site).await?.frontend.is_some());

    assert_eq!(queued(&site, SECOND).await?.id, build.id);
    takes(&remote.runner, []);
    code(&http);
    http.respond(500, "");
    http.respond(500, "");
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert!(work(&sent(&remote).0).frontend.is_none());
    Ok(())
}

/// Somebody builds an old release again, from the branch that the site followed then.
#[laravel::test]
async fn a_build_of_another_branch_changes_only_itself(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let now_there = json!({
        "builds": true, "locks": ["pnpm-lock.yaml"], "manager": { "name": "pnpm", "file": "pnpm-lock.yaml" },
    });
    had(&mut site, now_there.clone()).await?;
    let old = create!(Release {
        site_id: site.id,
        sha: SECOND,
        build_id: Some(90_u64),
        built_here: true,
        message: "Old",
        branch: Some("old".to_owned()),
        path: format!("{}/releases/old", site.base_dir()),
    })
    .await?;
    let actor = Actor::User(&user);
    server_builds::again(&site, &old, Trigger::Manual, actor, Help::Nothing).await?;
    let build = build_of(&site).await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    code(&http);
    holds(&http, &["package.json"], Some(REACT), Some("22"));
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let (request, _) = sent(&remote);
    let got = frontend(&request);
    assert_eq!((got.node.as_str(), got.manager), ("22", PackageManager::Npm));
    let known = Site::find_or_fail(site.id).await?.frontend_found;
    assert_eq!(known.unwrap().0, serde_json::from_value(now_there)?);

    // The words about the missing lock file are about this commit too.
    let report = json!({ "steps": [], "peak_mib": 700, "lock_file": "" });
    let failed = json!({ "problem": "frontend_failed", "build": report });
    let ended = answer("failed", "building_frontend", failed);
    takes(&remote.runner, [("build.status", ended)]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    let steps = deploy_of(&build).await?.steps().get().await?;
    let log: String = steps.iter().map(|step| step.output.as_str()).collect();
    assert!(log.contains("package-lock.json") && !log.contains("pnpm"), "{log}");
    Ok(())
}

/// GitHub takes its time, and meanwhile somebody else chooses another branch.
#[laravel::test]
async fn an_answer_about_the_branch_before_is_not_saved(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let (_, http) = github(&app);
    http.always("", 500, "");
    http.hold("api.github.com");
    let other = async {
        while http.requests().is_empty() {
            tokio::task::yield_now().await;
        }
        let row = Site::query().filter(Site::id.eq(site.id));
        update!(row { branch: "next" }).await.unwrap();
        http.let_go();
    };
    let wish = json!({ "builds_on": "server", "memory_mib": 900 });
    let (told, ()) = tokio::join!(save(&app, &user, &site, wish.clone()), other);
    let said = told.json()["errors"]["build"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(said.contains("branch") && said.contains("again"), "{said}");
    let kept = Site::find_or_fail(site.id).await?;
    assert_eq!((kept.builds_on, kept.build_memory_mib), (BuildsOn::Github, None));

    // The second try is about the new branch.
    save(&app, &user, &kept, wish).await.assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.builds_on, BuildsOn::Server);
    Ok(())
}
