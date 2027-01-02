//! What happens when something changes between two steps of a build on the server.

use app::actions::deployments::Actor;
use app::actions::{deployments, recovery, server_builds};
use app::jobs::{BuildSite, RunDeployment};
use app::models::{
    AuditLog, BuildCommands, BuildState, BuildsOn, Deployment, DeploymentStatus, DeploymentStep, NextPush, Release,
    Site, SiteBuild, StepStatus, Trigger, User,
};
use app::services::jobs::Next;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use sokmo_engine::FakeResponse;

use crate::server_builds::{
    FIRST, SECOND, answer, build_of, code, count, deliver, deploy_of, github, head, now, on_agent, props, push, queued,
    server_that_builds, sha_of, shop, team,
};
use crate::support::lost_answers::{app_that_loses_answers, ready};
use crate::support::{self, FakeRemote};

fn commit(sha: &str) -> NextPush {
    NextPush {
        sha: sha.to_owned(),
        message: "A change".to_owned(),
        unsure_since: None,
    }
}

fn commands(before_live: &str) -> Option<BuildCommands> {
    Some(BuildCommands {
        install: Some(format!("{before_live} --install")),
        before_live: Some(before_live.to_owned()),
        after_live: None,
        ..BuildCommands::default()
    })
}

/// As after a build that failed.
async fn ended(build: &SiteBuild) -> laravel::Result<()> {
    let mut deployment = deploy_of(build).await?;
    update!(deployment {
        status: DeploymentStatus::Failed,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let mut build = SiteBuild::find_or_fail(build.id).await?;
    update!(build {
        state: BuildState::Failed,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await
}

async fn step(deployment_id: u64, key: &str) -> laravel::Result<DeploymentStep> {
    DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.eq(deployment_id) & DeploymentStep::key.eq(key))
        .first_or_fail()
        .await
}

/// Lets the server finish the build, and answers for the deploy after it.
async fn make(remote: &FakeRemote, hub: &app::services::github::GitHub, build: &SiteBuild) -> laravel::Result<()> {
    let made = json!({ "build": { "release": { "sha256": "ab".repeat(32), "bytes": 5_000_000 } } });
    now(
        &remote.runner,
        [("build.status", answer("succeeded", "packing_release", made))],
    );
    assert_eq!(server_builds::advance(remote, hub, build.id).await?, Next::Over);
    let trial = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}"#;
    now(
        &remote.runner,
        [
            ("deploy.try_release", FakeResponse::ok().stdout(trial)),
            ("site.answer", FakeResponse::ok().stdout("200")),
        ],
    );
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_waited_long_after_its_build_is_not_lost(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    make(&remote, &hub, &build).await?;
    let folder = Release::find_or_fail(site.current_release_id.unwrap()).await?.folder();
    support::switch_from(&remote.runner, &folder);
    remote.install(&app);

    // The queue was busy for three hours.
    app.travel_to(laravel::now().plus(3.hours()));
    let begun = laravel::now().timestamp();
    app.job(RunDeployment {
        deployment: deploy_of(&build).await?,
    })
    .await
    .assert_succeeded();
    let mut deployment = deploy_of(&build).await?;
    assert_eq!(deployment.status, DeploymentStatus::Succeeded);
    assert!(deployment.started_at.unwrap() < begun);
    // As it was in the middle of that.
    update!(deployment {
        status: DeploymentStatus::Running,
        finished_at: None,
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
    app.travel((recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes());
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    Ok(())
}

#[laravel::test]
async fn of_two_pushes_in_one_second_the_branch_says_which_is_newer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let (_, http) = github(&app);
    for (first, then) in [(FIRST, SECOND), (SECOND, FIRST)] {
        let site = shop(&team).await?;
        let name = site.public_id;
        deliver(&app, &format!("a-{name}"), &push(&site, &site.branch, first, 100))
            .await
            .assert_status(202);
        head(&http, SECOND);
        deliver(&app, &format!("b-{name}"), &push(&site, &site.branch, then, 100)).await;
        assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND, "{first} came first");
    }

    // The same for one that waits until a build has ended.
    let site = shop(&team).await?;
    let mut build = queued(&site, &"3".repeat(40)).await?;
    update!(build {
        state: BuildState::Running,
        job_id: Some(laravel::str::uuid7()),
    })
    .await?;
    deliver(&app, "c-1", &push(&site, &site.branch, SECOND, 100)).await;
    head(&http, SECOND);
    deliver(&app, "c-2", &push(&site, &site.branch, FIRST, 100)).await;
    assert_eq!(Site::find_or_fail(site.id).await?.next_push.unwrap().sha, SECOND);

    // GitHub does not say it: neither is built, and neither is lost. A later minute asks again.
    ended(&build).await?;
    http.fail("timed out");
    deliver(&app, "c-3", &push(&site, &site.branch, FIRST, 100)).await;
    http.fail("timed out");
    server_builds::begin(site.id).await?;
    assert_eq!(build_of(&site).await?.id, build.id);
    head(&http, SECOND);
    server_builds::move_along().await?;
    assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND);
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());

    // The older one comes again when the newer one is built already.
    head(&http, SECOND);
    deliver(&app, "c-4", &push(&site, &site.branch, FIRST, 100)).await;
    assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND);
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    Ok(())
}

/// The branch was set back to what is live, and the messages of GitHub say only that both came in one second.
#[laravel::test]
async fn a_push_back_to_the_live_commit_is_not_lost_behind_the_one_it_took_back(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    for runs in [false, true] {
        let site = shop(&team).await?;
        let live = Release::find_or_fail(site.current_release_id.unwrap()).await?.sha;
        let name = site.public_id;
        deliver(&app, &format!("a-{name}"), &push(&site, &site.branch, FIRST, 100))
            .await
            .assert_status(202);
        let build = build_of(&site).await?;
        if runs {
            code(&http);
            assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
        }
        head(&http, &live);
        deliver(&app, &format!("b-{name}"), &push(&site, &site.branch, &live, 100)).await;
        let waits = Site::find_or_fail(site.id).await?.next_push;
        if runs {
            // It goes on, and what the branch has comes after it.
            assert_eq!(sha_of(&build).await?, FIRST);
            assert_eq!(waits.map(|push| push.sha.clone()), Some(live.clone()));
            let failed = answer("failed", "getting_code", json!({ "problem": "code_failed" }));
            now(&remote.runner, [("build.status", failed)]);
            assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
            now(&remote.runner, []);
        } else {
            assert!(waits.is_none());
        }
        assert_eq!(sha_of(&build_of(&site).await?).await?, live, "runs: {runs}");

        // Nothing is on its way, so nothing has to be built again.
        let mut last = build_of(&site).await?;
        ended(&last).await?;
        last = SiteBuild::find_or_fail(last.id).await?;
        let mut other = Release::find_or_fail(deploy_of(&last).await?.release_id).await?;
        update!(other { sha: SECOND }).await?;
        head(&http, &live);
        deliver(&app, &format!("c-{name}"), &push(&site, &site.branch, &live, 100)).await;
        assert_eq!(build_of(&site).await?.id, last.id);
        assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    }
    Ok(())
}

/// The server built this commit, and it went live.
pub(super) async fn serves(site: &Site, sha: &str) -> laravel::Result<Release> {
    let mut build = queued(site, sha).await?;
    went_live(&build).await?;
    update!(build {
        state: BuildState::Built,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let mut release = Release::find_or_fail(deploy_of(&build).await?.release_id).await?;
    update!(release { kept_position: Some(1) }).await?;
    Ok(release)
}

async fn went_live(build: &SiteBuild) -> laravel::Result<()> {
    ends(&deploy_of(build).await?, DeploymentStatus::Succeeded).await
}

/// The end of a deploy, as its job saves it.
pub(super) async fn ends(deployment: &Deployment, status: DeploymentStatus) -> laravel::Result<()> {
    let mut deployment = Deployment::find_or_fail(deployment.id).await?;
    update!(deployment {
        status,
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    if status == DeploymentStatus::Succeeded {
        update!(Site::query().filter(Site::id.eq(deployment.site_id)) {
            current_release_id: Some(deployment.release_id)
        })
        .await?;
    }
    Ok(())
}

/// Somebody puts a release live that is there already, in one of the two ways.
pub(super) async fn by_hand(site: &Site, release: &Release, user: &User, back: bool) -> laravel::Result<Deployment> {
    let site = Site::find_or_fail(site.id).await?;
    let actor = Actor::User(user);
    if back {
        return Box::pin(deployments::rollback(&site, release, actor)).await;
    }
    Box::pin(deployments::deploy(&site, release, Trigger::Manual, actor)).await
}

/// The branch leaves the live commit and comes back to it, while an older release takes its place.
#[laravel::test]
async fn a_push_back_to_the_commit_that_a_deploy_by_hand_replaces_is_built_after_it(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    // GitHub knows the newest commit at once, a moment later, or only when the deploy has ended.
    for (back, github_says) in [
        (false, "at once"),
        (true, "at once"),
        (true, "a moment later"),
        (false, "after the deploy"),
        (true, "after the deploy"),
    ] {
        let case = format!("back: {back}, {github_says}");
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        serves(&site, FIRST).await?;
        let last = build_of(&site).await?;
        let deployment = by_hand(&site, &older, &user, back).await?;

        let (_, http) = github(&app);
        let at = laravel::now().timestamp().as_second() + 2;
        match github_says {
            "at once" => http_heads(&http, &[FIRST]),
            "a moment later" => http_heads(&http, &[SECOND, FIRST]),
            _ => {
                http.fail("timed out");
                http.fail("timed out");
            }
        }
        for sha in [SECOND, FIRST] {
            let body = push(&site, &site.branch, sha, at);
            deliver(&app, &format!("{sha}-{}", site.public_id), &body)
                .await
                .assert_successful();
        }
        assert_eq!(build_of(&site).await?.id, last.id, "{case}");
        let waits = Site::find_or_fail(site.id).await?.next_push;
        assert_eq!(waits.map(|push| push.sha.clone()).as_deref(), Some(FIRST), "{case}");

        ends(&deployment, DeploymentStatus::Succeeded).await?;
        if github_says == "after the deploy" {
            let (_, http) = github(&app);
            http_heads(&http, &[FIRST]);
        }
        server_builds::begin(site.id).await?;
        let next = build_of(&site).await?;
        assert_ne!(next.id, last.id, "{case}");
        assert_eq!(sha_of(&next).await?, FIRST, "{case}");
        assert_eq!(deploy_of(&next).await?.trigger, Trigger::Push);
    }
    Ok(())
}

fn http_heads(http: &sokmo_github::FakeHttpClient, heads: &[&str]) {
    for sha in heads {
        head(http, sha);
    }
}

/// GitHub's messages can come late or twice, and the person decided after those pushes.
#[laravel::test]
async fn a_late_or_repeated_message_never_undoes_a_deploy_by_hand(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for (back, over) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("back: {back}, over: {over}");
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        let (_, http) = github(&app);
        // Deploy now read the branch, and the messages about its pushes did not come yet.
        let mut row = Site::find_or_fail(site.id).await?;
        update!(row {
            head_read_at: Some(laravel::now().timestamp())
        })
        .await?;
        serves(&site, SECOND).await?;
        let last = build_of(&site).await?;
        let at = laravel::now().timestamp().as_second();
        let deployment = by_hand(&site, &older, &user, back).await?;
        if over {
            ends(&deployment, DeploymentStatus::Succeeded).await?;
        }
        for (n, (sha, ago)) in [(FIRST, 40), (SECOND, 20), (SECOND, 20), (FIRST, 40)]
            .into_iter()
            .enumerate()
        {
            head(&http, SECOND);
            let body = push(&site, &site.branch, sha, at - ago);
            deliver(&app, &format!("{n}-{}", site.public_id), &body).await;
            server_builds::begin(site.id).await?;
            assert_eq!(build_of(&site).await?.id, last.id, "{case}, {n}");
            assert!(Site::find_or_fail(site.id).await?.next_push.is_none(), "{case}, {n}");
        }
    }
    Ok(())
}

/// The branch went back to the live commit after a build that failed, and then the person left that commit.
#[laravel::test]
async fn a_late_push_of_the_commit_that_was_left_is_not_built_after_a_failed_build(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for (back, over) in [(true, true), (true, false), (false, true)] {
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        serves(&site, FIRST).await?;
        let failed = queued(&site, SECOND).await?;
        ended(&failed).await?;
        // The branch was read a moment ago, so GitHub is asked about each push.
        let mut row = Site::find_or_fail(site.id).await?;
        update!(row {
            head_read_at: Some(laravel::now().timestamp())
        })
        .await?;
        let at = laravel::now().timestamp().as_second();
        let deployment = by_hand(&site, &older, &user, back).await?;
        if over {
            ends(&deployment, DeploymentStatus::Succeeded).await?;
        }
        let (_, http) = github(&app);
        head(&http, FIRST);
        let body = push(&site, &site.branch, FIRST, at - 20);
        deliver(&app, &format!("late-{}", site.public_id), &body).await;
        assert_eq!(build_of(&site).await?.id, failed.id, "back: {back}, over: {over}");
        assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    }
    Ok(())
}

/// The server builds this site for a long time, and nobody read the branch in the last hour.
#[laravel::test]
async fn a_late_push_from_before_a_deploy_by_hand_builds_only_new_code(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    // The branch went on after the push whose message is late, and the site had neither of the two.
    let (late, newest) = ("3".repeat(40), "4".repeat(40));
    for (pushed, on_branch, back, builds) in [
        (FIRST, FIRST, false, false),
        (FIRST, FIRST, true, false),
        (late.as_str(), newest.as_str(), false, true),
        (late.as_str(), newest.as_str(), true, true),
    ] {
        let case = format!("{pushed} back: {back}");
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        serves(&site, FIRST).await?;
        let failed = queued(&site, SECOND).await?;
        ended(&failed).await?;
        let mut row = Site::find_or_fail(site.id).await?;
        update!(row {
            head_read_at: Some(laravel::now().minus(1.hour()).timestamp())
        })
        .await?;
        let at = laravel::now().timestamp().as_second();
        let deployment = by_hand(&site, &older, &user, back).await?;
        ends(&deployment, DeploymentStatus::Succeeded).await?;

        // The message about the newest commit is late too, and comes after the other one.
        let (_, http) = github(&app);
        for (n, sha, ago) in [(1, pushed, 20), (2, on_branch, 10)] {
            head(&http, on_branch);
            let body = push(&site, &site.branch, sha, at - ago);
            deliver(&app, &format!("late-{n}-{}", site.public_id), &body).await;
            let last = build_of(&site).await?;
            assert_eq!(
                sha_of(&last).await?,
                if builds { on_branch } else { SECOND },
                "{case}, {n}"
            );
            let new = SiteBuild::query().filter(SiteBuild::site_id.eq(site.id) & SiteBuild::id.gt(failed.id));
            assert_eq!(new.count().await?, u64::from(builds), "{case}, {n}");
            assert!(Site::find_or_fail(site.id).await?.next_push.is_none(), "{case}, {n}");
        }
    }
    Ok(())
}

/// The branch goes to the live commit and back to the one that the rollback left, in one second of GitHub.
#[laravel::test]
async fn the_second_of_two_pushes_in_one_second_after_a_rollback_is_built(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
    serves(&site, FIRST).await?;
    let last = build_of(&site).await?;
    let first_push = laravel::now().timestamp().as_second() - 60;
    let mut row = Site::find_or_fail(site.id).await?;
    update!(row {
        pushed_at: Some(first_push)
    })
    .await?;
    let deployment = by_hand(&site, &older, &user, true).await?;
    ends(&deployment, DeploymentStatus::Succeeded).await?;

    // The message about its first push, once more.
    let (_, http) = github(&app);
    head(&http, FIRST);
    deliver(&app, "again", &push(&site, &site.branch, FIRST, first_push)).await;
    assert_eq!(build_of(&site).await?.id, last.id);
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());

    app.travel(1.minute());
    let at = laravel::now().timestamp().as_second();
    for (name, sha) in [
        ("to the live one", older.sha.as_str()),
        ("back", FIRST),
        ("back again", FIRST),
    ] {
        let (_, http) = github(&app);
        head(&http, sha);
        deliver(&app, name, &push(&site, &site.branch, sha, at)).await;
        let builds = SiteBuild::query()
            .filter(SiteBuild::site_id.eq(site.id))
            .count()
            .await?;
        assert_eq!(builds, if sha == FIRST { 2 } else { 1 }, "{name}");
    }
    assert_eq!(sha_of(&build_of(&site).await?).await?, FIRST);
    Ok(())
}

/// GitHub built the newer commit. A server problem made its deploy fail, but it stayed live, and then somebody left it.
#[laravel::test(app = support::single_health_attempt)]
async fn a_late_push_does_not_undo_a_rollback_from_a_release_that_failed_and_was_live(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        repository: "acme/shop",
    })
    .await?;
    let newer = create!(Release {
        site_id: site.id,
        sha: SECOND,
        message: "A change",
        branch: Some(site.branch.as_str()),
        path: format!("/srv/shop/releases/{SECOND}"),
        github_run_id: Some(9_000_002_u64),
        github_installation_id: Some(77_u64),
        ..
    })
    .await?;
    support::fails_and_stays_live(&app, &site, &newer).await?;
    on_agent(site.server_id, "0.17.0").await?;
    let deployment = by_hand(&site, &older, &user, true).await?;
    ends(&deployment, DeploymentStatus::Succeeded).await?;
    app.put(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .json(json!({ "builds_on": "server" }))
        .await
        .assert_redirect();

    let at = laravel::now().timestamp().as_second();
    let (_, http) = github(&app);
    head(&http, SECOND);
    deliver(&app, "late", &push(&site, &site.branch, SECOND, at - 30)).await;
    let builds = SiteBuild::query().filter(SiteBuild::site_id.eq(site.id));
    assert_eq!(builds.count().await?, 0);
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());

    // New code comes after that.
    let (_, http) = github(&app);
    head(&http, FIRST);
    deliver(&app, "new", &push(&site, &site.branch, FIRST, at + 60)).await;
    assert_eq!(sha_of(&build_of(&site).await?).await?, FIRST);
    Ok(())
}

/// The deploy of GitHub's build failed before it went live, so the site never had this commit.
#[laravel::test]
async fn a_push_of_a_commit_that_github_could_not_put_live_is_built(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &live, DeploymentStatus::Succeeded).await?;
    let failed = create!(Release {
        site_id: site.id,
        sha: SECOND,
        message: "A change",
        branch: Some(site.branch.as_str()),
        path: format!("/srv/shop/releases/{SECOND}"),
        github_run_id: Some(9_000_002_u64),
        ..
    })
    .await?;
    support::deployed(&site, &failed, DeploymentStatus::Failed).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        repository: "acme/shop",
    })
    .await?;
    app.put(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .json(json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    let (_, http) = github(&app);
    head(&http, SECOND);
    let at = laravel::now().timestamp().as_second() + 60;
    deliver(&app, "p-1", &push(&site, &site.branch, SECOND, at)).await;
    let build = SiteBuild::first_where(SiteBuild::site_id.eq(site.id)).await?;
    assert_eq!(sha_of(&build.unwrap()).await?, SECOND);
    Ok(())
}

/// Nobody has seen this commit on the site, so it is no code that the person left.
#[laravel::test]
async fn new_code_whose_message_comes_after_a_deploy_by_hand_is_built(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
    serves(&site, FIRST).await?;
    let at = laravel::now().timestamp().as_second();
    let deployment = by_hand(&site, &older, &user, true).await?;
    ends(&deployment, DeploymentStatus::Succeeded).await?;
    let (_, http) = github(&app);
    head(&http, SECOND);
    deliver(&app, "late", &push(&site, &site.branch, SECOND, at - 20)).await;
    assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND);
    Ok(())
}

/// The branch goes to the release that somebody puts live at that moment.
#[laravel::test]
async fn a_push_of_the_release_that_goes_live_by_hand_is_built_only_when_that_fails(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for status in [DeploymentStatus::Succeeded, DeploymentStatus::RolledBack] {
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        serves(&site, FIRST).await?;
        let last = build_of(&site).await?;
        let deployment = by_hand(&site, &older, &user, true).await?;
        let (_, http) = github(&app);
        http_heads(&http, &[&older.sha, &older.sha]);
        let at = laravel::now().timestamp().as_second() + 2;
        let body = push(&site, &site.branch, &older.sha, at);
        deliver(&app, &format!("a-{}", site.public_id), &body).await;
        assert_eq!(build_of(&site).await?.id, last.id);

        ends(&deployment, status).await?;
        server_builds::begin(site.id).await?;
        assert!(Site::find_or_fail(site.id).await?.next_push.is_none(), "{status:?}");
        let build = build_of(&site).await?;
        if status == DeploymentStatus::Succeeded {
            assert_eq!(build.id, last.id);
        } else {
            assert_ne!(build.id, last.id);
            assert_eq!(sha_of(&build).await?, older.sha);
        }
    }
    Ok(())
}

/// GitHub built the commit that somebody left, and the branch comes back to it after that.
#[laravel::test]
async fn a_push_back_to_the_commit_that_a_rollback_left_is_built(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
    let newer = create!(Release {
        site_id: site.id,
        sha: SECOND,
        message: "A change",
        branch: Some(site.branch.as_str()),
        path: format!("/srv/shop/releases/{SECOND}"),
        github_run_id: Some(9_000_002_u64),
        ..
    })
    .await?;
    support::deployed(&site, &newer, DeploymentStatus::Succeeded).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        repository: "acme/shop",
        current_release_id: Some(newer.id),
    })
    .await?;
    let deployment = by_hand(&site, &older, &user, true).await?;
    ends(&deployment, DeploymentStatus::Succeeded).await?;
    app.put(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .json(json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    let at = laravel::now().timestamp().as_second();
    let builds = async || SiteBuild::query().filter(SiteBuild::site_id.eq(site.id)).count().await;

    // The message of its first push, once more.
    let (_, http) = github(&app);
    head(&http, SECOND);
    deliver(&app, "again", &push(&site, &site.branch, SECOND, at - 30)).await;
    assert_eq!(builds().await?, 0);

    for name in ["back", "back again"] {
        let (_, http) = github(&app);
        head(&http, SECOND);
        deliver(&app, name, &push(&site, &site.branch, SECOND, at + 60)).await;
        assert_eq!(builds().await?, 1, "{name}");
    }
    assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND);
    Ok(())
}

/// Two requests that both looked before either of them wrote.
#[laravel::test]
async fn two_pushes_that_come_at_the_same_time_do_not_hide_the_newer_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (_, http) = github(&app);
    let build = queued(&site, &"3".repeat(40)).await?;
    ended(&build).await?;
    for sha in [SECOND, FIRST] {
        let push = server_builds::Push {
            team_id: team.id,
            repository_id: 1296269,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            commit: commit(sha),
            pushed_at: 100,
        };
        assert_eq!(server_builds::taken(&server_builds::take_push(&push).await?), [site.id]);
    }
    head(&http, SECOND);
    server_builds::begin(site.id).await?;
    assert_eq!(sha_of(&build_of(&site).await?).await?, SECOND);
    Ok(())
}

/// A push that is told again is known by the last commit. The clock of the panel can go back between two.
#[laravel::test]
async fn the_later_release_is_the_last_commit_whatever_the_clock_said(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let _github = github(&app);
    for sha in [FIRST, SECOND] {
        let build = queued(&site, sha).await?;
        ended(&build).await?;
    }
    update!(Release::query().filter(Release::site_id.eq(site.id) & Release::sha.eq(FIRST)) {
        created_at: laravel::now().plus(1.hours())
    })
    .await?;
    for (sha, taken) in [(SECOND, vec![]), (FIRST, vec![site.id])] {
        let push = server_builds::Push {
            team_id: team.id,
            repository_id: 1296269,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            commit: commit(sha),
            // From before the server built the site, so Sokmo compares the commits.
            pushed_at: -3600,
        };
        assert_eq!(
            server_builds::taken(&server_builds::take_push(&push).await?),
            taken,
            "{sha}"
        );
    }
    Ok(())
}

/// GitHub's number decides which repository a site has. Its name can change, and then go to somebody else.
#[laravel::test]
async fn a_push_counts_for_the_repository_with_the_number_of_the_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    let before = site.repository.clone();
    update!(site { repository_id: 41_u64 }).await?;
    let (hub, http) = github(&app);
    let push_of = |id: u64, name: &str, sha: &str, at| {
        let mut push: Value = serde_json::from_str(&push(&site, &site.branch, sha, at)).unwrap();
        push["repository"]["id"] = json!(id);
        push["repository"]["full_name"] = json!(name);
        push.to_string()
    };

    let other = push_of(82, &before, SECOND, 100);
    assert_eq!(deliver(&app, "p-1", &other).await.json()["status"], "ignored");
    assert_eq!(SiteBuild::query().count().await?, 0);
    let renamed = push_of(41, "acme/new-name", FIRST, 101);
    deliver(&app, "p-2", &renamed).await.assert_status(202);
    let build = build_of(&site).await?;
    assert_eq!(sha_of(&build).await?, FIRST);

    // The code comes from that repository too, and the site learns the new name.
    let token = json!({ "token": "ghs_test", "expires_at": "2026-12-25T12:00:00Z", "repositories": [
        { "id": 41, "name": "new-name", "full_name": "acme/new-name", "private": true }
    ] });
    http.respond(201, token.to_string());
    http.redirect(302, "https://codeload.example/x");
    hub.code_to_build(&site, FIRST).await?;
    let requests = http.requests();
    let asked: Value = serde_json::from_slice(requests[0].body.as_ref().unwrap())?;
    assert_eq!(
        (&asked["repository_ids"], &asked["repositories"]),
        (&json!([41]), &Value::Null)
    );
    assert!(requests[1].url.contains("/acme/new-name/"), "{}", requests[1].url);
    assert_eq!(Site::find_or_fail(site.id).await?.repository, "acme/new-name");
    Ok(())
}

/// The person saw a page, and GitHub was asked about it, before somebody else changed the site.
#[laravel::test]
async fn deploy_now_never_builds_for_a_site_that_changed_meanwhile(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for what in ["branch", "place", "release"] {
        let seen = shop(&team).await?;
        let other = Release::factory().for_(Release::site, &seen).create().await?.id;
        let mut site = seen.clone();
        match what {
            "branch" => update!(site { branch: "production" }).await?,
            "place" => {
                update!(site {
                    builds_on: BuildsOn::Github
                })
                .await?
            }
            _ => {
                update!(site {
                    current_release_id: Some(other)
                })
                .await?
            }
        }
        let begun = server_builds::deploy(&seen, commit(FIRST), Trigger::Manual, Actor::User(&user)).await;
        let refused = begun.map(|_| ()).unwrap_err().to_string();
        assert!(refused.ends_with("again."), "{what}: {refused}");
        let builds = SiteBuild::query()
            .filter(SiteBuild::site_id.eq(seen.id))
            .count()
            .await?;
        assert_eq!(builds, 0, "{what}");
    }
    Ok(())
}

/// The panel stopped between saving a push and giving it to the build that waits.
#[laravel::test]
async fn a_waiting_build_never_starts_with_a_commit_that_has_a_successor(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    let mut row = Site::find_or_fail(site.id).await?;
    update!(row {
        next_push: Some(Json(commit(SECOND)))
    })
    .await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let build = SiteBuild::find_or_fail(build.id).await?;
    assert_eq!(
        (build.state, sha_of(&build).await?.as_str()),
        (BuildState::Running, SECOND)
    );
    Ok(())
}

/// With real transactions: the push comes while the worker talks with the server.
#[laravel::test(app = app_that_loses_answers)]
async fn a_push_that_comes_while_a_build_is_sent_goes_first(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut remote = server_that_builds();
    let paused = remote.pause("agent.version");
    let build = queued(&site, FIRST).await?;
    code(&http);
    let newer = async {
        paused.started.notified().await;
        let mut row = Site::find_or_fail(site.id).await.unwrap();
        let saved = update!(row {
            next_push: Some(Json(commit(SECOND)))
        })
        .await;
        paused.resume.notify_one();
        saved
    };
    let (next, saved) = tokio::join!(Box::pin(server_builds::advance(&remote, &hub, build.id)), newer);
    saved?;
    assert_eq!(next?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 0);
    let remote = server_that_builds();
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    assert_eq!(sha_of(&SiteBuild::find_or_fail(build.id).await?).await?, SECOND);
    assert_eq!(count(&remote, "build.start"), 1);
    Ok(())
}

/// Twenty sites of one server may not hold the two workers that also deploy and roll back.
#[laravel::test]
async fn a_build_that_waits_for_its_turn_holds_no_worker(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = team().await?;
    let first = shop(&team).await?;
    let mut second = shop(&team).await?;
    update!(second {
        server_id: first.server_id
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let running = queued(&first, FIRST).await?;
    let waiting = queued(&second, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, running.id).await?;
    remote.install(&app);
    let begun = std::time::Instant::now();
    app.job(BuildSite { build_id: waiting.id }).await.assert_succeeded();
    assert!(begun.elapsed().as_secs() < 2, "{:?}", begun.elapsed());

    // When the one before ends, the next begins without waiting for the minute's check.
    let sent = |id: u64| {
        queue
            .pushed::<BuildSite>()
            .iter()
            .filter(|job| job.build_id == id)
            .count()
    };
    assert_eq!(sent(waiting.id), 1);
    // The fake queue ran nothing, so the lock that keeps a second copy out has to end by itself.
    app.travel((BuildSite::TIMEOUT_MINUTES + 2).minutes());
    let failed = answer("failed", "getting_code", json!({ "problem": "code_failed" }));
    let remote = server_that_builds();
    now(&remote.runner, [("build.status", failed)]);
    server_builds::advance(&remote, &hub, running.id).await?;
    assert_eq!(sent(waiting.id), 2);
    Ok(())
}

/// The worker died after it had saved the end of the build, and before the queue had its deploy.
#[laravel::test]
async fn a_release_that_is_ready_gets_its_deploy_in_a_later_minute(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    make(&remote, &hub, &build).await?;
    queue.assert_pushed_times::<RunDeployment>(1);
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<RunDeployment>(1);
    app.travel(3.minutes());
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<RunDeployment>(2);
    // One that began needs no second one.
    let mut deployment = deploy_of(&build).await?;
    update!(deployment {
        status: DeploymentStatus::Running,
        claimed_at: Some(laravel::now().timestamp()),
    })
    .await?;
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<RunDeployment>(2);
    Ok(())
}

#[laravel::test]
async fn a_stop_that_comes_after_a_failure_keeps_the_reason(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let lacks = json!({ "problem": "missing_extensions", "missing": ["gmp"] });
    now(
        &remote.runner,
        [("build.stop", answer("failed", "installing_packages", lacks))],
    );
    let deployment = deploy_of(&build).await?;
    let stopped = Box::pin(server_builds::stop(&remote, &user, &deployment)).await?;
    assert_eq!(stopped.unwrap_err(), "This build has ended already.");
    let build = SiteBuild::find_or_fail(build.id).await?;
    assert_eq!(build.state, BuildState::Failed);
    let trouble = build.problem.as_ref().unwrap();
    assert!(server_builds::offered_extension(trouble).is_some(), "{trouble:?}");
    assert!(!deploy_of(&build).await?.build_stopped);
    assert_eq!(
        step(build.deployment_id, "build_packages").await?.status,
        StepStatus::Failed
    );
    let stops = AuditLog::query().filter(AuditLog::action.eq("site.build") & AuditLog::result.eq("stopped"));
    assert_eq!(stops.count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn deploy_now_never_forgets_a_push_that_came_meanwhile(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let seen = shop(&team).await?;
    let waits = async |sha: &str, at: i64| -> laravel::Result<Site> {
        let mut site = Site::find_or_fail(seen.id).await?;
        update!(site {
            next_push: Some(Json(commit(sha))),
            pushed_at: Some(at),
        })
        .await?;
        Ok(site)
    };
    let deploy = async |site: &Site| {
        let actor = Actor::User(&user);
        server_builds::deploy(site, commit(FIRST), Trigger::Manual, actor).await
    };

    // GitHub said that FIRST is the newest, and then SECOND was pushed.
    waits(SECOND, 200).await?;
    let refused = deploy(&seen).await.err().unwrap();
    assert_eq!(
        refused.to_string(),
        "The branch has a newer commit. Review the deploy again."
    );
    assert_eq!(SiteBuild::query().count().await?, 0);
    let mut site = Site::find_or_fail(seen.id).await?;
    assert_eq!(site.next_push.as_ref().unwrap().sha, SECOND);

    // A push that waited before GitHub was asked is not newer than its answer.
    deploy(&site).await?;
    assert!(Site::find_or_fail(seen.id).await?.next_push.is_none());

    // Nor is the push of the commit itself.
    let mut build = build_of(&site).await?;
    update!(build {
        state: BuildState::Failed
    })
    .await?;
    update!(Deployment::query().filter(Deployment::site_id.eq(site.id)) {
        status: DeploymentStatus::Failed,
    })
    .await?;
    site = Site::find_or_fail(seen.id).await?;
    waits(FIRST, 300).await?;
    deploy(&site).await?;
    assert!(Site::find_or_fail(seen.id).await?.next_push.is_none());
    Ok(())
}

#[laravel::test]
async fn a_changed_command_is_for_the_next_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        build_commands: commands("php artisan one")
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let runner = remote.runner();
    let mut same = FakeRemote::new();
    same.runner = runner.clone();
    same.install(&app);
    let folder = Release::find_or_fail(site.current_release_id.unwrap()).await?.folder();

    let build = queued(&site, FIRST).await?;
    update!(site { build_commands: None }).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    make(&remote, &hub, &build).await?;
    support::switch_from(&runner, &folder);
    app.job(RunDeployment {
        deployment: deploy_of(&build).await?,
    })
    .await
    .assert_succeeded();
    let sent = |key: &str| {
        let ran = runner.history();
        let ran = ran.iter().rev().find(|command| command.key == key);
        ran.map(|command| {
            format!(
                "{}{}",
                command.script,
                String::from_utf8_lossy(command.stdin.as_deref().unwrap_or_default())
            )
        })
    };
    assert!(sent("build.start").unwrap().contains("php artisan one --install"));
    assert!(sent("deploy.before_live").unwrap().contains("php artisan one"));
    assert_eq!(step(build.deployment_id, "before_live").await?.status, StepStatus::Ok);

    // A newer push takes the place of a build that waits, with the commands of now.
    queued(&site, FIRST).await?;
    update!(site {
        build_commands: commands("php artisan two")
    })
    .await?;
    let waiting = queued(&site, SECOND).await?;
    assert_eq!(
        deploy_of(&waiting).await?.build_commands.as_deref(),
        commands("php artisan two").as_ref()
    );
    Ok(())
}

#[laravel::test]
async fn an_agent_without_own_commands_runs_no_migration_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        build_commands: commands("php artisan one"),
    })
    .await?;
    let (_, http) = github(&app);
    let remote = FakeRemote::new();
    // The server came back from an older copy, and no update is there.
    remote.runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured"),
    );
    let runner = remote.install(&app);
    let (_, mut releases) = support::site_with_releases(&team, 1).await?;
    let release = &mut releases[0];
    update!(release { site_id: site.id }).await?;
    let deployment = app::actions::deployments::deploy(&site, release, Trigger::Manual, Actor::User(&user)).await?;
    app.job(RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let ran = runner.keys();
    assert!(!ran.iter().any(|key| key.starts_with("deploy.")), "{ran:?}");
    assert!(http.requests().is_empty());
    let first = deployment
        .steps()
        .order_by(DeploymentStep::position)
        .first_or_fail()
        .await?;
    assert!(
        first.output.contains("need sokmo-agent 0.17.0 or later"),
        "{}",
        first.output
    );
    Ok(())
}

/// With real transactions: GitHub or the server refuses a commit while a newer push takes its place.
#[laravel::test(app = app_that_loses_answers)]
async fn a_refusal_of_the_commit_before_does_not_end_its_successor(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut remote = server_that_builds();
    let paused = remote.pause("agent.version");
    let build = queued(&site, FIRST).await?;
    http.fail("timed out");
    let newer = async {
        paused.started.notified().await;
        let taken = queued(&site, SECOND).await;
        paused.resume.notify_one();
        taken
    };
    let (next, taken) = tokio::join!(Box::pin(server_builds::advance(&remote, &hub, build.id)), newer);
    assert_eq!(taken?.id, build.id);
    assert_eq!(next?, Next::Ask);
    let build = SiteBuild::find_or_fail(build.id).await?;
    assert_eq!(
        (build.state, sha_of(&build).await?.as_str()),
        (BuildState::Waiting, SECOND)
    );
    assert_eq!(deploy_of(&build).await?.status, DeploymentStatus::Queued);
    Ok(())
}

/// With real transactions: a worker sees that the build has stopped before the person's request goes on.
#[laravel::test(app = app_that_loses_answers)]
async fn a_worker_that_sees_the_stop_first_knows_who_did_it(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let deployment = deploy_of(&build).await?;

    let mut by_person = FakeRemote::new();
    by_person.runner = remote.runner();
    let paused = by_person.pause("build.stop");
    let worker = async {
        paused.started.notified().await;
        now(
            &remote.runner,
            [("build.status", answer("stopped", "getting_code", json!({})))],
        );
        let next = server_builds::advance(&remote, &hub, build.id).await;
        paused.resume.notify_one();
        next
    };
    let (stopped, next) = tokio::join!(
        Box::pin(server_builds::stop(&by_person, &user, &deployment)),
        Box::pin(worker)
    );
    assert_eq!(next?, Next::Over);
    assert_eq!(stopped?, Ok(()));
    let build = SiteBuild::find_or_fail(build.id).await?;
    assert_eq!(
        (build.state, build.stopped_by.as_deref()),
        (BuildState::Stopped, Some(user.name.as_str()))
    );
    let deployment = deploy_of(&build).await?;
    assert!(deployment.build_stopped && deployment.told_at.is_some());
    // Tests with real transactions share one database.
    let told = AuditLog::query().filter(AuditLog::team_id.eq(team.id));
    let stopped = AuditLog::action.eq("site.build") & AuditLog::result.eq("stopped");
    assert_eq!(told.clone().filter(stopped).count().await?, 1);
    let failed = AuditLog::action.eq("deploy") & AuditLog::result.eq("failed");
    assert_eq!(told.filter(failed).count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_stop_that_never_arrived_is_not_a_stop(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team): (User, _) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let deployment = deploy_of(&build).await?;
    now(&remote.runner, [("build.stop", FakeResponse::exit(255))]);
    assert!(server_builds::stop(&remote, &user, &deployment).await?.is_err());
    let url = format!("/deployments/{}", deployment.public_id);
    let page = props(&app, &user, &url).await;
    assert_eq!(page["build"]["stopped_by"], json!(null), "{}", page["build"]);

    let failed = answer("failed", "getting_code", json!({ "problem": "code_refused" }));
    now(&remote.runner, [("build.status", failed)]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(build_of(&site).await?.state, BuildState::Failed);
    assert!(!deploy_of(&build).await?.build_stopped);
    assert_eq!(count(&remote, "build.stop"), 1);
    Ok(())
}

#[laravel::test]
async fn a_step_that_ended_badly_is_never_shown_as_done(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    // The agent has the time of the step, and says how it ended a second later.
    let took = json!({ "build": { "steps": [
        { "step": "getting_code", "ms": 900 }, { "step": "installing_packages", "ms": 4000 }
    ] } });
    let running = answer("running", "installing_packages", took.clone());
    now(&remote.runner, [("build.status", running)]);
    server_builds::advance(&remote, &hub, build.id).await?;
    let state = async |key| Ok::<_, laravel::Error>(step(build.deployment_id, key).await?.status);
    assert_eq!(state("build_code").await?, StepStatus::Ok);
    assert_eq!(state("build_packages").await?, StepStatus::Running);

    let mut end = took;
    end["problem"] = json!("composer_failed");
    let failed = answer("failed", "installing_packages", end);
    now(&remote.runner, [("build.status", failed)]);
    server_builds::advance(&remote, &hub, build.id).await?;
    assert_eq!(state("build_packages").await?, StepStatus::Failed);
    assert_eq!(state("build_prepare").await?, StepStatus::Skipped);
    Ok(())
}
