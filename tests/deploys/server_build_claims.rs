//! Who may take, replace or end a build on the server. The table is in
//! `docs/decisions/0036-builds-on-the-server.md`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::actions::deployments::Actor;
use app::actions::server_builds::{self, Help};
use app::actions::server_composers::{self, Wanted};
use app::models::{
    AuditLog, BuildCommands, BuildState, BuildsOn, Deployment, DeploymentStatus, DeploymentStep, NextPush, Release,
    Server, ServerComposer, Site, SiteBuild, Trigger, User,
};
use app::services::github::GitHub;
use app::services::jobs::Next;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};
use serde_json::Value;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::{FakeResponse, FakeRunner};

use crate::server_builds::{
    FIRST, SECOND, answer, build_of, code, count, deliver, deploy_of, github, head, no_branch, now, props, push,
    queued, server_that_builds, sha_of, shop, team,
};
use crate::support::lost_answers::{app_that_loses_answers, ready};
use crate::support::{self, FakeRemote};

const THIRD: &str = "3333333333333333333333333333333333333333";

fn commit(sha: &str) -> NextPush {
    NextPush {
        sha: sha.to_owned(),
        message: "A change".to_owned(),
        unsure_since: None,
    }
}

fn unknown() -> FakeResponse {
    FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#)
}

fn busy() -> FakeResponse {
    let other = laravel::str::uuid7();
    FakeResponse::ok().stdout(json!({ "answer": "busy", "running": other.to_string() }).to_string())
}

async fn found(build: &SiteBuild) -> laravel::Result<SiteBuild> {
    SiteBuild::find_or_fail(build.id).await
}

async fn waits(site: &Site) -> laravel::Result<Option<String>> {
    let site = Site::find_or_fail(site.id).await?;
    Ok(site.next_push.as_ref().map(|push| push.sha.clone()))
}

/// The server says that the build failed.
async fn fails(remote: &FakeRemote, hub: &GitHub, build: &SiteBuild) -> laravel::Result<()> {
    let failed = answer("failed", "preparing_app", json!({ "problem": "build_command_failed" }));
    now(&remote.runner, [("build.status", failed)]);
    assert_eq!(server_builds::advance(remote, hub, build.id).await?, Next::Over);
    now(&remote.runner, []);
    Ok(())
}

async fn composer_on(server_id: u64) -> laravel::Result<ServerComposer> {
    create!(ServerComposer {
        server_id,
        version: "2.9.3",
        before: Some("2.8.12".to_owned()),
        chosen: false,
    })
    .await
}

async fn choose_branch(app: &Application, user: &User, site: &Site, branch: &str) {
    app.put(format!("/sites/{}/branch", site.public_id))
        .acting_as(user)
        .json(json!({ "branch": branch }))
        .await
        .assert_redirect();
}

/// The build ended without a server, and nobody hears of it.
async fn was_dropped(build: &SiteBuild) -> laravel::Result<()> {
    let build = found(build).await?;
    let deployment = deploy_of(&build).await?;
    assert_eq!(
        (build.state, build.stopped_by.as_deref(), build.job_id),
        (BuildState::Stopped, Some("Sokmo"), None)
    );
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert!(deployment.build_stopped && deployment.told_at.is_some());
    Ok(())
}

/// Nobody asked for the old branch any more, and a person's own build is no push.
#[laravel::test]
async fn a_push_that_waits_never_goes_live_after_its_branch_was_left(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let remote = server_that_builds();
    let mut site = shop(&team).await?;
    let build = queued(&site, FIRST).await?;
    // A newer one held it back, and goes with the branch.
    update!(site {
        next_push: Some(db::Json(commit(SECOND)))
    })
    .await?;
    choose_branch(&app, &user, &site, "production").await;
    assert_eq!(waits(&site).await?, None);
    // At once, because the site can come back to the branch before a worker looks.
    was_dropped(&build).await?;

    let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let asked = server_builds::again(&site, &live, Trigger::Manual, Actor::User(&user), Help::Nothing);
    let asked = Box::pin(asked).await?;
    choose_branch(&app, &user, &site, "main").await;
    let (hub, http) = github(&app);
    code(&http);
    let asked = SiteBuild::of(asked.id).await?.unwrap();
    assert_eq!(server_builds::advance(&remote, &hub, asked.id).await?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 1);
    Ok(())
}

/// The branch that the site has now can have the commit that was to be built for the one before.
#[laravel::test]
async fn the_same_commit_is_built_for_the_branch_of_now(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let mut last = queued(&site, FIRST).await?;
    let at = laravel::now().timestamp().as_second();
    for (n, branch) in ["production", "main", "production"].into_iter().enumerate() {
        if n == 2 {
            // That of `main` had its turn, and still says nothing about `production`.
            code(&http);
            server_builds::advance(&remote, &hub, last.id).await?;
            fails(&remote, &hub, &last).await?;
        }
        choose_branch(&app, &user, &site, branch).await;
        // So soon after the change, GitHub is asked.
        head(&http, FIRST);
        let body = push(&site, branch, FIRST, at + i64::try_from(n)?);
        deliver(&app, &format!("p-{n}"), &body).await;
        let build = build_of(&site).await?;
        assert_ne!(build.id, last.id, "{n}");
        let release = Release::find_or_fail(deploy_of(&build).await?.release_id).await?;
        assert_eq!(
            (release.sha.as_str(), release.branch.as_deref(), build.state),
            (FIRST, Some(branch), BuildState::Waiting)
        );
        last = build;
    }
    Ok(())
}

/// With real transactions: the branch changes while the worker talks with the server.
#[laravel::test(app = app_that_loses_answers)]
async fn a_branch_that_changes_while_a_build_is_sent_keeps_it_back(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut remote = server_that_builds();
    let paused = remote.pause("agent.version");
    let build = queued(&site, FIRST).await?;
    code(&http);
    let leaves = async {
        paused.started.notified().await;
        choose_branch(&app, &user, &site, "production").await;
        paused.resume.notify_one();
    };
    let (next, ()) = tokio::join!(Box::pin(server_builds::advance(&remote, &hub, build.id)), leaves);
    assert_eq!(next?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 0);
    let remote = server_that_builds();
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(count(&remote, "build.start"), 0);
    was_dropped(&build).await
}

/// With real transactions: the site changes after the build was sent, and the server has no room for it.
#[laravel::test(app = app_that_loses_answers)]
async fn a_build_that_the_server_sends_back_ends_when_the_site_changed(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for changes in [
        "nothing",
        "the branch",
        "the branch and back",
        "to GitHub Actions",
        "GitHub has no branch",
    ] {
        let mut site = shop(&team).await?;
        let (hub, http) = github(&app);
        let mut remote = server_that_builds();
        let paused = remote.pause("build.start");
        now(&remote.runner, [("build.start", busy())]);
        let build = queued(&site, FIRST).await?;
        code(&http);
        let leaves = async {
            paused.started.notified().await;
            match changes {
                "the branch" => choose_branch(&app, &user, &site, "production").await,
                "the branch and back" => {
                    choose_branch(&app, &user, &site, "production").await;
                    choose_branch(&app, &user, &site, "main").await;
                }
                "to GitHub Actions" => {
                    let newer = Some(db::Json(commit(SECOND)));
                    update!(site { next_push: newer }).await.unwrap();
                    app.put(format!("/sites/{}/build", site.public_id))
                        .acting_as(&user)
                        .json(json!({ "builds_on": "github" }))
                        .await
                        .assert_redirect();
                }
                "GitHub has no branch" => {
                    let mut unsure = commit(SECOND);
                    unsure.unsure_since = Some(laravel::now().timestamp());
                    let newer = Some(db::Json(unsure));
                    update!(site { next_push: newer }).await.unwrap();
                    no_branch(&http);
                    server_builds::begin(site.id).await.unwrap();
                }
                _ => {}
            }
            paused.resume.notify_one();
        };
        let (next, ()) = tokio::join!(Box::pin(server_builds::advance(&remote, &hub, build.id)), leaves);
        let build = found(&build).await?;
        let deployment = deploy_of(&build).await?;
        if changes == "nothing" {
            assert_eq!((next?, build.state), (Next::Later, BuildState::Waiting));
            assert_eq!(deployment.status, DeploymentStatus::Queued);
        } else {
            assert_eq!((next?, build.state), (Next::Over, BuildState::Stopped), "{changes}");
            assert_eq!(deployment.status, DeploymentStatus::Failed);
            // Nobody hears of it.
            assert!(deployment.build_stopped && deployment.told_at.is_some());
        }
    }
    Ok(())
}

/// GitHub Actions builds the newer commit, so the server may not put the older one live.
#[laravel::test]
async fn a_push_with_a_successor_ends_when_github_builds_the_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for newer in [true, false] {
        let mut site = shop(&team).await?;
        let build = queued(&site, FIRST).await?;
        if newer {
            update!(site {
                next_push: Some(db::Json(commit(SECOND)))
            })
            .await?;
        }
        app.put(format!("/sites/{}/build", site.public_id))
            .acting_as(&user)
            .json(json!({ "builds_on": "github" }))
            .await
            .assert_redirect();
        assert_eq!(waits(&site).await?, None);
        if newer {
            was_dropped(&build).await?;
        } else {
            assert_eq!(found(&build).await?.state, BuildState::Waiting);
        }
    }
    Ok(())
}

/// The page said that the next build uses it.
#[laravel::test]
async fn a_push_that_takes_the_place_of_another_has_the_memory_of_now(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    assert_eq!(build.memory_mib, 600);
    // The worker itself gives the newer push to the build, a moment before it sends it.
    update!(site {
        build_memory_mib: Some(1200),
        next_push: Some(db::Json(commit(SECOND))),
    })
    .await?;
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(found(&build).await?.memory_mib, 1200);
    let sent = remote.runner.history();
    let sent = sent.iter().find(|ran| ran.key == "build.start").unwrap();
    let request: sokmo_engine::job::JobRequest = serde_json::from_slice(sent.stdin.as_deref().unwrap())?;
    assert_eq!(request.limits.memory_mib, 1200);
    Ok(())
}

/// With real transactions: the newer push takes the place when the worker has read the build, but not its commit.
#[laravel::test(app = app_that_loses_answers)]
async fn a_worker_sends_the_memory_of_the_push_that_it_builds(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    let locked = tokio::sync::Notify::new();
    let newer = db::transaction(async |tx| {
        tx.query("LOCK TABLE deployments").statement().await?;
        locked.notify_one();
        let mut waits = false;
        for _ in 0..500 {
            let held: Vec<(i32,)> =
                db::query!("SELECT pid FROM pg_locks WHERE NOT granted AND relation = 'deployments'::regclass")
                    .select_as()
                    .await?;
            waits = !held.is_empty();
            if waits {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(waits, "the worker did not come");
        update!(site {
            build_memory_mib: Some(1200),
            next_push: Some(db::Json(commit(SECOND))),
        })
        .await?;
        Box::pin(server_builds::begin(site.id)).await
    });
    let works = async {
        locked.notified().await;
        server_builds::advance(&remote, &hub, build.id).await
    };
    let (next, newer) = tokio::join!(Box::pin(works), Box::pin(newer));
    newer?;
    assert_eq!(next?, Next::Ask);
    assert_eq!(sha_of(&build).await?, SECOND);
    let sent = remote.runner.history();
    let sent = sent.iter().find(|ran| ran.key == "build.start").unwrap();
    let request: sokmo_engine::job::JobRequest = serde_json::from_slice(sent.stdin.as_deref().unwrap())?;
    assert_eq!(request.limits.memory_mib, 1200);
    Ok(())
}

/// GitHub's messages can come minutes late, and only the branch knows what is newest.
#[laravel::test]
async fn a_push_from_before_deploy_now_never_takes_its_place(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let at = laravel::now().timestamp().as_second();
    let deploy = server_builds::deploy(&site, commit(SECOND), Trigger::Manual, Actor::User(&user));
    let deployment = Box::pin(deploy).await?;
    let build = build_of(&site).await?;
    assert_eq!(build.deployment_id, deployment.id);
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    fails(&remote, &hub, &build).await?;

    for (name, sha, ago) in [("late-1", FIRST, 120), ("late-2", SECOND, 60), ("late-3", FIRST, 30)] {
        head(&http, SECOND);
        deliver(&app, name, &push(&site, &site.branch, sha, at - ago)).await;
        assert_eq!(build_of(&site).await?.id, build.id, "{name}");
        assert_eq!(waits(&site).await?, None, "{name}");
    }
    // One that surely came later needs no question.
    let asked = http.requests().len();
    deliver(&app, "new", &push(&site, &site.branch, THIRD, at + 3600)).await;
    assert_eq!(sha_of(&build_of(&site).await?).await?, THIRD);
    assert_eq!(http.requests().len(), asked);
    Ok(())
}

#[laravel::test]
async fn a_build_that_a_person_asked_for_keeps_its_commit(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    fails(&remote, &hub, &build).await?;
    let release = Release::find_or_fail(deploy_of(&build).await?.release_id).await?;
    let again = server_builds::again(&site, &release, Trigger::Manual, Actor::User(&user), Help::Nothing);
    Box::pin(again).await?;
    let build = build_of(&site).await?;

    deliver(&app, "p-1", &push(&site, &site.branch, SECOND, 200)).await;
    assert_eq!(sha_of(&found(&build).await?).await?, FIRST);
    assert_eq!(waits(&site).await?.as_deref(), Some(SECOND));
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let build = found(&build).await?;
    assert_eq!(
        (build.state, sha_of(&build).await?.as_str()),
        (BuildState::Running, FIRST)
    );
    // The push has its turn after it.
    fails(&remote, &hub, &build).await?;
    let next = build_of(&site).await?;
    assert_eq!(sha_of(&next).await?, SECOND);
    assert_eq!(deploy_of(&next).await?.trigger, Trigger::Push);
    Ok(())
}

/// With real transactions: two workers prepare the same build, and GitHub answers only one of them.
#[laravel::test(app = app_that_loses_answers)]
async fn a_worker_that_comes_late_never_ends_the_build_of_another(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let build = queued(&site, FIRST).await?;
    let first = server_that_builds();
    let mut second = server_that_builds();
    let paused = second.pause("agent.version");
    code(&http);
    let faster = async {
        paused.started.notified().await;
        let next = server_builds::advance(&first, &hub, build.id).await;
        http.fail("timed out");
        paused.resume.notify_one();
        next
    };
    let (late, next) = tokio::join!(
        Box::pin(server_builds::advance(&second, &hub, build.id)),
        Box::pin(faster)
    );
    assert_eq!(next?, Next::Ask);
    late?;
    let build = found(&build).await?;
    assert_eq!((build.state, build.problem.is_none()), (BuildState::Running, true));
    assert_eq!(deploy_of(&build).await?.status, DeploymentStatus::Running);
    Ok(())
}

#[laravel::test]
async fn a_push_that_waits_for_github_holds_up_nobody_and_ends_after_two_hours(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let mut other = shop(&team).await?;
    update!(other {
        server_id: site.server_id
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    deliver(&app, "a-1", &push(&site, &site.branch, FIRST, 100)).await;
    let unsure = build_of(&site).await?;
    http.fail("timed out");
    deliver(&app, "a-2", &push(&site, &site.branch, SECOND, 100)).await;
    let build = queued(&other, FIRST).await?;
    http.fail("timed out");
    assert_eq!(server_builds::advance(&remote, &hub, unsure.id).await?, Next::Later);
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(found(&build).await?.state, BuildState::Running);
    fails(&remote, &hub, &build).await?;

    let reason = "GitHub did not say for two hours which commit of main is the newest, so nothing was built.";
    let ended = async |build: &SiteBuild| -> laravel::Result<()> {
        let build = found(build).await?;
        assert_eq!(build.state, BuildState::Failed);
        let text = &build.problem.as_ref().unwrap().text;
        assert!(text.starts_with(reason), "{text}");
        let deployment = deploy_of(&build).await?;
        assert_eq!(deployment.status, DeploymentStatus::Failed);
        assert!(deployment.told_at.is_some());
        assert_eq!(waits(&site).await?, None);
        Ok(())
    };
    app.travel(119.minutes());
    http.fail("timed out");
    server_builds::begin(site.id).await?;
    assert_eq!(found(&unsure).await?.state, BuildState::Waiting);
    app.travel(2.minutes());
    http.fail("timed out");
    server_builds::begin(site.id).await?;
    ended(&unsure).await?;

    // Without a build that waits, the push gets a deploy that says it.
    http.fail("timed out");
    deliver(&app, "a-3", &push(&site, &site.branch, FIRST, 100)).await;
    assert_eq!(build_of(&site).await?.id, unsure.id);
    app.travel(121.minutes());
    http.fail("timed out");
    server_builds::move_along().await?;
    let last = build_of(&site).await?;
    assert_ne!(last.id, unsure.id);
    assert_eq!(sha_of(&last).await?, FIRST);
    ended(&last).await?;
    assert_eq!(count(&remote, "build.start"), 1);
    Ok(())
}

/// With real transactions: each looks first and begins later, and the other one begins in between.
#[laravel::test(app = app_that_loses_answers)]
async fn a_build_and_a_change_of_composer_never_begin_together(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut composer = composer_on(site.server_id).await?;
    // Other tests use this database at the same time.
    let id = composer.id;
    let mine = || ServerComposer::query().filter(ServerComposer::id.eq(id));
    let build = queued(&site, FIRST).await?;

    // The change has looked, and then the build begins.
    update!(composer {
        changing: Some("newest")
    })
    .await?;
    let mut changes = server_that_builds();
    let paused = changes.pause("agent.version");
    let builds = server_that_builds();
    let faster = async {
        paused.started.notified().await;
        // The build had looked before anybody asked for the change.
        update!(mine() { changing: None::<String> }).await?;
        code(&http);
        let next = server_builds::advance(&builds, &hub, build.id).await;
        update!(mine() { changing: Some("newest") }).await?;
        paused.resume.notify_one();
        next
    };
    let change = Box::pin(server_composers::advance(&changes, site.server_id));
    let (change, next) = tokio::join!(change, Box::pin(faster));
    assert_eq!(next?, Next::Ask);
    change?;
    assert_eq!((count(&builds, "build.start"), count(&changes, "build.start")), (1, 0));
    let row = ServerComposer::find_or_fail(composer.id).await?;
    assert_eq!((row.changing.as_deref(), row.job_id), (Some("newest"), None));

    // The other way round.
    fails(&builds, &hub, &build).await?;
    update!(mine() { changing: None::<String> }).await?;
    let build = queued(&site, SECOND).await?;
    let mut builds = server_that_builds();
    let paused = builds.pause("agent.version");
    let changes = server_that_builds();
    code(&http);
    let faster = async {
        paused.started.notified().await;
        update!(mine() { changing: Some("newest") }).await?;
        let next = server_composers::advance(&changes, site.server_id).await;
        paused.resume.notify_one();
        next
    };
    let (next, change) = tokio::join!(
        Box::pin(server_builds::advance(&builds, &hub, build.id)),
        Box::pin(faster)
    );
    assert_eq!(change?, Next::Ask);
    next?;
    assert_eq!((count(&builds, "build.start"), count(&changes, "build.start")), (0, 1));
    assert_eq!(found(&build).await?.state, BuildState::Waiting);
    Ok(())
}

#[laravel::test]
async fn a_change_of_composer_waits_while_the_server_is_busy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let remote = server_that_builds();
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    composer_on(server.id).await?;
    let url = format!("/servers/{}/composer", server.public_id);
    let wanted = json!({ "version": "newest" });
    app.put(&url).acting_as(&user).json(wanted).await.assert_redirect();
    now(&remote.runner, [("build.start", busy())]);
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Later);
    let row = server_composers::of(server.id).await?.unwrap();
    assert_eq!((row.changing.as_deref(), row.job_id), (Some("newest"), None));

    app.travel(121.minutes());
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Over);
    let row = server_composers::of(server.id).await?.unwrap();
    assert_eq!(row.changing, None);
    assert!(row.error.unwrap().contains("busy"));
    Ok(())
}

/// The agent makes folders and a user before it writes that it has the job.
#[laravel::test]
async fn a_start_without_an_answer_keeps_its_number_for_three_minutes(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let lost = || [("build.start", FakeResponse::exit(255)), ("build.status", unknown())];

    let build = queued(&site, FIRST).await?;
    code(&http);
    now(&remote.runner, lost());
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let sent = found(&build).await?;
    assert_eq!((sent.state, sent.job_id.is_some()), (BuildState::Running, true));
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    // It had begun there.
    now(&remote.runner, []);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(found(&build).await?.job_id, sent.job_id);
    fails(&remote, &hub, &build).await?;

    // It never came.
    let build = queued(&site, SECOND).await?;
    code(&http);
    now(&remote.runner, lost());
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    app.travel(4.minutes());
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(found(&build).await?.state, BuildState::Failed);
    assert_eq!(count(&remote, "build.start"), 2);

    // The same for Composer.
    let mut composer = composer_on(site.server_id).await?;
    update!(composer {
        changing: Some("newest")
    })
    .await?;
    assert_eq!(server_composers::advance(&remote, site.server_id).await?, Next::Ask);
    let row = ServerComposer::find_or_fail(composer.id).await?;
    assert_eq!((row.changing.is_some(), row.job_id.is_some()), (true, true));

    // A server that says no is believed at once.
    update!(composer {
        changing: None::<String>,
        job_id: None
    })
    .await?;
    let build = queued(&site, THIRD).await?;
    code(&http);
    let no = FakeResponse::exit(1).stderr("The disk is read-only.");
    now(&remote.runner, [("build.start", no), ("build.status", unknown())]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(found(&build).await?.state, BuildState::Failed);
    Ok(())
}

/// The first `lost` questions for the log get no answer.
fn log_after(runner: &FakeRunner, lost: usize, state: &str, more: Value) {
    runner.forget_answers();
    let asked = Arc::new(AtomicUsize::new(0));
    runner
        .on(
            move |command| command.key == "build.log" && asked.fetch_add(1, Ordering::SeqCst) < lost,
            FakeResponse::exit(255),
        )
        .on_key(
            "build.log",
            FakeResponse::ok().stdout(
                json!({ "next": 9, "more": false, "lines": [{ "step": "preparing_app", "text": "Class not found" }] })
                    .to_string(),
            ),
        )
        .on_key("build.status", answer(state, "preparing_app", more))
        .on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
        );
}

#[laravel::test]
async fn the_end_of_a_log_is_read_again_and_a_missing_one_is_told(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let output = async |build: &SiteBuild, key: &str| {
        DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.eq(build.deployment_id) & DeploymentStep::key.eq(key))
            .first_or_fail()
            .await
            .map(|step| step.output)
    };
    let missing = "The end of the log is missing.";
    for (sha, lost) in [(FIRST, 2), (SECOND, 99)] {
        let build = queued(&site, sha).await?;
        code(&http);
        server_builds::advance(&remote, &hub, build.id).await?;
        let failed = json!({ "problem": "build_command_failed" });
        log_after(&remote.runner, lost, "failed", failed);
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
        let read = output(&build, "build_prepare").await?;
        let text = found(&build).await?.problem.as_ref().unwrap().text.clone();
        assert_eq!(read.contains("Class not found"), lost == 2, "{read}");
        assert_eq!(text.ends_with(missing), lost == 99, "{text}");
        now(&remote.runner, []);
    }

    // A good build goes live also without it.
    let build = queued(&site, THIRD).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let made = json!({ "build": { "release": { "sha256": "ab".repeat(32), "bytes": 5_000_000 } } });
    log_after(&remote.runner, 99, "succeeded", made);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(found(&build).await?.state, BuildState::Built);
    assert!(output(&build, "build_pack").await?.contains(missing));
    Ok(())
}

/// Only who may change the commands reads them, and an agent or the shell can repeat them.
#[laravel::test]
async fn the_log_never_repeats_an_own_command(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let own = "composer config http-basic.packages.example ada private-word-9";
    update!(site {
        build_commands: Some(BuildCommands {
            install: Some(format!("{own}\n  npm run make  ")),
            ..Default::default()
        })
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    // The deploy keeps what it began with.
    update!(site {
        build_commands: None::<BuildCommands>
    })
    .await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let said = [
        format!("$ {own}"),
        "$   npm run make".to_owned(),
        format!("bash: line 1: `{own}'"),
        "Discovering packages".to_owned(),
    ];
    let lines: Vec<_> = said
        .iter()
        .map(|text| json!({ "step": "preparing_app", "text": text }))
        .collect();
    let log = FakeResponse::ok().stdout(json!({ "next": 9, "more": false, "lines": lines }).to_string());
    now(&remote.runner, [("build.log", log)]);
    server_builds::advance(&remote, &hub, build.id).await?;
    let deployment = deploy_of(&build).await?;
    let saved = deployment.steps().get().await?;
    let saved: String = saved.into_iter().map(|step| step.output).collect();
    assert!(saved.contains("Discovering packages"), "{saved}");
    assert!(
        !saved.contains("private-word-9") && !saved.contains("npm run make"),
        "{saved}"
    );
    let url = format!("/deployments/{}", deployment.public_id);
    let shown = props(&app, &user, &url).await.to_string();
    assert!(!shown.contains("private-word-9"));
    Ok(())
}

#[laravel::test]
async fn deploy_now_says_when_it_builds_the_live_commit_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let (_, http) = github(&app);
    let url = format!("/sites/{}/deploy", site.public_id);
    for (sha, rebuild) in [(live.sha.as_str(), true), (FIRST, false)] {
        head(&http, sha);
        let plan = app.get(&url).acting_as(&user).await.json();
        assert_eq!(
            (&plan["redeploy"], &plan["rebuild"]),
            (&json!(false), &json!(rebuild)),
            "{plan}"
        );
    }

    // The server has removed the live one, or did not say yet that it keeps it. So this builds it again too.
    let mut live = live;
    update!(live {
        built_here: true,
        kept_position: None::<i32>
    })
    .await?;
    let chosen = format!("{url}?release_id={}", live.id);
    let plan = app.get(&chosen).acting_as(&user).await.json();
    assert_eq!(
        (&plan["redeploy"], &plan["rebuild"], &plan["builds_on"]),
        (&json!(false), &json!(true), &json!("server")),
        "{plan}"
    );
    update!(live { kept_position: Some(1) }).await?;
    let plan = app.get(&chosen).acting_as(&user).await.json();
    assert_eq!((&plan["redeploy"], &plan["rebuild"]), (&json!(true), &json!(false)));
    Ok(())
}

#[laravel::test]
async fn a_stopped_build_is_not_among_the_failed_deploys(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team): (User, _) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    fails(&remote, &hub, &build).await?;
    let stopped = queued(&site, SECOND).await?;
    let deployment = deploy_of(&stopped).await?;
    assert_eq!(
        Box::pin(server_builds::stop(&remote, &user, &deployment)).await?,
        Ok(())
    );
    let shown = async |query: &str| -> Vec<String> {
        let page = props(&app, &user, &format!("/deployments{query}")).await;
        let rows = page["deployments"].as_array().unwrap();
        rows.iter().map(|row| row["id"].as_str().unwrap().to_owned()).collect()
    };
    let failed = deploy_of(&build).await?.public_id.to_string();
    assert_eq!(shown("?result=failed").await, std::slice::from_ref(&failed));
    assert_eq!(shown("").await, [deployment.public_id.to_string(), failed]);
    let page = props(&app, &user, &format!("/deployments/{}", deployment.public_id)).await;
    assert_eq!(page["deployment"]["build_stopped"], true);
    assert_eq!(page["cause"], Value::Null);
    let told = AuditLog::query().filter(AuditLog::action.eq("deploy") & AuditLog::result.eq("failed"));
    assert_eq!(told.count().await?, 1);
    assert_eq!(Deployment::query().count().await?, 2);
    Ok(())
}

/// GitHub Actions built the site before, so nobody knows which push its live release came from.
#[laravel::test]
async fn a_push_from_before_the_server_built_the_site_never_brings_old_code_back(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        repository: "acme/shop",
    })
    .await?;
    let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let (_, http) = github(&app);
    app.put(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .json(json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.builds_on, BuildsOn::Server);
    let at = laravel::now().timestamp().as_second();
    for (name, ago) in [("late-1", 600), ("late-2", 30)] {
        head(&http, &live.sha);
        deliver(&app, name, &push(&site, &site.branch, FIRST, at - ago)).await;
        assert_eq!(SiteBuild::query().count().await?, 0, "{name}");
        assert_eq!(waits(&site).await?, None, "{name}");
    }
    let asked = http.requests().len();
    deliver(&app, "new", &push(&site, &site.branch, SECOND, at + 3600)).await;
    assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND);
    assert_eq!(http.requests().len(), asked);
    Ok(())
}

/// GitHub Actions put a newer commit live in between, so what the server built before says nothing about the branch.
#[laravel::test]
async fn a_push_back_to_an_old_build_counts_after_github_built_the_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let old = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, old.id).await?;
    fails(&remote, &hub, &old).await?;
    let live = create!(Release {
        site_id: site.id,
        sha: SECOND,
        message: "A change",
        branch: Some(site.branch.as_str()),
        path: format!("/srv/shop/releases/{SECOND}"),
        github_run_id: Some(9_000_002u64),
        ..
    })
    .await?;
    support::deployed(&site, &live, DeploymentStatus::Succeeded).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        repository: "acme/shop",
        current_release_id: Some(live.id),
    })
    .await?;
    app.put(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .json(json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    let at = laravel::now().timestamp().as_second();

    // One that was held up, and the one that is live.
    for (name, sha, ago) in [("late", FIRST, 60), ("again", SECOND, 30)] {
        let (_, http) = github(&app);
        head(&http, SECOND);
        deliver(&app, name, &push(&site, &site.branch, sha, at - ago)).await;
        assert_eq!(build_of(&site).await?.id, old.id, "{name}");
        assert_eq!(waits(&site).await?, None, "{name}");
    }
    let (_, http) = github(&app);
    head(&http, FIRST);
    deliver(&app, "back", &push(&site, &site.branch, FIRST, at + 60)).await;
    let build = build_of(&site).await?;
    assert_ne!(build.id, old.id);
    assert_eq!(sha_of(&build).await?, FIRST);
    Ok(())
}

/// Nobody knows any more which of the two pushes was the newer one.
#[laravel::test]
async fn a_push_that_waits_ends_with_its_branch_when_github_has_it_no_more(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (_, http) = github(&app);
    deliver(&app, "p-1", &push(&site, &site.branch, FIRST, 100)).await;
    let build = build_of(&site).await?;
    http.fail("timed out");
    deliver(&app, "p-2", &push(&site, &site.branch, SECOND, 100)).await;
    assert_eq!(waits(&site).await?.as_deref(), Some(SECOND));
    no_branch(&http);
    server_builds::begin(site.id).await?;
    assert_eq!(waits(&site).await?, None);
    was_dropped(&build).await?;

    // The branch can come back with the same commit.
    head(&http, FIRST);
    deliver(&app, "p-3", &push(&site, &site.branch, FIRST, 100)).await;
    let again = build_of(&site).await?;
    assert_ne!(again.id, build.id);
    assert_eq!(sha_of(&again).await?, FIRST);
    let deployment = deploy_of(&again).await?;
    Box::pin(server_builds::stop(&server_that_builds(), &user, &deployment))
        .await?
        .unwrap();

    // What a person asked for goes on.
    let release = Release::find_or_fail(deployment.release_id).await?;
    let asked = server_builds::again(&site, &release, Trigger::Manual, Actor::User(&user), Help::Nothing);
    let asked = Box::pin(asked).await?;
    http.fail("timed out");
    deliver(&app, "p-4", &push(&site, &site.branch, SECOND, 100)).await;
    no_branch(&http);
    server_builds::begin(site.id).await?;
    assert_eq!(waits(&site).await?, None);
    let asked = SiteBuild::of(asked.id).await?.unwrap();
    assert_eq!(asked.state, BuildState::Waiting);
    Ok(())
}

/// They can hold a password, and a copy of the database leaves the panel with its backups.
#[laravel::test]
async fn the_database_has_no_command_in_plain_text(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        build_commands: BuildCommands {
            install: Some("composer install --key=private-word-9".to_owned()),
            before_live: Some("php artisan shop:sync --key=private-word-9".to_owned()),
            ..Default::default()
        }
    })
    .await?;
    let build = queued(&site, FIRST).await?;
    let own = deploy_of(&build).await?.build_commands;
    assert!(own.unwrap().install.as_ref().unwrap().contains("private-word-9"));
    let rows = db::query!(
        "SELECT to_jsonb(sites)::text FROM sites UNION ALL SELECT to_jsonb(deployments)::text FROM deployments"
    )
    .select_as::<(String,)>()
    .await?;
    assert_eq!(
        rows.iter()
            .filter(|(row,)| row.contains("build_commands\": \""))
            .count(),
        2
    );
    for (row,) in rows {
        assert!(!row.contains("private-word-9") && !row.contains("shop:sync"), "{row}");
    }
    Ok(())
}

/// The connection is made, and the first question on it fails, as with another key of the host.
#[laravel::test]
async fn an_error_in_the_check_of_the_agent_ends_the_build_and_the_next_one_begins(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let mut other = shop(&team).await?;
    update!(other {
        server_id: site.server_id
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let broken = || [("agent.version", FakeResponse::ok().stdout("x".repeat(20_000_000)))];
    let build = queued(&site, FIRST).await?;
    let next = queued(&other, FIRST).await?;
    now(&remote.runner, broken());
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    let build = found(&build).await?;
    assert_eq!(build.state, BuildState::Failed);
    let text = &build.problem.as_ref().unwrap().text;
    assert!(text.contains("Check the server and try again."), "{text}");
    now(&remote.runner, []);
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Ask);
    fails(&remote, &hub, &next).await?;

    // A change of Composer would hold up every build.
    let mut composer = composer_on(site.server_id).await?;
    update!(composer {
        changing: Some("newest")
    })
    .await?;
    now(&remote.runner, broken());
    assert_eq!(server_composers::advance(&remote, site.server_id).await?, Next::Over);
    let row = ServerComposer::find_or_fail(composer.id).await?;
    assert_eq!(row.changing, None);
    assert!(row.error.unwrap().contains("Check the server and try again."));
    Ok(())
}

/// Another person changes the place while the review is open.
#[laravel::test]
async fn a_reviewed_deploy_never_becomes_another_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let ready = create!(Release {
        site_id: site.id,
        sha: FIRST,
        message: "A change",
        branch: Some(site.branch.as_str()),
        path: format!("/srv/shop/releases/{FIRST}"),
        github_run_id: Some(9_000_001u64),
        ..
    })
    .await?;
    let (_, http) = github(&app);
    let url = format!("/sites/{}/deploy", site.public_id);
    let confirm = async |plan: &Value| {
        let sent = json!({
            "sha": plan["sha"], "live_sha": plan["live_sha"], "live_id": plan["live_id"],
            "release_id": plan["release_id"], "artifact_id": plan["artifact_id"], "builds_on": plan["builds_on"],
            "branch": plan["branch"],
        });
        app.post(&url).acting_as(&user).json(sent).await
    };
    let place = "The branch of this site or the place where it is built changed. Review the deploy again.";
    head(&http, FIRST);
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!(
        (&plan["builds_on"], &plan["live_sha"]),
        (&json!("server"), &json!(live.sha))
    );
    let seen = site.clone();
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let refused = confirm(&plan).await.json();
    assert_eq!(refused["errors"]["deploy"], json!([place]));
    assert_eq!(Deployment::query().count().await?, 0);

    // Also when it changes after the first look.
    let late = server_builds::deploy(&seen, commit(FIRST), Trigger::Manual, Actor::User(&user));
    let error = Box::pin(late).await.unwrap_err();
    assert_eq!(error.to_string(), place);
    crate::support::github_branch(&http, &site.branch, FIRST);
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!(
        (&plan["builds_on"], &plan["release_id"]),
        (&json!("github"), &json!(ready.id))
    );
    // The server built this one and has removed it since, so to have it again it would build.
    let made_here =
        async |yes: bool| update!(Release::query().filter(Release::id.eq(ready.id)) { built_here: yes }).await;
    made_here(true).await?;
    let refused = confirm(&plan).await.json();
    assert_eq!(
        refused["errors"]["deploy"],
        json!(["The build changed. Review the deploy again."])
    );
    assert_eq!(Deployment::query().count().await?, 0);
    made_here(false).await?;
    confirm(&plan).await.assert_redirect();
    assert_eq!(Deployment::query().count().await?, 1);
    queue.assert_not_pushed::<app::jobs::BuildSite>();
    Ok(())
}

/// With real transactions: a worker read the first wish, and by the time it goes on there is a second one.
#[laravel::test(app = app_that_loses_answers)]
async fn a_late_worker_never_takes_the_next_change_of_composer(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    let composer = composer_on(server.id).await?;
    let mine = || ServerComposer::query().filter(ServerComposer::id.eq(composer.id));
    for broken in [false, true] {
        update!(mine() { changing: None::<String> }).await?;
        server_composers::change(&user, &server, Wanted::Newest(None)).await?;
        let mut late = server_that_builds();
        let paused = late.pause("agent.version");
        let meanwhile = async {
            paused.started.notified().await;
            // Another worker did it, and the person wants the version from before.
            update!(mine() { changing: None::<String>, job_id: None::<laravel::str::Uuid> }).await?;
            server_composers::change(&user, &server, Wanted::Before("2.8.12")).await?;
            if broken {
                let answer = FakeResponse::ok().stdout("x".repeat(20_000_000));
                now(&late.runner, [("agent.version", answer)]);
            }
            paused.resume.notify_one();
            Ok::<_, laravel::Error>(())
        };
        let (next, done) = tokio::join!(
            Box::pin(server_composers::advance(&late, server.id)),
            Box::pin(meanwhile)
        );
        done?;
        next?;
        assert_eq!(count(&late, "build.start"), 0);
        let row = ServerComposer::find_or_fail(composer.id).await?;
        assert_eq!(
            (row.changing.as_deref(), row.job_id, row.error),
            (Some("before"), None, None)
        );
    }
    Ok(())
}

/// What each change of Composer asked the server for: the version to stay with, and the newest one.
fn composers_sent(remote: &FakeRemote) -> Vec<(Option<String>, Option<String>)> {
    let sent = remote.runner.history();
    sent.iter()
        .filter(|ran| ran.key == "build.start")
        .filter_map(|ran| {
            let request: JobRequest = serde_json::from_slice(ran.stdin.as_deref().unwrap()).unwrap();
            match request.work {
                JobWork::SetComposer { version, newest } => Some((version, newest)),
                _ => None,
            }
        })
        .collect()
}

#[laravel::test]
async fn a_rollback_that_waits_brings_the_version_that_was_confirmed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    composer_on(server.id).await?;
    let mine = || ServerComposer::query().filter(ServerComposer::server_id.eq(server.id));
    let updates = format!("/servers/{}/updates", server.public_id);

    for (sha, has) in [
        (FIRST, json!({ "now": "2.9.4", "before": "2.9.3" })),
        (SECOND, json!({ "now": "2.9.3" })),
        (THIRD, json!({ "now": "2.8.12", "before": "2.9.3" })),
    ] {
        let remote = server_that_builds();
        update!(mine() { version: "2.9.3", before: Some("2.8.12") }).await?;
        let build = queued(&site, sha).await?;
        code(&http);
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
        server_composers::change(&user, &server, Wanted::Before("2.8.12")).await?;
        assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Later);

        // The build that runs brings other versions.
        let failed = json!({ "problem": "build_command_failed", "composer": has });
        now(
            &remote.runner,
            [("build.status", answer("failed", "preparing_app", failed))],
        );
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
        let row = server_composers::of(server.id).await?.unwrap();
        assert_eq!(
            (json!(row.version), json!(row.before)),
            (has["now"].clone(), has["before"].clone())
        );
        let shown = props(&app, &user, &updates).await["composer"].clone();
        assert_eq!(
            (&shown["changing"], &shown["before"]),
            (&json!("before"), &json!("2.8.12"))
        );

        // Every attempt asks for the same one.
        now(&remote.runner, [("build.start", busy())]);
        assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Later);
        now(&remote.runner, []);
        assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);
        let sent = (Some("2.8.12".to_owned()), None);
        assert_eq!(composers_sent(&remote), [sent.clone(), sent]);

        let done = json!({ "composer": { "now": "2.8.12", "before": has["now"], "chosen": true } });
        now(
            &remote.runner,
            [("build.status", answer("succeeded", "getting_composer", done))],
        );
        assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Over);
        let row = server_composers::of(server.id).await?.unwrap();
        assert_eq!((row.version.as_str(), row.chosen, row.wanted), ("2.8.12", true, None));
    }

    // One from before the panel kept the number.
    update!(mine() { changing: Some("before"), wanted: None::<String> }).await?;
    let remote = server_that_builds();
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Over);
    assert!(composers_sent(&remote).is_empty());
    let row = server_composers::of(server.id).await?.unwrap();
    assert_eq!(row.changing, None);
    assert!(row.error.unwrap().contains("Choose it again"));
    Ok(())
}

#[laravel::test]
async fn an_update_brings_the_version_that_the_page_showed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    composer_on(server.id).await?;
    let ask = async |body: Value| {
        app.put(format!("/servers/{}/composer", server.public_id))
            .acting_as(&user)
            .json(body)
            .await
    };
    let updates = format!("/servers/{}/updates", server.public_id);
    let page = async || props(&app, &user, &updates).await["composer"].clone();

    for bad in ["3.0.0", "2.10", "newest", "2.9.4/../x"] {
        ask(json!({ "version": "newest", "shown": bad }))
            .await
            .assert_invalid(&["composer"]);
    }
    ask(json!({ "version": "newest", "shown": "2.9.4" }))
        .await
        .assert_redirect();
    // The panel hears of the next one while the change waits.
    let list = json!({ "stable": [{ "version": "2.9.6" }] });
    let _http = client::fake().with("https://getcomposer.org/versions", list);
    server_composers::move_along().await?;
    let shown = page().await;
    assert_eq!(
        (&shown["changing"], &shown["newest"]),
        (&json!("newest"), &json!("2.9.4"))
    );

    // Every attempt asks for the same one.
    let remote = server_that_builds();
    now(&remote.runner, [("build.start", busy())]);
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Later);
    now(&remote.runner, []);
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);
    let sent = (None, Some("2.9.4".to_owned()));
    assert_eq!(composers_sent(&remote), [sent.clone(), sent]);

    // A build brought a newer one before that. The page never offers an older one than what is there.
    update!(ServerComposer::query().filter(ServerComposer::server_id.eq(server.id)) { version: "2.9.5" }).await?;
    assert_eq!(page().await["newest"], "2.9.5");
    let done = json!({ "composer": { "now": "2.9.5", "before": "2.9.3" } });
    now(
        &remote.runner,
        [("build.status", answer("succeeded", "getting_composer", done))],
    );
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Over);
    let shown = page().await;
    assert_eq!((&shown["changing"], &shown["newest"]), (&Value::Null, &json!("2.9.6")));

    // The page did not know the newest, so the server asks for it.
    ask(json!({ "version": "newest" })).await.assert_redirect();
    let remote = server_that_builds();
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);
    assert_eq!(composers_sent(&remote), [(None, None)]);
    Ok(())
}

/// With real transactions: a worker has the last answer of a change, and by then another change has ended too.
#[laravel::test(app = app_that_loses_answers)]
async fn a_late_answer_never_hides_the_composer_of_the_next_change(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let mut composer = composer_on(site.server_id).await?;
    update!(composer {
        changing: Some("before"),
        wanted: Some("2.8.12"),
        job_id: Some(laravel::str::uuid7()),
        asked_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let id = composer.id;
    let mut late = server_that_builds();
    let paused = late.pause("build.status");
    let done = json!({ "composer": { "now": "2.8.12", "before": "2.9.3", "chosen": true } });
    now(
        &late.runner,
        [("build.status", answer("succeeded", "getting_composer", done))],
    );
    let meanwhile = async {
        paused.started.notified().await;
        let mine = ServerComposer::query().filter(ServerComposer::id.eq(id));
        update!(mine {
            changing: None::<String>,
            wanted: None::<String>,
            job_id: None::<laravel::str::Uuid>,
            version: "2.9.4"
        })
        .await?;
        paused.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (next, changed) = tokio::join!(
        Box::pin(server_composers::advance(&late, site.server_id)),
        Box::pin(meanwhile)
    );
    changed?;
    assert_eq!(next?, Next::Over);
    let row = ServerComposer::find_or_fail(id).await?;
    assert_eq!((row.version.as_str(), row.chosen), ("2.9.4", false));
    Ok(())
}

/// It was packed a moment before, and nothing else would ever take it from the disk.
#[laravel::test]
async fn a_build_that_is_stopped_after_packing_leaves_no_release(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let made = || json!({ "build": { "release": { "sha256": "ab".repeat(32), "bytes": 5_000_000 } } });
    for (sha, state, dropped) in [(FIRST, "succeeded", 1), (SECOND, "stopped", 1)] {
        let build = queued(&site, sha).await?;
        code(&http);
        server_builds::advance(&remote, &hub, build.id).await?;
        let more = if state == "succeeded" { made() } else { json!({}) };
        now(&remote.runner, [("build.stop", answer(state, "packing_release", more))]);
        let deployment = deploy_of(&build).await?;
        assert_eq!(
            Box::pin(server_builds::stop(&remote, &user, &deployment)).await?,
            Ok(())
        );
        now(&remote.runner, []);
        let build = found(&build).await?;
        assert_eq!(build.state, BuildState::Stopped);
        assert_eq!(count(&remote, "build.drop"), dropped, "{state}");
        if state == "succeeded" {
            let job = build.job_id.unwrap().to_string();
            let ran = remote.runner.history();
            assert!(
                ran.iter()
                    .any(|ran| ran.key == "build.drop" && ran.script.contains(&job))
            );
        }
    }
    Ok(())
}
