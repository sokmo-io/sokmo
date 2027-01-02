//! What a build says about the packages that its server keeps, and the way to build without them.

use app::actions::build_memory::{Memory, too_small};
use app::actions::deployments::Actor;
use app::actions::server_builds::{self, Help};
use app::models::{
    BuildState, BuildsOn, Deployment, DeploymentStatus, Release, Server, ServerMetric, Site, SiteBuild, TeamRole,
    Trigger, User,
};
use app::services::github::GitHub;
use app::services::jobs::Next;
use app::services::recognise::Library;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::build::Packages;
use sokmo_github::FakeHttpClient;

use crate::build_settings::someone;
use crate::frontend_builds::{REACT, agent, holds, sent, takes, work};
use crate::server_builds::{
    FIRST, SECOND, answer, build_of, code, count, deploy_of, github, now, on_agent, props, queued, shop, team,
};
use crate::support::FakeRemote;
use crate::support::lost_answers::{app_that_loses_answers, ready};

/// Boxed: a few of them in one test overflow its stack in debug builds.
async fn advance(remote: &FakeRemote, hub: &GitHub, build: u64) -> laravel::Result<Next> {
    Box::pin(server_builds::advance(remote, hub, build)).await
}

/// One that ended like this, with these words of the agent about its packages.
async fn ended(
    (hub, http): (&GitHub, &FakeHttpClient),
    site: &Site,
    sha: &str,
    state: &str,
    said: Value,
) -> laravel::Result<SiteBuild> {
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    let build = queued(site, sha).await?;
    code(http);
    holds(http, &["package.json", "package-lock.json"], Some(REACT), None);
    assert_eq!(advance(&remote, hub, build.id).await?, Next::Ask);
    let mut report = json!({ "steps": [], "peak_mib": 500 });
    for (key, value) in said.as_object().into_iter().flatten() {
        report[key] = value.clone();
    }
    let mut more = json!({ "build": report });
    if state == "succeeded" {
        more["build"]["release"] = json!({ "sha256": "ab".repeat(32), "bytes": 5_000_000 });
    } else {
        more["problem"] = json!("frontend_failed");
    }
    now(
        &remote.runner,
        [("build.status", answer(state, "packing_release", more))],
    );
    assert_eq!(advance(&remote, hub, build.id).await?, Next::Over);
    SiteBuild::find_or_fail(build.id).await
}

/// The deploy after a build, as it ends without a server in the test.
async fn goes_live(site: &Site, build: &SiteBuild, status: DeploymentStatus) -> laravel::Result<Deployment> {
    let mut deployment = deploy_of(build).await?;
    update!(deployment { status }).await?;
    if status == DeploymentStatus::Succeeded {
        let mut site = Site::find_or_fail(site.id).await?;
        update!(site {
            current_release_id: Some(deployment.release_id)
        })
        .await?;
    }
    Ok(deployment)
}

async fn shown(app: &Application, user: &User, deployment: &Deployment) -> Value {
    props(app, user, &format!("/deployments/{}", deployment.public_id)).await["build"].clone()
}

async fn press(app: &Application, user: &User, deployment: &Deployment, body: Value) -> TestResponse {
    app.post(format!("/deployments/{}/build", deployment.public_id))
        .acting_as(user)
        .json(body)
        .await
}

fn kept() -> Value {
    json!({ "php_packages": "changed", "frontend_packages": "kept" })
}

#[laravel::test]
async fn a_build_says_where_its_packages_came_from(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let row = |kind: &str, packages: Packages| json!({ "kind": kind, "kept": packages == Packages::Kept, "text": packages.message() });
    for (said, rows) in [
        // An agent from before, and one that ended before it looked.
        (json!({}), json!([])),
        (
            kept(),
            json!([row("php", Packages::Changed), row("frontend", Packages::Kept)]),
        ),
        (json!({ "php_packages": "kept" }), json!([row("php", Packages::Kept)])),
        // A word of a newer agent.
        (
            json!({ "php_packages": "from_the_moon" }),
            json!([row("php", Packages::Other)]),
        ),
    ] {
        let build = ended((&hub, &http), &site, FIRST, "succeeded", said.clone()).await?;
        let deployment = goes_live(&site, &build, DeploymentStatus::Succeeded).await?;
        assert_eq!(shown(&app, &user, &deployment).await["packages"], rows, "{said}");
        let settings = props(&app, &user, &format!("/sites/{}/build", site.public_id)).await;
        assert_eq!(settings["build"]["last"][0]["packages"], rows, "{said}");
    }

    // It can still change its mind while it runs.
    let mut build = build_of(&site).await?;
    update!(build {
        state: BuildState::Running
    })
    .await?;
    assert_eq!(
        shown(&app, &user, &deploy_of(&build).await?).await["packages"],
        json!([])
    );
    Ok(())
}

#[laravel::test]
async fn the_same_commit_builds_again_without_kept_packages(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let build = ended((&hub, &http), &site, FIRST, "succeeded", kept()).await?;
    assert!(!build.without_kept);
    let deployment = goes_live(&site, &build, DeploymentStatus::Succeeded).await?;
    assert_eq!(shown(&app, &user, &deployment).await["can_build_fresh"], true);

    let member = someone(&team, TeamRole::Viewer).await?;
    assert_eq!(shown(&app, &member, &deployment).await["can_build_fresh"], false);
    let fresh = json!({ "fresh": true });
    press(&app, &member, &deployment, fresh.clone())
        .await
        .assert_forbidden();
    for more in [json!({ "memory_mib": 900 }), json!({ "extension": "gmp" })] {
        let mut body = more;
        body["fresh"] = json!(true);
        press(&app, &user, &deployment, body).await.assert_invalid(&["build"]);
    }
    // Without the wish it is a build that went well, and nothing to repair.
    for body in [json!({}), json!({ "fresh": false })] {
        press(&app, &user, &deployment, body).await.assert_invalid(&["build"]);
    }
    assert_eq!(SiteBuild::query().count().await?, 1);

    let deployer = someone(&team, TeamRole::Deployer).await?;
    press(&app, &deployer, &deployment, fresh.clone())
        .await
        .assert_redirect();
    let next = build_of(&site).await?;
    assert_ne!(next.id, build.id);
    assert!(next.without_kept);
    // It has not ended yet, and the one before is not the last one any more.
    press(&app, &user, &deployment, fresh.clone())
        .await
        .assert_invalid(&["build"]);

    // The wish waits with the build until the server gets it.
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    code(&http);
    holds(&http, &["package.json", "package-lock.json"], Some(REACT), None);
    advance(&remote, &hub, next.id).await?;
    let (request, text) = sent(&remote);
    assert!(work(&request).fresh, "{text}");
    assert_eq!(
        app::models::Release::find_or_fail(deploy_of(&next).await?.release_id)
            .await?
            .sha,
        FIRST
    );
    Ok(())
}

#[laravel::test]
async fn a_usual_build_does_not_ask_for_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    let build = queued(&site, FIRST).await?;
    code(&http);
    holds(&http, &["package.json"], Some(REACT), None);
    advance(&remote, &hub, build.id).await?;
    let (request, text) = sent(&remote);
    assert!(!work(&request).fresh && !text.contains("fresh"), "{text}");
    Ok(())
}

#[laravel::test]
async fn only_the_last_build_with_kept_packages_offers_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let offers = async |deployment: &Deployment, expected: bool, why: &str| {
        let page = Box::pin(shown(&app, &user, deployment)).await;
        assert_eq!(page["can_build_fresh"], expected, "{why}");
        if !expected {
            let answer = Box::pin(press(&app, &user, deployment, json!({ "fresh": true }))).await;
            answer.assert_invalid(&["build"]);
        }
    };

    let nothing = json!({ "php_packages": "changed", "frontend_packages": "nothing_kept" });
    let build = Box::pin(ended((&hub, &http), &site, FIRST, "succeeded", nothing)).await?;
    offers(
        &Box::pin(goes_live(&site, &build, DeploymentStatus::Succeeded)).await?,
        false,
        "it used none",
    )
    .await;
    let build = Box::pin(ended((&hub, &http), &site, FIRST, "succeeded", json!({}))).await?;
    offers(
        &Box::pin(goes_live(&site, &build, DeploymentStatus::Succeeded)).await?,
        false,
        "an older agent",
    )
    .await;

    let failed = Box::pin(ended((&hub, &http), &site, FIRST, "failed", kept())).await?;
    let failed = deploy_of(&failed).await?;
    offers(&failed, true, "the build failed").await;

    let build = Box::pin(ended((&hub, &http), &site, SECOND, "succeeded", kept())).await?;
    offers(&failed, false, "a newer deploy came").await;
    offers(&deploy_of(&build).await?, false, "its deploy goes on").await;
    let deployment = Box::pin(goes_live(&site, &build, DeploymentStatus::RolledBack)).await?;
    offers(&deployment, true, "the release did not answer").await;
    let deployment = Box::pin(goes_live(&site, &build, DeploymentStatus::Succeeded)).await?;
    offers(&deployment, true, "it is live").await;

    on_agent(site.server_id, "0.18.0").await?;
    offers(&deployment, false, "the agent cannot do it").await;
    on_agent(site.server_id, "0.19.0").await?;
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    offers(&deployment, false, "GitHub builds it now").await;
    update!(site {
        builds_on: BuildsOn::Server,
        current_release_id: None::<u64>,
    })
    .await?;
    offers(&deployment, false, "another release is live").await;
    update!(site {
        current_release_id: Some(deployment.release_id)
    })
    .await?;
    offers(&deployment, true, "all is as before").await;
    // Somebody deployed something without a build after it.
    create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release_id: failed.release_id,
        trigger: Trigger::Manual,
        actor: "Ada",
        status: DeploymentStatus::Succeeded,
    })
    .await?;
    offers(&deployment, false, "a later deploy").await;
    Ok(())
}

#[laravel::test]
async fn the_memory_to_choose_follows_the_highest_of_the_last_builds(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let url = format!("/sites/{}/build", site.public_id);
    // From the oldest one: the first is too old to count, and one that failed says nothing about the need.
    for (peak, state, highest) in [
        (990, "succeeded", 990),
        (700, "succeeded", 990),
        (310, "succeeded", 990),
        (1020, "failed", 990),
        (320, "succeeded", 990),
        (0, "succeeded", 990),
        (330, "succeeded", 990),
        (340, "succeeded", 700),
        (350, "succeeded", 350),
        (200, "succeeded", 350),
    ] {
        let build = ended((&hub, &http), &site, FIRST, state, json!({ "peak_mib": peak })).await?;
        let status = if state == "failed" {
            DeploymentStatus::Failed
        } else {
            DeploymentStatus::Succeeded
        };
        goes_live(&site, &build, status).await?;
        let page = props(&app, &user, &url).await;
        assert_eq!(page["build"]["memory"]["peak_mib"], highest, "after {peak}");
    }

    // The server hears the same number, and not only what the quick build before took.
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    let build = queued(&site, SECOND).await?;
    code(&http);
    holds(&http, &["package.json"], Some(REACT), None);
    advance(&remote, &hub, build.id).await?;
    let (request, text) = sent(&remote);
    assert_eq!(work(&request).used_mib, Some(350), "{text}");
    Ok(())
}

#[laravel::test]
async fn vue_and_svelte_ask_for_a_server_with_2_gb(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let server = on_agent(site.server_id, "0.19.0").await?;
    for (library, total, says) in [
        (Some(Library::Vue), 957, Some("Vue and Svelte need a server with 2 GB")),
        (Some(Library::Svelte), 1450, Some("has 1.5 GB")),
        (Some(Library::React), 957, None),
        (None, 957, None),
        (
            Some(Library::React),
            458,
            Some("needs a server with 1 GB of memory to build, and"),
        ),
        (Some(Library::Vue), 1967, None),
        (Some(Library::Svelte), 3900, None),
    ] {
        let memory = Memory {
            total: Some(total),
            ..Memory::default()
        };
        let text = too_small(&server, memory, library);
        assert_eq!(text.is_some(), says.is_some(), "{library:?} {total}: {text:?}");
        assert!(text.unwrap_or_default().contains(says.unwrap_or_default()));
    }

    // Both pages can hear only later which library the app has, so they get both sentences.
    let pages = async || {
        let build = props(&app, &user, &format!("/sites/{}/build", site.public_id)).await["build"].clone();
        let new_site = props(&app, &user, "/sites/create").await["servers"][0].clone();
        [build, new_site]
    };
    for page in pages().await {
        assert_eq!(
            (&page["too_small"], &page["too_small_for_heavy"]),
            (&Value::Null, &Value::Null)
        );
    }
    create!(ServerMetric {
        server_id: site.server_id,
        mem_total_bytes: Some(957 * 1024 * 1024),
        captured_at: laravel::now(),
    })
    .await?;
    for page in pages().await {
        let said = |key: &str| page[key].as_str().unwrap_or_default().to_owned();
        assert!(page["too_small"].is_null(), "{page}");
        assert!(
            said("too_small_for_heavy").starts_with("Vue and Svelte need a server with 2 GB"),
            "{page}"
        );
        // It is only said: the server stays a choice.
        assert!(
            page["refusal"].is_null() && page["frontend_refusal"].is_null(),
            "{page}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_build_on_an_earlier_server_says_nothing_about_a_smaller_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let small = Server::factory().recycle(&team).create().await?;
    on_agent(small.id, "0.19.0").await?;
    for server_id in [site.server_id, small.id] {
        create!(ServerMetric {
            server_id,
            mem_total_bytes: Some(957 * 1024 * 1024),
            captured_at: laravel::now(),
        })
        .await?;
    }
    let (hub, http) = github(&app);
    let steps = json!({ "steps": [{ "step": "building_frontend", "ms": 9000 }] });
    ended((&hub, &http), &site, FIRST, "succeeded", steps).await?;
    let url = format!("/sites/{}/build", site.public_id);
    let page = props(&app, &user, &url).await["build"].clone();
    assert_eq!(page["last"][0]["steps"]["build_frontend"], 9000, "{page}");
    assert!(page["too_small_for_heavy"].is_null(), "{page}");

    update!(site { server_id: small.id }).await?;
    let page = props(&app, &user, &url).await["build"].clone();
    assert_eq!(page["last"][0]["steps"]["build_frontend"], 9000, "{page}");
    let said = page["too_small_for_heavy"].as_str().unwrap_or_default();
    assert!(said.contains(&format!("{} has 1 GB", small.name)), "{page}");
    Ok(())
}

/// The page offered it, and then something changed before the site was held.
#[laravel::test]
async fn what_changed_since_the_page_counts_for_a_build_without_kept_packages(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let build = ended((&hub, &http), &site, FIRST, "succeeded", kept()).await?;
    let deployment = goes_live(&site, &build, DeploymentStatus::Succeeded).await?;
    let release = Release::find_or_fail(deployment.release_id).await?;
    let seen = Site::find_or_fail(site.id).await?;
    let refused = async |help: Help| -> laravel::Result<String> {
        let builds = SiteBuild::query().count().await?;
        let begun = Box::pin(server_builds::again(
            &seen,
            &release,
            Trigger::Manual,
            Actor::User(&user),
            help,
        ))
        .await;
        assert_eq!(SiteBuild::query().count().await?, builds);
        Ok(begun.err().map(|error| error.to_string()).unwrap_or_default())
    };

    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    for help in [Help::Fresh, Help::Nothing] {
        let said = refused(help).await?;
        assert!(said.contains("the place where it is built changed"), "{said}");
    }
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    on_agent(site.server_id, "0.18.0").await?;
    let said = refused(Help::Fresh).await?;
    assert!(said.starts_with("Only the last build"), "{said}");
    on_agent(site.server_id, "0.19.0").await?;
    // It ended already, and the same release is live.
    create!(Deployment {
        team_id: site.team_id,
        site: &site,
        release_id: release.id,
        trigger: Trigger::Manual,
        actor: "Ada",
        status: DeploymentStatus::Failed,
    })
    .await?;
    let said = refused(Help::Fresh).await?;
    assert!(said.starts_with("Only the last build"), "{said}");
    Ok(())
}

/// With real transactions: somebody saves GitHub Actions while the request waits for the site.
#[laravel::test(app = app_that_loses_answers)]
async fn the_person_reads_that_the_place_changed_meanwhile(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let build = ended((&hub, &http), &site, FIRST, "succeeded", kept()).await?;
    let deployment = goes_live(&site, &build, DeploymentStatus::Succeeded).await?;
    let taken = tokio::sync::Notify::new();
    let change = laravel::db::transaction(async |_| {
        Server::query().lock_for_update().find_or_fail(site.server_id).await?;
        taken.notify_one();
        let waiting = async || {
            laravel::db::query!(
                "SELECT count(*) FROM pg_stat_activity WHERE pg_backend_pid() = ANY(pg_blocking_pids(pid))"
            )
            .select_as::<(i64,)>()
            .await
        };
        while waiting().await?[0].0 == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        update!(Site::query().filter(Site::id.eq(site.id)) { builds_on: BuildsOn::Github }).await?;
        Ok(())
    });
    let request = async {
        taken.notified().await;
        press(&app, &user, &deployment, json!({ "fresh": true })).await
    };
    let both = async { tokio::join!(change, Box::pin(request)) };
    let (changed, answer) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("both end");
    changed?;
    answer.assert_invalid(&["build"]);
    assert_eq!(build_of(&site).await?.id, build.id);
    Ok(())
}

/// The server removes what it keeps only when it begins with the packages. Until such a build is good, nobody knows that
/// it did.
#[laravel::test]
async fn another_try_of_a_build_without_kept_packages_leaves_them_out_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let build = ended((&hub, &http), &site, FIRST, "succeeded", kept()).await?;
    let first = goes_live(&site, &build, DeploymentStatus::Succeeded).await?;
    press(&app, &user, &first, json!({ "fresh": true }))
        .await
        .assert_redirect();

    // GitHub did not give the code, so the server never heard of it.
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    http.respond(500, "");
    http.respond(500, "");
    http.respond(500, "");
    let build = build_of(&site).await?;
    assert_eq!(advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(count(&remote, "build.start"), 0);
    let (_, http) = github(&app);
    let hub = GitHub::fake(std::sync::Arc::clone(&http));
    for body in [json!({}), json!({ "memory_mib": 900 })] {
        let before = build_of(&site).await?;
        press(&app, &user, &deploy_of(&before).await?, body.clone())
            .await
            .assert_redirect();
        let build = build_of(&site).await?;
        assert_ne!(build.id, before.id);
        assert!(build.without_kept, "{body}");
        // This time somebody stops it on the server, or it fails there.
        let stopped = ("build.stop", answer("stopped", "getting_code", json!({})));
        takes(&remote.runner, [stopped]);
        code(&http);
        holds(&http, &["package.json"], Some(REACT), None);
        advance(&remote, &hub, build.id).await?;
        assert!(work(&sent(&remote).0).fresh);
        if body == json!({}) {
            let deployment = deploy_of(&build).await?;
            Box::pin(server_builds::stop(&remote, &user, &deployment))
                .await?
                .unwrap();
        } else {
            let failed = json!({ "problem": "server_memory" });
            now(
                &remote.runner,
                [("build.status", answer("failed", "getting_code", failed))],
            );
            advance(&remote, &hub, build.id).await?;
        }
    }

    // A build that made a release has done it. When its release is gone later, the usual way is right again.
    let mut last = build_of(&site).await?;
    let release = Release::find_or_fail(deploy_of(&last).await?.release_id).await?;
    let site = Site::find_or_fail(site.id).await?;
    update!(last {
        state: BuildState::Built
    })
    .await?;
    Box::pin(server_builds::again(
        &site,
        &release,
        Trigger::Manual,
        Actor::User(&user),
        Help::Nothing,
    ))
    .await?;
    assert!(!build_of(&site).await?.without_kept);
    Ok(())
}

/// Somebody put the server back to an older copy of its disk while the build waited.
#[laravel::test]
async fn an_older_agent_never_gets_a_build_without_kept_packages(app: Application) -> laravel::Result<()> {
    refused_by(&app, "0.18.0").await
}

/// Too old for any build, and the person reads the version that this one needs.
#[laravel::test]
async fn an_older_agent_never_gets_a_build_without_kept_packages_also_when_it_is_older(
    app: Application,
) -> laravel::Result<()> {
    refused_by(&app, "0.16.0").await
}

async fn refused_by(app: &Application, version: &str) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(app);
    let build = ended(
        (&hub, &http),
        &site,
        FIRST,
        "succeeded",
        json!({ "php_packages": "kept" }),
    )
    .await?;
    let deployment = goes_live(&site, &build, DeploymentStatus::Succeeded).await?;
    press(app, &user, &deployment, json!({ "fresh": true }))
        .await
        .assert_redirect();

    on_agent(site.server_id, version).await?;
    let remote = FakeRemote::new();
    takes(&remote.runner, [agent(version)]);
    code(&http);
    // An app without a frontend.
    holds(&http, &["composer.json"], None, None);
    let build = build_of(&site).await?;
    assert_eq!(advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(count(&remote, "build.start"), 0);
    let said = build_of(&site).await?.problem.unwrap().0.text;
    assert!(
        said.contains("needs sokmo-agent 0.19.0 to build without kept packages"),
        "{said}"
    );
    Ok(())
}

#[laravel::test]
async fn a_stop_keeps_what_the_server_says_about_the_packages(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    let build = queued(&site, FIRST).await?;
    code(&http);
    holds(&http, &["package.json"], Some(REACT), None);
    advance(&remote, &hub, build.id).await?;
    let more = json!({ "build": { "steps": [], "peak_mib": 210, "php_packages": "kept" } });
    now(
        &remote.runner,
        [("build.stop", answer("stopped", "preparing_app", more))],
    );
    let deployment = deploy_of(&build).await?;
    assert_eq!(
        Box::pin(server_builds::stop(&remote, &user, &deployment)).await?,
        Ok(())
    );
    let page = shown(&app, &user, &deployment).await;
    assert_eq!(page["state"], "stopped");
    assert_eq!(page["packages"][0]["text"], Packages::Kept.message());
    assert_eq!(page["can_build_fresh"], true);
    Ok(())
}
