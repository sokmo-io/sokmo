//! GitHub's message about a build did not arrive, so the panel asks for the build itself.

use std::sync::Arc;

use app::actions::deployments::{self, Actor, FoundBuild};
use app::actions::missed_builds;
use app::jobs::{DeployWorkflowRun, LookForBuilds, RunDeployment};
use app::models::{AuditLog, Deployment, DeploymentStatus, GitHubApp, Release, SetupStatus, Site, Team};
use app::services::github::GitHub;
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};
use serde_json::{Value, json};
use sokmo_github::FakeHttpClient;

use crate::support;

const SHA: &str = "3f1c9b2a7d4e5f60718293a4b5c6d7e8f9012345";
const OLDER: &str = "1111111111111111111111111111111111111111";

struct World {
    http: Arc<FakeHttpClient>,
    team: Team,
    connected: GitHubApp,
    site: Site,
}

/// A site that runs since yesterday.
async fn world(app: &Application) -> laravel::Result<World> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        builds_since: laravel::now().minus(1.day())
    })
    .await?;
    let connected = support::github_app(&team).await?;
    Ok(World {
        http: github(app),
        team,
        connected,
        site,
    })
}

fn github(app: &Application) -> Arc<FakeHttpClient> {
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    http
}

impl World {
    async fn look(&self, app: &Application) {
        app.job(LookForBuilds {
            app: self.connected.clone(),
        })
        .await
        .assert_succeeded();
    }

    fn token(&self) {
        self.http
            .respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    }

    fn asked(&self) -> usize {
        self.http.requests().len()
    }
}

/// (id of the artifact, its run, the commit, minutes ago)
fn artifacts(builds: &[(u64, u64, &str, i64)], branch: &str) -> String {
    let artifacts: Vec<Value> = builds
        .iter()
        .map(|(id, run, sha, minutes)| {
            json!({
                "id": id, "name": format!("sokmo-{sha}"), "size_in_bytes": 18_400_000, "expired": false,
                "archive_download_url": format!("https://api.github.com/repos/acme/app/actions/artifacts/{id}/zip"),
                "created_at": laravel::now().minus(minutes.minutes()).timestamp().to_string(),
                "workflow_run": { "id": run, "head_branch": branch, "head_sha": sha },
            })
        })
        .collect();
    json!({ "total_count": artifacts.len(), "artifacts": artifacts }).to_string()
}

fn run(id: u64, sha: &str, event: &str, minutes_ago: i64) -> Value {
    let mut run: Value =
        serde_json::from_str(&support::workflow_run_json(id, sha, "main", event, "success", 4242)).unwrap();
    run["updated_at"] = json!(laravel::now().minus(minutes_ago.minutes()).timestamp().to_string());
    run["head_commit"] = json!({ "message": "Show the price with tax" });
    run
}

#[laravel::test]
async fn a_build_without_a_message_goes_live_once(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.token();
    world.http.respond(200, artifacts(&[(9001, 555, SHA, 20)], "main"));
    world.http.respond(200, run(555, SHA, "push", 15).to_string());
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(
        (
            job.site.id,
            job.sha.as_str(),
            job.run_id,
            job.run_attempt,
            job.installation_id,
            job.found.map(|found| found.artifact_id)
        ),
        (world.site.id, SHA, 555, Some(1), 77, Some(9001))
    );
    assert_eq!(job.message, "Show the price with tax");

    // The token may read Actions, and nothing else.
    let token: Value = serde_json::from_slice(world.http.requests()[0].body.as_ref().unwrap())?;
    assert_eq!(token, json!({ "permissions": { "actions": "read" } }));

    // The job, and then the one of the message that came late after all.
    for found in [job.found, None] {
        support::github_answers_for_deploy(&world.http, SHA);
        app.job(DeployWorkflowRun {
            site: world.site.clone(),
            sha: SHA.into(),
            run_id: 555,
            run_attempt: Some(1),
            received_at: job.received_at,
            installation_id: 77,
            message: job.message.clone(),
            branch: Some("main".into()),
            found,
        })
        .await
        .assert_succeeded();
    }
    queue.assert_pushed::<RunDeployment>();
    assert_eq!(
        world
            .site
            .deployments()
            .filter(Deployment::github_run_id.eq(555_u64))
            .count()
            .await?,
        1
    );
    let entries = AuditLog::query().filter(AuditLog::action.eq("deploy")).get().await?;
    assert_eq!(entries.len(), 1);
    let meta = serde_json::to_value(&entries[0].meta)?;
    assert_eq!(
        meta["reason"],
        "Sokmo found this build when it asked GitHub for builds that did not go live."
    );

    // The site knows the build now, so the next check asks for nothing behind the list.
    let http = github(&app);
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, artifacts(&[(9001, 555, SHA, 20)], "main"));
    world.look(&app).await;
    assert_eq!(http.requests().len(), 2);
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 1);
    Ok(())
}

#[laravel::test]
async fn the_message_goes_first(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    // A minute old, and one that still runs.
    let mut running = run(555, SHA, "push", 5);
    running["status"] = json!("in_progress");
    running["conclusion"] = Value::Null;
    for answer in [run(555, SHA, "push", 1), running] {
        world.token();
        world.http.respond(200, artifacts(&[(9001, 555, SHA, 5)], "main"));
        world.http.respond(200, answer.to_string());
        world.look(&app).await;
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_pull_request_does_not_hide_the_build_below_it(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.token();
    world
        .http
        .respond(200, artifacts(&[(9001, 555, OLDER, 30), (9002, 556, SHA, 20)], "main"));
    world.http.respond(200, run(556, SHA, "pull_request", 15).to_string());
    world.http.respond(200, run(555, OLDER, "push", 25).to_string());
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555]);
    Ok(())
}

#[laravel::test]
async fn builds_that_the_site_does_not_want_stay_where_they_are(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let queue = queue::fake();
    // Of another branch, of before the site wanted them, and one that is too old for a surprise.
    let day = 24 * 60;
    for (builds, branch, since) in [
        ([(9001, 555, SHA, 20)], "next", 1),
        ([(9001, 555, SHA, 2 * day)], "main", 1),
        ([(9001, 555, SHA, 8 * day)], "main", 30),
    ] {
        let site = &mut world.site;
        update!(site {
            builds_since: laravel::now().minus(since.days())
        })
        .await?;
        let asked = world.asked();
        world.token();
        world.http.respond(200, artifacts(&builds, branch));
        world.look(&app).await;
        assert_eq!(world.asked() - asked, 2);
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_new_branch_starts_again(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    app.travel(1.hour());
    app.put(format!("/sites/{}/branch", site.public_id))
        .json(json!({ "branch": "next" }))
        .acting_as(&user)
        .await;
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(
        (site.branch.as_str(), site.builds_since),
        ("next", laravel::now().timestamp())
    );
    Ok(())
}

/// Somebody goes back, and then deploys that release once more: what was built before stays where it is.
#[laravel::test]
async fn a_rollback_stays(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let queue = queue::fake();
    let older = world.site.releases().first_or_fail().await?;
    support::deployed(&world.site, &older, DeploymentStatus::Succeeded).await?;
    let (mut other, others) = support::site_with_releases(&world.team, 1).await?;
    update!(other {
        removing_at: laravel::now()
    })
    .await?;
    let mut live = others[0].clone();
    let site = &mut world.site;
    update!(live { site_id: site.id }).await?;
    update!(site { current_release: &live }).await?;
    let mut older = older;
    update!(older { kept_position: 1 }).await?;

    let mut back = deployments::rollback(&world.site, &older, Actor::GitHub).await?;
    update!(back {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    app.travel(1.minute());
    support::deployed(&world.site, &older, DeploymentStatus::Succeeded).await?;

    // Built before that.
    let asked = world.asked();
    world.token();
    world.http.respond(200, artifacts(&[(9001, 555, SHA, 20)], "main"));
    world.look(&app).await;
    assert_eq!(world.asked() - asked, 2);
    assert!(queue.pushed::<DeployWorkflowRun>().is_empty());

    // Built after it.
    app.travel(1.hour());
    world.token();
    world.http.respond(200, artifacts(&[(9001, 555, SHA, 20)], "main"));
    world.http.respond(200, run(555, SHA, "push", 15).to_string());
    world.look(&app).await;
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 1);
    Ok(())
}

impl World {
    /// The job for build 555, which the panel found 20 minutes after its artifact was made.
    async fn found(&self, app: &Application) {
        self.token();
        self.http.respond(200, support::artifacts_json(SHA));
        app.job(DeployWorkflowRun {
            site: Site::find_or_fail(self.site.id).await.unwrap(),
            sha: SHA.into(),
            run_id: 555,
            run_attempt: Some(1),
            received_at: Some(laravel::now().minus(15.minutes()).timestamp()),
            installation_id: 77,
            message: "Show the price with tax".into(),
            branch: Some("main".into()),
            found: Some(FoundBuild {
                artifact_id: 9001,
                made_at: laravel::now().minus(20.minutes()).timestamp(),
            }),
        })
        .await
        .assert_succeeded();
    }

    async fn started(&self) -> laravel::Result<u64> {
        self.site
            .deployments()
            .filter(Deployment::github_run_id.eq(555_u64))
            .count()
            .await
    }
}

/// The job can wait in the queue. What a person did meanwhile goes first.
#[laravel::test]
async fn a_found_build_gives_way_to_a_person(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let _queue = queue::fake();
    // Went back, or chose the branch again.
    let site = &mut world.site;
    update!(site {
        builds_since: laravel::now()
    })
    .await?;
    world.found(&app).await;
    assert_eq!(world.started().await?, 0);
    let entry = AuditLog::query()
        .filter(AuditLog::result.eq("skipped"))
        .first_or_fail()
        .await?;
    assert_eq!(
        serde_json::to_value(&entry.meta)?["reason"],
        "Somebody chose another release or branch after this build."
    );

    // Deployed this very build with Deploy now.
    let site = &mut world.site;
    update!(site {
        builds_since: laravel::now().minus(1.day())
    })
    .await?;
    let release = world
        .site
        .releases()
        .filter(Release::sha.eq(SHA))
        .first_or_fail()
        .await?;
    let by_hand = support::deployed(&world.site, &release, DeploymentStatus::Succeeded).await?;
    world.found(&app).await;
    assert_eq!(world.started().await?, 0);

    // Without any of that it goes live.
    by_hand.delete().await?;
    world.found(&app).await;
    assert_eq!(world.started().await?, 1);
    Ok(())
}

/// Somebody started the run again after the check, and its new artifact may be of a run that fails.
#[laravel::test]
async fn a_found_build_is_never_another_attempt(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.token();
    world
        .http
        .respond(200, support::artifacts_json(SHA).replace("9001", "9002"));
    app.job(DeployWorkflowRun {
        site: world.site.clone(),
        sha: SHA.into(),
        run_id: 555,
        run_attempt: Some(1),
        received_at: None,
        installation_id: 77,
        message: String::new(),
        branch: Some("main".into()),
        found: Some(FoundBuild {
            artifact_id: 9001,
            made_at: laravel::now().minus(20.minutes()).timestamp(),
        }),
    })
    .await
    .assert_succeeded();
    queue.assert_nothing_pushed();
    assert!(!world.site.releases().filter(Release::sha.eq(SHA)).exists().await?);
    Ok(())
}

/// The build of the older push took longer, so its artifact is the newer one.
#[laravel::test]
async fn the_newest_push_goes_live_and_not_the_last_build(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let queue = queue::fake();
    let list = artifacts(&[(9002, 555, OLDER, 20), (9001, 556, SHA, 30)], "main");
    let ask = async |attempt: u64, newer: bool| {
        world.token();
        world.http.respond(200, list.clone());
        let mut older = run(555, OLDER, "push", 15);
        older["run_attempt"] = json!(attempt);
        world.http.respond(200, older.to_string());
        if newer {
            world.http.respond(200, run(556, SHA, "push", 15).to_string());
        }
        world.look(&app).await;
        queue.pushed::<DeployWorkflowRun>().last().map(|job| job.run_id)
    };
    assert_eq!(ask(1, true).await, Some(556));
    // A person started the older one again: they want it.
    assert_eq!(ask(2, false).await, Some(555));

    // The older one is live, because only its message came.
    let release = &mut world.site.releases().first_or_fail().await?;
    update!(release {
        github_run_id: 555_u64,
        github_artifact_id: 9002_u64
    })
    .await?;
    let http = github(&app);
    world.http = http;
    world.token();
    world
        .http
        .respond(200, artifacts(&[(9002, 555, OLDER, 20), (9001, 556, SHA, 30)], "main"));
    world.http.respond(200, run(556, SHA, "push", 15).to_string());
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!((jobs.len(), jobs.last().unwrap().run_id), (3, 556));

    // With the newer one live, the older one stays away.
    update!(release {
        github_run_id: 556_u64,
        github_artifact_id: 9001_u64
    })
    .await?;
    world.token();
    world
        .http
        .respond(200, artifacts(&[(9002, 555, OLDER, 20), (9001, 556, SHA, 30)], "main"));
    world.http.respond(200, run(555, OLDER, "push", 15).to_string());
    world.look(&app).await;
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 3);
    Ok(())
}

/// Six runs failed after the good one. The first check asks for five, the next one goes on behind them.
#[laravel::test]
async fn failed_runs_do_not_hide_a_good_build(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let builds: Vec<_> = (0..7_u64)
        .map(|n| (9001 + n, 555 + n, SHA, 60 - 5 * i64::try_from(n).unwrap()))
        .collect();
    let mut failed = run(556, SHA, "push", 15);
    failed["conclusion"] = json!("failure");
    world.token();
    world.http.respond(200, artifacts(&builds, "main"));
    for _ in 0..5 {
        world.http.respond(200, failed.to_string());
    }
    world.look(&app).await;
    assert_eq!(world.asked(), 7);
    queue.assert_nothing_pushed();

    world.token();
    world.http.respond(200, artifacts(&builds, "main"));
    world.http.respond(200, failed.to_string());
    world.http.respond(200, run(555, SHA, "push", 50).to_string());
    world.look(&app).await;
    assert_eq!(world.asked(), 11);
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555]);
    Ok(())
}

/// Five older pushes were built after the newest one, whose message was lost. They must not hide it for ever.
#[laravel::test]
async fn builds_that_came_too_late_do_not_hide_the_newest_push(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let live = &mut world.site.releases().first_or_fail().await?;
    update!(live {
        github_run_id: 600_u64,
        github_artifact_id: 9000_u64
    })
    .await?;
    let mut builds = vec![(9001, 601, SHA, 60)];
    builds.extend((0..5_u64).map(|n| (9002 + n, 599 - n, OLDER, 50 - 5 * i64::try_from(n).unwrap())));
    world.token();
    world.http.respond(200, artifacts(&builds, "main"));
    for n in 0..5 {
        world.http.respond(200, run(595 + n, OLDER, "push", 15).to_string());
    }
    world.look(&app).await;
    queue.assert_nothing_pushed();

    world.token();
    world.http.respond(200, artifacts(&builds, "main"));
    world.http.respond(200, run(601, SHA, "push", 50).to_string());
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [601]);
    Ok(())
}

/// A pull request can wait for days until somebody allows its next job.
#[laravel::test]
async fn a_pull_request_that_still_runs_holds_up_nobody(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let mut waits = run(556, OLDER, "pull_request", 15);
    waits["status"] = json!("waiting");
    waits["conclusion"] = Value::Null;
    world.token();
    world
        .http
        .respond(200, artifacts(&[(9002, 556, OLDER, 20), (9001, 555, SHA, 30)], "main"));
    world.http.respond(200, waits.to_string());
    world.http.respond(200, run(555, SHA, "push", 15).to_string());
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555]);
    Ok(())
}

/// While the found build waited for the site, a person built an older push again, and that went live.
#[laravel::test]
async fn a_found_build_gives_way_to_a_run_started_again(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let _queue = queue::fake();
    let release = &mut world.site.releases().first_or_fail().await?;
    update!(release {
        github_run_id: 554_u64,
        github_artifact_id: 9002_u64
    })
    .await?;
    let deployment = &mut support::deployed(&world.site, release, DeploymentStatus::Succeeded).await?;
    update!(deployment {
        github_run_id: 554_u64,
        github_run_attempt: 2_u64
    })
    .await?;
    world.found(&app).await;
    assert_eq!(world.started().await?, 0);

    // Its first attempt is nothing that a person chose after this build.
    update!(deployment {
        github_run_attempt: 1_u64
    })
    .await?;
    world.found(&app).await;
    assert_eq!(world.started().await?, 1);
    Ok(())
}

/// The panel found the second attempt. The message of the first one comes after that, and its job would get the
/// artifact of the second one again.
#[laravel::test]
async fn a_late_message_does_not_deploy_the_next_attempt_again(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let _queue = queue::fake();
    let release = &mut world.site.releases().first_or_fail().await?;
    update!(release {
        sha: SHA,
        github_run_id: 555_u64,
        github_artifact_id: 9001_u64
    })
    .await?;
    let deployment = &mut support::deployed(&world.site, release, DeploymentStatus::Succeeded).await?;
    update!(deployment {
        github_run_id: 555_u64,
        github_run_attempt: 2_u64
    })
    .await?;
    support::github_answers_for_deploy(&world.http, SHA);
    app.job(DeployWorkflowRun {
        site: world.site.clone(),
        sha: SHA.into(),
        run_id: 555,
        run_attempt: Some(1),
        received_at: Some(laravel::now().timestamp()),
        installation_id: 77,
        message: String::new(),
        branch: Some("main".into()),
        found: None,
    })
    .await
    .assert_succeeded();
    assert_eq!(world.started().await?, 1);
    Ok(())
}

#[laravel::test]
async fn nobody_asks_for_a_site_that_cannot_deploy(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let queue = queue::fake();
    let site = &mut world.site;
    update!(site {
        removing_at: laravel::now()
    })
    .await?;
    world.look(&app).await;
    let site = &mut world.site;
    update!(site {
        removing_at: None::<laravel::time::Timestamp>,
        current_release_id: None::<u64>,
        setup_status: SetupStatus::Failed,
    })
    .await?;
    world.look(&app).await;
    assert_eq!(world.asked(), 0);
    queue.assert_nothing_pushed();
    Ok(())
}

/// Two sites of one branch, and one of another repository that the app may not see any more.
#[laravel::test]
async fn one_question_answers_for_all_sites_of_a_repository(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let (mut second, _) = support::site_with_releases(&world.team, 1).await?;
    let (mut gone, _) = support::site_with_releases(&world.team, 1).await?;
    let since = laravel::now().minus(1.day()).timestamp();
    update!(second {
        builds_since: since,
        repository: world.site.repository.to_uppercase(),
    })
    .await?;
    update!(gone {
        builds_since: since,
        repository: "aaa/gone",
    })
    .await?;
    let queue = queue::fake();
    world.token();
    world.http.respond(404, r#"{"message":"Not Found"}"#);
    world.http.respond(200, artifacts(&[(9001, 555, SHA, 20)], "main"));
    world.http.respond(200, run(555, SHA, "push", 15).to_string());
    world.look(&app).await;
    assert_eq!(world.asked(), 4);
    let mut sites: Vec<_> = queue
        .pushed::<DeployWorkflowRun>()
        .iter()
        .map(|job| job.site.id)
        .collect();
    sites.sort_unstable();
    assert_eq!(sites, [world.site.id, second.id]);
    Ok(())
}

#[laravel::test]
async fn a_check_ends_when_github_is_away(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    for number in 0..5 {
        let (mut site, _) = support::site_with_releases(&world.team, 1).await?;
        update!(site {
            repository: format!("acme/app-{number}")
        })
        .await?;
    }
    world.token();
    for _ in 0..3 {
        world.http.respond(503, r#"{"message":"Unavailable"}"#);
    }
    world.look(&app).await;
    assert_eq!(world.asked(), 4);

    // The next check begins behind the three that failed.
    world.token();
    for _ in 0..3 {
        world.http.respond(404, "{}");
    }
    let asked = world.asked();
    world.look(&app).await;
    let first = world.http.requests()[asked + 1].url.clone();
    assert!(first.contains("app-2") || first.contains("app-3"), "{first}");
    Ok(())
}

#[laravel::test]
async fn each_team_with_the_app_has_its_own_check(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let (_, other) = support::owner().await?;
    let mut without = support::github_app(&other).await?;
    update!(without {
        installation_id: None::<u64>
    })
    .await?;
    let queue = queue::fake();
    missed_builds::look_everywhere().await?;
    let checks: Vec<_> = queue.pushed::<LookForBuilds>().iter().map(|job| job.app.id).collect();
    assert_eq!(checks, [world.connected.id]);
    Ok(())
}
