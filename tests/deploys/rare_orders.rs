//! Orders of events that are rare, each with the steps as somebody found them. No push is lost, and older code never
//! replaces what a person chose.

use std::sync::Arc;

use app::actions::deployments::{Actor, deploy, deploy_target, is_before_live};
use app::actions::server_builds;
use app::jobs::DeployWorkflowRun;
use app::models::{
    AuditLog, BuildState, BuildsOn, Deployment, DeploymentStatus, DeploymentStep, NextPush, Release, Site, SiteBuild,
    SiteStatus, StepStatus, Trigger,
};
use app::services::github::GitHub;
use app::services::jobs::Next;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::FakeResponse;
use sokmo_github::FakeHttpClient;

use crate::deploy_once::{OLDER_BUILD, RUN_STARTED, SHA, build_on_github, deploy_run};
use crate::server_build_order::{by_hand, ends, serves};
use crate::server_builds::{
    FIRST, SECOND, TOKEN, answer, build_of, code, count, deliver, deploy_of, github, head, no_branch, now, push,
    queued, server_that_builds, sha_of, shop, team,
};
use crate::support::lost_answers::{app_that_loses_answers, ready};
use crate::support::{self, FakeRemote};

/// The `Date` header of an answer from a clock that is this many seconds ahead.
fn date(ahead: i64) -> String {
    let theirs = laravel::now().timestamp().plus(ahead.seconds());
    theirs.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// [`head`], with GitHub's own time.
fn head_at(http: &FakeHttpClient, sha: &str, date: Option<String>) {
    let Some(date) = date else {
        return head(http, sha);
    };
    http.respond(201, TOKEN);
    http.respond_at(
        date,
        200,
        json!({ "name": "main", "commit": { "sha": sha, "commit": { "message": "Newest" } } }).to_string(),
    );
}

async fn builds(site: &Site) -> laravel::Result<u64> {
    SiteBuild::query().filter(SiteBuild::site_id.eq(site.id)).count().await
}

async fn waits(site: &Site) -> laravel::Result<Option<String>> {
    let site = Site::find_or_fail(site.id).await?;
    Ok(site.next_push.as_ref().map(|push| push.sha.clone()))
}

/// Two pushes come in one second, and the message about the older one is late. Meanwhile the newer one went live, and
/// somebody went back. The clock of GitHub is two minutes ahead, so both look like pushes from after that.
#[laravel::test]
async fn a_late_push_is_not_built_after_a_rollback_when_the_clock_of_github_is_ahead(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for (says, built) in [
        (Some(date(120)), false),
        // Without a difference that can be true, the times count as they are.
        (None, true),
        (Some("soon".to_owned()), true),
        // Too far ahead to be true. It counts as five minutes, and the choice stays.
        (Some(date(3600)), false),
    ] {
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        serves(&site, SECOND).await?;
        // Both were pushed half a minute ago.
        let pushed_at = laravel::now().timestamp().as_second() - 30 + 120;
        let mut row = Site::find_or_fail(site.id).await?;
        update!(row {
            pushed_at: Some(pushed_at)
        })
        .await?;
        let back = by_hand(&site, &older, &user, true).await?;
        ends(&back, DeploymentStatus::Succeeded).await?;

        let (_, http) = github(&app);
        head_at(&http, SECOND, says.clone());
        let late = push(&site, &site.branch, FIRST, pushed_at);
        deliver(&app, &format!("late-{}", site.public_id), &late).await;
        assert_eq!(builds(&site).await?, if built { 2 } else { 1 }, "{says:?}");
        assert_eq!(waits(&site).await?, None, "{says:?}");
        assert_eq!(http.requests().len(), 2, "one question, and the token for it");
        if built {
            continue;
        }

        // The message about the newer one, once more.
        let (_, http) = github(&app);
        head_at(&http, SECOND, says);
        let again = push(&site, &site.branch, SECOND, pushed_at);
        deliver(&app, &format!("again-{}", site.public_id), &again).await;
        assert_eq!(builds(&site).await?, 1);
        assert_eq!(waits(&site).await?, None);
    }
    Ok(())
}

/// The branch comes back to the commit that somebody left, some seconds after that. The panel's clock is ahead, so the
/// push looks like one from before.
#[laravel::test]
async fn a_push_right_after_a_rollback_is_built_when_the_clock_of_the_panel_is_ahead(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for (says, built) in [(Some(date(-30)), true), (None, false)] {
        let site = shop(&team).await?;
        let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
        serves(&site, FIRST).await?;
        let chosen_at = laravel::now().timestamp().as_second();
        let mut row = Site::find_or_fail(site.id).await?;
        update!(row {
            pushed_at: Some(chosen_at - 90)
        })
        .await?;
        let back = by_hand(&site, &older, &user, true).await?;
        ends(&back, DeploymentStatus::Succeeded).await?;

        // Ten seconds after the rollback.
        let pushed_at = chosen_at + 10 - 30;
        let (_, http) = github(&app);
        head_at(&http, FIRST, says.clone());
        let body = push(&site, &site.branch, FIRST, pushed_at);
        deliver(&app, &format!("back-{}", site.public_id), &body).await;
        assert_eq!(builds(&site).await?, if built { 2 } else { 1 }, "{says:?}");
        assert_eq!(waits(&site).await?, None, "{says:?}");

        // The same message once more changes nothing.
        let (_, http) = github(&app);
        head_at(&http, FIRST, says.clone());
        deliver(&app, &format!("again-{}", site.public_id), &body).await;
        assert_eq!(builds(&site).await?, if built { 2 } else { 1 }, "{says:?}");
    }
    Ok(())
}

/// A push back to the newest commit waits already, and the worker ended before its build began. Then somebody goes back
/// once more.
#[laravel::test]
async fn a_push_that_waits_does_not_undo_a_rollback_that_came_after_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let oldest = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &oldest, DeploymentStatus::Succeeded).await?;
    serves(&site, FIRST).await?;
    let middle = Release::find_or_fail(Site::find_or_fail(site.id).await?.current_release_id.unwrap()).await?;
    serves(&site, SECOND).await?;
    ends(
        &by_hand(&site, &middle, &user, true).await?,
        DeploymentStatus::Succeeded,
    )
    .await?;
    let mut row = Site::find_or_fail(site.id).await?;
    update!(row {
        pushed_at: Some(laravel::now().timestamp().as_second() - 30),
        next_push: Some(Json(NextPush {
            sha: SECOND.to_owned(),
            message: "Newest".to_owned(),
            unsure_since: None,
        })),
    })
    .await?;

    let again = by_hand(&site, &oldest, &user, true).await?;
    assert_eq!(waits(&site).await?.as_deref(), Some(SECOND));
    ends(&again, DeploymentStatus::Succeeded).await?;
    let (_, http) = github(&app);
    head(&http, SECOND);
    server_builds::begin(site.id).await?;
    assert_eq!(builds(&site).await?, 2);
    assert_eq!(waits(&site).await?, None);
    assert_eq!(Site::find_or_fail(site.id).await?.current_release_id, Some(oldest.id));
    Ok(())
}

/// With real transactions: GitHub has the branch no more while the server still answers about its build, and then the
/// branch is there again at the same commit.
#[laravel::test(app = app_that_loses_answers)]
async fn a_branch_that_comes_back_while_a_busy_server_sends_its_build_back_is_built(
    app: Application,
) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut remote = server_that_builds();
    let paused = remote.pause("build.start");
    let busy = json!({ "answer": "busy", "running": laravel::str::uuid7().to_string() });
    now(
        &remote.runner,
        [("build.start", FakeResponse::ok().stdout(busy.to_string()))],
    );
    let first = queued(&site, FIRST).await?;
    code(&http);
    let meanwhile = async {
        paused.started.notified().await;
        let mut row = Site::find_or_fail(site.id).await.unwrap();
        update!(row {
            next_push: Some(Json(NextPush {
                sha: SECOND.to_owned(),
                message: "A change".to_owned(),
                unsure_since: Some(laravel::now().timestamp()),
            }))
        })
        .await
        .unwrap();
        no_branch(&http);
        server_builds::begin(site.id).await.unwrap();
        assert_eq!(waits(&site).await.unwrap(), None);

        head(&http, FIRST);
        // The database has teams of other tests too, whose app would take the message.
        let pushed = server_builds::Push {
            team_id: team.id,
            repository_id: 1_296_269,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            commit: NextPush {
                sha: FIRST.to_owned(),
                message: "A change".to_owned(),
                unsure_since: None,
            },
            pushed_at: laravel::now().timestamp().as_second(),
        };
        let decided = server_builds::take_push(&pushed).await.unwrap();
        assert_eq!(server_builds::taken(&decided), [site.id]);
        server_builds::go_on(site.id).await;
        assert_eq!(waits(&site).await.unwrap().as_deref(), Some(FIRST));
        paused.resume.notify_one();
    };
    let (next, ()) = tokio::join!(Box::pin(server_builds::advance(&remote, &hub, first.id)), meanwhile);
    assert_eq!(next?, Next::Over);
    assert_eq!(SiteBuild::find_or_fail(first.id).await?.state, BuildState::Stopped);

    let (_, http) = github(&app);
    head(&http, FIRST);
    server_builds::begin(site.id).await?;
    let second = build_of(&site).await?;
    assert_ne!(second.id, first.id);
    assert_eq!(sha_of(&second).await?, FIRST);
    assert_eq!(waits(&site).await?, None);
    Ok(())
}

/// The branch was gone for a moment and is there again at the same commit. Then the build from before that fails.
#[laravel::test]
async fn a_branch_that_comes_back_is_built_when_the_build_from_before_fails(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let first = queued(&site, FIRST).await?;
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Ask);
    let mut row = Site::find_or_fail(site.id).await?;
    update!(row {
        next_push: Some(Json(NextPush {
            sha: SECOND.to_owned(),
            message: "A change".to_owned(),
            unsure_since: Some(laravel::now().timestamp()),
        }))
    })
    .await?;
    no_branch(&http);
    server_builds::begin(site.id).await?;

    head(&http, FIRST);
    let at = laravel::now().timestamp().as_second();
    deliver(&app, "came-back", &push(&site, &site.branch, FIRST, at)).await;
    assert_eq!(builds(&site).await?, 1);
    assert_eq!(waits(&site).await?.as_deref(), Some(FIRST));

    head(&http, FIRST);
    let failed = answer("failed", "getting_code", json!({ "problem": "code_failed" }));
    now(&remote.runner, [("build.status", failed)]);
    assert_eq!(server_builds::advance(&remote, &hub, first.id).await?, Next::Over);
    assert_eq!(builds(&site).await?, 2);
    assert_eq!(sha_of(&build_of(&site).await?).await?, FIRST);
    assert_eq!(waits(&site).await?, None);
    Ok(())
}

/// The site goes to GitHub Actions and back while its build waits in line. Nobody sent that build, so a push of its
/// commit has nothing to wait for.
#[laravel::test]
async fn a_build_in_line_is_not_held_up_by_a_push_of_its_own_commit(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (_, http) = github(&app);
    let build = queued(&site, FIRST).await?;
    for place in ["github", "server"] {
        app.put(format!("/sites/{}/build", site.public_id))
            .acting_as(&user)
            .json(json!({ "builds_on": place }))
            .await
            .assert_redirect();
    }
    assert_eq!(SiteBuild::find_or_fail(build.id).await?.state, BuildState::Waiting);

    head(&http, FIRST);
    let at = laravel::now().timestamp().as_second();
    deliver(&app, "same", &push(&site, &site.branch, FIRST, at)).await;
    assert_eq!(waits(&site).await?, None);
    assert_eq!(build_of(&site).await?.id, build.id);

    let (hub, http) = github(&app);
    code(&http);
    let remote = server_that_builds();
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 1);
    Ok(())
}

/// After a rollback the branch goes to the live commit and back in one second. The panel's clock is ahead, so both
/// pushes look like some from before the rollback.
#[laravel::test]
async fn the_second_push_of_one_second_is_built_when_the_clock_of_the_panel_is_ahead(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let older = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    support::deployed(&site, &older, DeploymentStatus::Succeeded).await?;
    serves(&site, FIRST).await?;
    let chosen_at = laravel::now().timestamp().as_second();
    let back = by_hand(&site, &older, &user, true).await?;
    ends(&back, DeploymentStatus::Succeeded).await?;

    // Ten seconds after the rollback.
    let pushed_at = chosen_at + 10 - 30;
    for (name, sha, made) in [
        ("to the live one", older.sha.as_str(), 1),
        ("back", FIRST, 2),
        ("back again", FIRST, 2),
    ] {
        let (_, http) = github(&app);
        head_at(&http, sha, Some(date(-30)));
        deliver(&app, name, &push(&site, &site.branch, sha, pushed_at)).await;
        assert_eq!(builds(&site).await?, made, "{name}");
        assert_eq!(waits(&site).await?, None, "{name}");
    }
    Ok(())
}

/// GitHub Actions deploys a commit that the branch left. Somebody lets the server build, and the branch comes back.
#[laravel::test]
async fn a_push_of_a_commit_that_github_still_deploys_is_built_when_that_fails(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for status in [DeploymentStatus::Failed, DeploymentStatus::Succeeded] {
        let mut site = shop(&team).await?;
        let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
        support::deployed(&site, &live, DeploymentStatus::Succeeded).await?;
        update!(site {
            builds_on: BuildsOn::Github,
            repository: "acme/shop",
        })
        .await?;
        let release = create!(Release {
            site_id: site.id,
            sha: SECOND,
            message: "A change",
            branch: Some(site.branch.as_str()),
            path: format!("/srv/shop/releases/{SECOND}"),
            github_run_id: Some(9_000_002_u64),
            ..
        })
        .await?;
        let runs = support::deployed(&site, &release, DeploymentStatus::Running).await?;
        let name = site.public_id;
        github(&app);
        app.put(format!("/sites/{name}/build"))
            .acting_as(&user)
            .json(json!({ "builds_on": "server" }))
            .await
            .assert_redirect();

        let (_, http) = github(&app);
        head(&http, SECOND);
        let at = laravel::now().timestamp().as_second();
        deliver(&app, &format!("back-{name}"), &push(&site, &site.branch, SECOND, at)).await;
        assert_eq!(builds(&site).await?, 0, "{status:?}");
        assert_eq!(waits(&site).await?.as_deref(), Some(SECOND), "{status:?}");

        ends(&runs, status).await?;
        let (_, http) = github(&app);
        head(&http, SECOND);
        server_builds::begin(site.id).await?;
        assert_eq!(waits(&site).await?, None, "{status:?}");
        if status == DeploymentStatus::Succeeded {
            assert_eq!(builds(&site).await?, 0);
        } else {
            let build = build_of(&site).await?;
            assert_eq!(sha_of(&build).await?, SECOND);
            assert_eq!(deploy_of(&build).await?.trigger, Trigger::Push);
        }
    }
    Ok(())
}

/// A person deploys a release whose switch itself fails, so the server still has what it had.
async fn fails_at_the_switch(app: &Application, site: &Site, release: &Release) -> laravel::Result<()> {
    let http = Arc::new(FakeHttpClient::new());
    support::github_answers_for_deploy(&http, &release.sha);
    app.swap(GitHub::fake(http));
    let runner = FakeRemote::new().install(app);
    runner.on_key("deploy.switch", FakeResponse::exit(1).stderr("no such release"));
    let site = Site::find_or_fail(site.id).await?;
    let deployment = deploy(&site, release, Trigger::Manual, Actor::GitHub).await?;
    app.job(app::jobs::RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let failed = deployment
        .steps()
        .filter(DeploymentStep::status.eq(StepStatus::Failed))
        .order_by(DeploymentStep::position)
        .pluck(DeploymentStep::key)
        .await?;
    assert_eq!(failed.first().map(String::as_str), Some("switch"), "{failed:?}");
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    Ok(())
}

/// Nobody knows whether the newer run is live. An old release is deployed after it in vain, and then a late run comes.
#[laravel::test]
async fn a_switch_that_failed_does_not_hide_the_release_before_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    for newer_is_live in [true, false] {
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, run) in releases.iter_mut().zip([553, 556]) {
            support::built_by_run(release, run).await?;
        }
        support::is_live(&site, &releases[0]).await?;
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::loses_its_worker(&site, &releases[1]).await?;
        fails_at_the_switch(&app, &site, &releases[0]).await?;

        build_on_github(&app);
        let of_the_run = || site.deployments().filter(Deployment::github_run_id.eq(555_u64));
        let late = app.job(deploy_run(&site, Some(1))).await;
        late.assert_released_after(30.seconds());
        assert_eq!(of_the_run().count().await?, 0);

        support::is_live(&site, &releases[usize::from(newer_is_live)]).await?;
        app.job(deploy_run(&site, Some(1))).attempt(2).await.assert_succeeded();
        assert_eq!(of_the_run().count().await?, u64::from(!newer_is_live));
    }
    Ok(())
}

/// The server said that the newer run is live, and then a deploy of the same release lost its worker too. Before the
/// next answer, a person goes to an older release.
#[laravel::test]
async fn a_release_that_was_deployed_once_more_still_counts_as_live_before(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    for (release, run) in releases.iter_mut().zip([553, 556]) {
        support::built_by_run(release, run).await?;
    }
    support::is_live(&site, &releases[0]).await?;
    support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    support::loses_its_worker(&site, &releases[1]).await?;
    support::is_live(&site, &releases[1]).await?;
    support::loses_its_worker(&site, &releases[1]).await?;
    let unknown = Site::find_or_fail(site.id).await?;
    let chosen = deploy(&unknown, &releases[0], Trigger::Manual, Actor::GitHub).await?;
    ends(&chosen, DeploymentStatus::Succeeded).await?;

    build_on_github(&app);
    app.job(deploy_run(&site, Some(1))).await.assert_succeeded();
    let started = site.deployments().filter(Deployment::github_run_id.eq(555_u64));
    assert_eq!(started.count().await?, 0);
    let skipped = AuditLog::query().filter(AuditLog::result.eq("skipped"));
    let skipped = skipped.order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(skipped.meta.as_ref().unwrap()["reason"], OLDER_BUILD);
    Ok(())
}

/// A run began before the server built what is live. Its job waits for that answer, and Deploy now is quicker than its
/// next try.
#[laravel::test]
async fn deploy_now_never_offers_a_run_from_before_the_live_build_of_the_server(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let started: Timestamp = RUN_STARTED.parse()?;
    for newer_is_live in [true, false] {
        let http = build_on_github(&app);
        http.always("/compare/", 200, r#"{"status":"ahead"}"#);
        let (mut site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, minutes) in releases.iter_mut().zip([-5, 5]) {
            update!(release {
                built_here: true,
                branch: Some("main"),
                created_at: started.plus(minutes.minutes()),
            })
            .await?;
        }
        support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        support::deployed(&site, &releases[1], DeploymentStatus::Failed).await?;
        update!(site {
            status: SiteStatus::Down,
            current_release_id: None::<u64>,
        })
        .await?;
        let run = DeployWorkflowRun {
            started_at: Some(started),
            ..deploy_run(&site, Some(1))
        };
        app.job(run).await.assert_released_after(30.seconds());
        let waiting = site.releases().filter(Release::github_run_id.eq(555_u64));
        let waiting = waiting.first_or_fail().await?;

        // The server answers, and the job did not try again yet.
        let live = &releases[usize::from(newer_is_live)];
        support::is_live(&site, live).await?;
        let url = format!("/sites/{}/deploy", site.public_id);
        let plan = app.get(&url).acting_as(&user).await.json();
        assert_eq!(plan["release_id"] == waiting.id, !newer_is_live, "{plan}");
        let confirmed = app
            .post(&url)
            .acting_as(&user)
            .json(json!({
                "sha": SHA, "live_sha": live.sha, "live_id": live.id, "release_id": waiting.id, "branch": "main",
                "chosen": false,
            }))
            .await;
        let started = site.deployments().filter(Deployment::release_id.eq(waiting.id));
        if newer_is_live {
            let refused = confirmed.json();
            assert_eq!(refused["errors"]["deploy"], json!([OLDER_BUILD]), "{refused}");
        } else {
            confirmed.assert_redirect();
        }
        assert_eq!(started.count().await?, u64::from(!newer_is_live));
    }
    Ok(())
}

/// The older run came after the newer one, so its release has the higher number, and somebody deployed it once.
#[laravel::test]
async fn deploy_now_offers_old_code_only_while_it_is_live(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    for (release, run) in releases.iter_mut().zip([556, 555]) {
        support::built_by_run(release, run).await?;
    }
    let [newer, older] = &mut releases[..] else {
        unreachable!("two releases");
    };
    update!(older { outdated: true }).await?;
    for (chosen, name) in [(&*newer, "556"), (&*older, "555"), (&*newer, "556 again")] {
        support::deployed(&site, chosen, DeploymentStatus::Succeeded).await?;
        let site = support::is_live(&site, chosen).await?;
        let offered = deploy_target(&site).await?;
        assert_eq!(offered.map(|release| release.id), Some(chosen.id), "{name}");
    }
    Ok(())
}

/// The older run came late and worked, because the newer one had failed. Then somebody put the newer one live.
#[laravel::test]
async fn deploy_now_goes_by_the_time_that_a_run_began(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let began: Timestamp = RUN_STARTED.parse()?;
    // The run from before the live one, and the same run that somebody started again after that.
    for (minutes, offered) in [(-10, false), (10, true)] {
        let (site, mut releases) = support::site_with_releases(&team, 2).await?;
        for (release, (run, at)) in releases
            .iter_mut()
            .zip([(556, began), (555, began.plus(minutes.minutes()))])
        {
            support::built_by_run(release, run).await?;
            update!(release { built_at: Some(at) }).await?;
        }
        let (newer, older) = (&releases[0], &releases[1]);
        support::deployed(&site, newer, DeploymentStatus::Failed).await?;
        support::deployed(&site, older, DeploymentStatus::Succeeded).await?;
        support::deployed(&site, newer, DeploymentStatus::Succeeded).await?;
        let site = support::is_live(&site, newer).await?;
        let target = deploy_target(&site).await?.map(|release| release.id);
        assert_eq!(target, Some(if offered { older.id } else { newer.id }), "{minutes}");
        assert_eq!(is_before_live(&site, older).await?, !offered, "{minutes}");
    }
    Ok(())
}
