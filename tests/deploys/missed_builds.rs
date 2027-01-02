//! GitHub's message about a build did not arrive, so the panel asks for the build itself.

use std::sync::Arc;

use app::actions::build_settings::{self, Changes};
use app::actions::deployments::{self, Actor, FoundBuild};
use app::actions::missed_builds;
use app::jobs::{DeployWorkflowRun, LookForBuilds, RunDeployment};
use app::models::{
    AuditLog, BuildsOn, Deployment, DeploymentStatus, GitHubApp, PHP_PROGRAM, Release, Runtime, SetupStatus, Site,
    SiteStatus, Team, User,
};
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
    owner: User,
    team: Team,
    connected: GitHubApp,
    site: Site,
}

/// A site that runs since yesterday.
async fn world(app: &Application) -> laravel::Result<World> {
    app.freeze_second();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        builds_since: laravel::now().minus(1.day())
    })
    .await?;
    let connected = support::github_app(&team).await?;
    Ok(World {
        http: github(app),
        owner,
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

/// (id of the artifact, its run, minutes ago)
type Built = (u64, u64, i64);

impl World {
    async fn look(&self, app: &Application) {
        app.job(LookForBuilds {
            app: self.connected.clone(),
        })
        .await
        .assert_succeeded();
    }

    fn asked(&self) -> usize {
        self.http.requests().len()
    }

    /// What GitHub answers from now on: these runs, and what they uploaded. The branch ends with the commit of
    /// the first run.
    fn has(&self, runs: &[Value], builds: &[Built]) {
        self.sees(&[(4242, &self.site.repository)]);
        let tip = runs.first().map_or(SHA, |run| run["head_sha"].as_str().unwrap());
        support::github_branch(&self.http, "main", tip);
        self.http.always("/compare/", 200, r#"{"status":"ahead"}"#);
        let builds: Vec<_> = builds
            .iter()
            .map(|(id, run, minutes)| (*run, *id, ago(*minutes)))
            .collect();
        support::github_runs(&self.http, runs, &builds);
    }

    /// The repositories that the app may read.
    fn sees(&self, repositories: &[(u64, &str)]) {
        let list: Vec<_> = repositories
            .iter()
            .map(|(id, name)| json!({ "id": id, "full_name": name, "private": true, "default_branch": "main" }))
            .collect();
        let list = json!({ "total_count": list.len(), "repositories": list });
        self.http.always("/installation/repositories", 200, list.to_string());
    }
}

fn ago(minutes: i64) -> String {
    laravel::now().minus(minutes.minutes()).timestamp().to_string()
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
    world.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(
        (
            job.site_id,
            job.sha.as_str(),
            job.run_id,
            job.run_attempt,
            job.installation_id,
            job.found.map(|found| found.artifact_id)
        ),
        (world.site.id, SHA, 555, Some(1), 77, Some(9001))
    );
    assert_eq!(job.message, "Show the price with tax");

    // The token may read, and only what the question needs.
    let token: Value = serde_json::from_slice(world.http.requests()[0].body.as_ref().unwrap())?;
    assert_eq!(
        token,
        json!({ "permissions": { "actions": "read", "contents": "read" } })
    );
    // The token, the repositories, two lists of runs, the artifacts of the new one, that run again and the branch.
    assert_eq!(world.asked(), 7);
    let since = laravel::now()
        .minus(7.days())
        .timestamp()
        .strftime("%Y-%m-%dT%H%%3A%M%%3A%SZ")
        .to_string();
    let list = format!("branch=main&event=push&status=success&per_page=100&page=1&created=%3E%3D{since}");
    let asked = world.http.requests()[2].url.clone();
    assert!(asked.ends_with(&list), "{asked}");

    // The job, and then the one of the message that came late after all.
    for found in [job.found, None] {
        app.job(DeployWorkflowRun {
            site_id: world.site.id,
            sha: SHA.into(),
            run_id: 555,
            run_attempt: Some(1),
            started_at: None,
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

    // The site knows the build now, so the next check asks for nothing behind the lists.
    let asked = world.asked();
    world.look(&app).await;
    assert_eq!(world.asked() - asked, 4);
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
        world.has(&[answer], &[(9001, 555, 5)]);
        world.look(&app).await;
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_pull_request_does_not_hide_the_build_below_it(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let mut fork = run(557, SHA, "push", 10);
    fork["head_repository"]["id"] = json!(999);
    world.has(
        &[fork, run(556, SHA, "pull_request", 15), run(555, OLDER, "push", 25)],
        &[(9003, 557, 12), (9002, 556, 20), (9001, 555, 30)],
    );
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555]);
    Ok(())
}

#[laravel::test]
async fn builds_that_the_site_does_not_want_stay_where_they_are(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let queue = queue::fake();
    // Of another branch, and of before the site wanted them. Older ones are not in GitHub's answer.
    for (n, branch, minutes) in [(1, "next", 20), (2, "main", 2 * 24 * 60)] {
        let mut run = run(555 + n, SHA, "push", minutes);
        run["head_branch"] = json!(branch);
        world.has(&[run], &[(9001 + n, 555 + n, minutes)]);
        world.look(&app).await;
        queue.assert_nothing_pushed();
    }
    let site = &mut world.site;
    update!(site {
        builds_since: laravel::now().minus(3.days())
    })
    .await?;
    world.look(&app).await;
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 1);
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
    world.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
    world.look(&app).await;
    assert!(queue.pushed::<DeployWorkflowRun>().is_empty());

    // Built after it.
    app.travel(1.hour());
    world.has(&[run(556, SHA, "push", 15)], &[(9002, 556, 20)]);
    world.look(&app).await;
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 1);
    Ok(())
}

impl World {
    /// The job for build 555, which the panel found 20 minutes after its artifact was made.
    async fn found(&self, app: &Application) {
        self.tried(app).await.assert_succeeded();
    }

    async fn tried(&self, app: &Application) -> laravel::testing::TestJobResult {
        self.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
        app.job(DeployWorkflowRun {
            site_id: self.site.id,
            sha: SHA.into(),
            run_id: 555,
            run_attempt: Some(1),
            started_at: None,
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
    world.has(&[run(555, SHA, "push", 15)], &[(9002, 555, 20)]);
    app.job(DeployWorkflowRun {
        site_id: world.site.id,
        sha: SHA.into(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: None,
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

/// The build of the older push took longer, so its run ended later.
#[laravel::test]
async fn the_newest_push_goes_live_and_not_the_last_build(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let builds = [(9002, 555, 20), (9001, 556, 30)];
    let runs = |attempt: u64| {
        let mut older = run(555, OLDER, "push", 15);
        older["run_attempt"] = json!(attempt);
        [run(556, SHA, "push", 25), older]
    };
    world.has(&runs(1), &builds);
    world.look(&app).await;
    let last = || queue.pushed::<DeployWorkflowRun>().last().map(|job| job.run_id);
    assert_eq!(last(), Some(556));
    // A person started the older one again: they want it.
    world.has(&runs(2), &builds);
    world.look(&app).await;
    assert_eq!(last(), Some(555));

    // The older one is live, because only its message came.
    let release = &mut world.site.releases().first_or_fail().await?;
    update!(release {
        github_run_id: 555_u64,
        github_artifact_id: 9002_u64
    })
    .await?;
    world.has(&runs(1), &builds);
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!((jobs.len(), jobs.last().unwrap().run_id), (3, 556));

    // With the newer one live, the older one stays away.
    update!(release {
        github_run_id: 556_u64,
        github_artifact_id: 9001_u64
    })
    .await?;
    world.look(&app).await;
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 3);
    Ok(())
}

/// Six runs of other workflows ended after the build. The first check asks for five, the next one goes on
/// behind them.
#[laravel::test]
async fn other_workflows_do_not_hide_a_build(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let runs: Vec<_> = (0..7)
        .map(|n| run(561 - n, SHA, "push", 15 + n.cast_signed()))
        .collect();
    world.has(&runs, &[(9001, 555, 30)]);
    world.look(&app).await;
    assert_eq!(world.asked(), 4 + 5);
    queue.assert_nothing_pushed();

    world.look(&app).await;
    assert_eq!(world.asked(), 9 + 4 + 4);
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555]);
    Ok(())
}

/// Runs the job that was queued last, and says for which run it is.
async fn work_last(app: &Application, queue: &queue::QueueFake) -> u64 {
    let (run_id, outcome) = work(app, queue).await;
    outcome.assert_succeeded();
    run_id
}

async fn work(app: &Application, queue: &queue::QueueFake) -> (u64, laravel::testing::TestJobResult) {
    let job = queue.pushed::<DeployWorkflowRun>().pop().unwrap();
    let outcome = app
        .job(DeployWorkflowRun {
            site_id: job.site_id,
            sha: job.sha.clone(),
            message: job.message.clone(),
            branch: job.branch.clone(),
            ..*job
        })
        .await;
    (job.run_id, outcome)
}

/// Somebody deleted what the newest run made, after a check had seen it. The one before is still there.
#[laravel::test]
async fn a_build_that_is_gone_does_not_hide_the_one_before(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let runs = [run(556, SHA, "push", 1), run(555, SHA, "push", 15)];
    world.has(&runs, &[(9002, 556, 1), (9001, 555, 20)]);
    world.look(&app).await;
    queue.assert_nothing_pushed();

    app.travel(5.minutes());
    world.has(&runs, &[(9001, 555, 25)]);
    world.look(&app).await;
    assert_eq!(work_last(&app, &queue).await, 556);
    assert_eq!(world.started().await?, 0);

    world.look(&app).await;
    assert_eq!(work_last(&app, &queue).await, 555);
    assert_eq!(world.started().await?, 1);
    Ok(())
}

/// The same, when the site was busy at first, so the build that is gone was saved as a release. The older push took
/// longer to build, and GitHub lists what somebody deleted no more.
#[laravel::test]
async fn a_release_whose_build_is_gone_does_not_hide_the_one_before(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.has(&[run(556, SHA, "push", 15)], &[(9002, 556, 20)]);
    world.look(&app).await;
    let site = Site::query().filter(Site::id.eq(world.site.id));
    update!(site.clone() { setup_status: SetupStatus::Running }).await?;
    let (run_id, busy) = work(&app, &queue).await;
    busy.assert_released_after(30.seconds());
    assert_eq!(run_id, 556);
    let saved = Release::query().filter(Release::github_run_id.eq(556_u64));
    let release = saved.clone().first_or_fail().await?;
    let deploys = Deployment::query().filter(Deployment::release_id.eq(release.id));
    assert!(!deploys.exists().await?);
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;

    world.has(&[run(555, SHA, "push", 5)], &[(9001, 555, 5)]);
    world.http.always("/actions/runs/556", 404, "{}");
    assert_eq!(work_last(&app, &queue).await, 556);
    assert!(!saved.exists().await?);
    world.look(&app).await;
    assert_eq!(work_last(&app, &queue).await, 555);
    assert_eq!(world.started().await?, 1);
    Ok(())
}

/// Then a busy branch does not begin again with the same runs.
#[laravel::test]
async fn a_run_without_a_build_is_not_asked_for_again(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.has(&[run(556, SHA, "push", 15)], &[]);
    let artifacts = || {
        let asked = world.http.requests();
        asked.iter().filter(|one| one.url.contains("/artifacts")).count()
    };
    world.look(&app).await;
    app.travel(6.days());
    world.look(&app).await;
    assert_eq!(artifacts(), 1);
    queue.assert_nothing_pushed();
    Ok(())
}

/// The list says that the run ended well. Then somebody started it again, and the new attempt has uploaded its
/// build already but is not at its end.
#[laravel::test]
async fn a_run_that_was_started_again_after_the_list_waits_for_its_end(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.has(&[run(555, SHA, "push", 15)], &[(9002, 555, 1)]);
    let answers = |attempt: u64, status: &str, conclusion: Value| {
        let mut now = run(555, SHA, "push", 1);
        now["run_attempt"] = json!(attempt);
        now["status"] = json!(status);
        now["conclusion"] = conclusion;
        // Not the artifacts: their address is longer.
        world.http.always("/actions/runs/555", 200, now.to_string());
        let builds = [(555, 9002, ago(1))];
        let list = json!({ "total_count": 1, "artifacts": builds.map(|(run, id, made_at)| json!({
            "id": id, "name": format!("sokmo-{SHA}"), "size_in_bytes": 1, "expired": false, "created_at": made_at,
            "archive_download_url": "https://api.github.com/x", "workflow_run": { "id": run, "head_sha": SHA },
        })) });
        world.http.always("/runs/555/artifacts", 200, list.to_string());
    };
    let job = || DeployWorkflowRun {
        site_id: world.site.id,
        sha: SHA.into(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: None,
        received_at: None,
        installation_id: 77,
        message: String::new(),
        branch: Some("main".into()),
        found: None,
    };
    let url = format!("/sites/{}/deploy", world.site.public_id);
    world.site.releases().delete().await?;
    for (attempt, status, conclusion) in [
        (2, "in_progress", Value::Null),
        (2, "completed", json!("failure")),
        (2, "completed", json!("success")),
    ] {
        answers(attempt, status, conclusion);
        world.look(&app).await;
        queue.assert_nothing_pushed();
        app.job(job()).await.assert_succeeded();
        assert_eq!(world.started().await?, 0, "{attempt} {status}");
        let plan = app.get(&url).acting_as(&world.owner).await.json();
        assert_eq!(
            plan["error"],
            "Sokmo found no build of main to deploy in the newest runs on GitHub. Look in the Actions tab of the \
             repository."
        );
    }
    answers(1, "completed", json!("success"));
    let plan = app.get(&url).acting_as(&world.owner).await.json();
    assert_eq!(plan["artifact_id"], 9002);
    app.job(job()).await.assert_succeeded();
    assert_eq!(world.started().await?, 1);
    Ok(())
}

/// While GitHub answered about a build of `main`, a person chose another branch.
#[laravel::test]
async fn a_build_of_the_branch_from_before_does_not_start(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let release = world.site.releases().first_or_fail().await?;
    update!(Site::query().filter(Site::id.eq(world.site.id)) { branch: "production" }).await?;
    let build = deployments::Build {
        run_id: 555,
        run_attempt: 1,
        started_at: None,
        received_at: None,
        found: None,
    };
    let refused = deployments::deploy_build(&world.site, &release, build)
        .await
        .unwrap_err();
    assert!(refused.is::<deployments::NotForThisSite>(), "{refused}");
    queue.assert_nothing_pushed();
    Ok(())
}

/// Other branches and pull requests made 150 newer builds.
#[laravel::test]
async fn the_builds_of_others_do_not_hide_the_one_of_the_branch(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    world.has(&[run(555, SHA, "push", 600)], &[(9001, 555, 610)]);
    let others: Vec<_> = (0..100)
        .map(|n| {
            json!({
                "id": 9900 - n, "name": format!("sokmo-{OLDER}"), "size_in_bytes": 1, "expired": false,
                "archive_download_url": "https://api.github.com/x", "created_at": ago(n),
                "workflow_run": { "id": 900 - n, "head_branch": "next", "head_sha": OLDER },
            })
        })
        .collect();
    let others = json!({ "total_count": 151, "artifacts": others });
    world.http.always("/actions/artifacts?", 200, others.to_string());
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555]);
    Ok(())
}

/// A tag called `main` gives its runs that name. Its commit is not on the branch, and it hides nothing.
#[laravel::test]
async fn the_run_of_a_tag_does_not_count_as_one_of_the_branch(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let runs = [run(555, SHA, "push", 25), run(556, OLDER, "push", 15)];
    world.has(&runs, &[(9001, 555, 30), (9002, 556, 20)]);
    world
        .http
        .always(format!("/compare/{OLDER}...{SHA}?"), 200, r#"{"status":"diverged"}"#);
    world.look(&app).await;
    world.look(&app).await;
    let jobs = queue.pushed::<DeployWorkflowRun>();
    assert_eq!(jobs.iter().map(|job| job.run_id).collect::<Vec<_>>(), [555, 555]);
    let compared = world
        .http
        .requests()
        .iter()
        .filter(|one| one.url.contains("/compare/"))
        .count();
    assert_eq!(compared, 1, "the answer is remembered");
    Ok(())
}

/// The owner gave the repository away by its name, or gave it a new one. The number decides.
#[laravel::test]
async fn a_site_follows_its_repository_and_not_the_name(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let queue = queue::fake();
    let of_site = async || -> laravel::Result<(String, Option<u64>)> {
        let site = Site::find_or_fail(world.site.id).await?;
        Ok((site.repository, site.repository_id))
    };
    let name = world.site.repository.clone();
    world.has(&[], &[]);
    world.look(&app).await;
    assert_eq!(of_site().await?, (name.clone(), Some(4242)));

    // A new name in the team's account. Somebody else has the old one, which the app does not see.
    world.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
    world.sees(&[(7, "acme/other"), (4242, "acme/new-name")]);
    let asked = world.asked();
    world.look(&app).await;
    assert_eq!(of_site().await?, ("acme/new-name".into(), Some(4242)));
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 1);
    let requests = world.http.requests();
    let of_runs = requests[asked..].iter().filter(|one| one.url.contains("/actions/"));
    assert!(of_runs.clone().count() == 4 && of_runs.clone().all(|one| one.url.contains("/acme/new-name/")));

    // Not among the repositories of the app: nobody asks for it.
    world.sees(&[(7, "acme/other")]);
    let asked = world.asked();
    world.look(&app).await;
    assert_eq!(world.asked() - asked, 2);

    // Another one that has the name now is not the one of the site, and the site says so.
    let owner = &world.owner;
    let url = format!("/sites/{}", world.site.public_id);
    let lost = async || {
        app.get(&url)
            .acting_as(owner)
            .await
            .assert_inertia()
            .prop("site.repository_lost")
            .cloned()
    };
    world.sees(&[(8, "acme/new-name")]);
    world.look(&app).await;
    assert_eq!(of_site().await?, ("acme/new-name".into(), Some(4242)));
    assert_eq!(lost().await, Some(json!(true)));
    assert_eq!(queue.pushed::<DeployWorkflowRun>().len(), 1);

    // The app may read the old one again.
    world.sees(&[(8, "acme/new-name"), (4242, "acme/shop-before")]);
    world.look(&app).await;
    assert_eq!(of_site().await?, ("acme/shop-before".into(), Some(4242)));
    assert_eq!(lost().await, Some(json!(false)));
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
    let mut runs = vec![run(601, SHA, "push", 55)];
    let mut builds = vec![(9001, 601, 60)];
    for n in 0..5_u64 {
        let minutes = 50 - 5 * n.cast_signed();
        runs.push(run(599 - n, OLDER, "push", minutes));
        builds.push((9002 + n, 599 - n, minutes));
    }
    world.has(&runs, &builds);
    world.look(&app).await;
    queue.assert_nothing_pushed();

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
    world.has(&[run(555, SHA, "push", 15), waits], &[(9002, 556, 20), (9001, 555, 30)]);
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

    // It is live also when its check failed.
    update!(deployment {
        status: DeploymentStatus::Failed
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

/// The same, but the worker of that run died, and the server did not say yet which release is live.
#[laravel::test]
async fn a_found_build_waits_while_a_run_started_again_can_be_live(app: Application) -> laravel::Result<()> {
    let mut world = world(&app).await?;
    let _queue = queue::fake();
    let mut before = world.site.releases().first_or_fail().await?;
    support::built_by_run(&mut before, 553).await?;
    let mut again = Release::factory().for_(Release::site, &world.site).create().await?;
    update!(again {
        github_run_id: 554_u64,
        github_artifact_id: 9002_u64
    })
    .await?;
    let mut lost = support::deployed(&world.site, &again, DeploymentStatus::Failed).await?;
    update!(lost {
        github_run_id: 554_u64,
        github_run_attempt: 2_u64
    })
    .await?;
    let site = &mut world.site;
    update!(site {
        status: SiteStatus::Down,
        current_release_id: None::<u64>,
    })
    .await?;
    world.tried(&app).await.assert_released_after(30.seconds());
    assert_eq!(world.started().await?, 0);
    // Deploy now does not offer it either, and a window that still shows it is refused.
    let url = format!("/sites/{}/deploy", world.site.public_id);
    let plan = app.get(&url).acting_as(&world.owner).await.json();
    let error = plan["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("still asking the server which release is live"),
        "{plan}"
    );
    let refused = app
        .post(&url)
        .acting_as(&world.owner)
        .json(json!({ "sha": SHA, "artifact_id": 9001, "branch": "main" }))
        .await
        .json();
    assert_eq!(refused["errors"]["deploy"], json!([error]), "{refused}");
    assert_eq!(world.started().await?, 0);

    // It is live after all. Or it never went live.
    for (live, started) in [(&again, 0), (&before, 1)] {
        let site = &mut world.site;
        update!(site { current_release: live }).await?;
        world.found(&app).await;
        assert_eq!(world.started().await?, started);
    }
    Ok(())
}

/// The last deploy lost its worker, so nobody knows what is live. What a person did after this build is known, and no
/// answer of the server changes that.
#[laravel::test]
async fn a_found_build_that_nobody_wants_does_not_wait_for_the_live_release(app: Application) -> laravel::Result<()> {
    let cases = [
        ("an older run was started again", 553_u64),
        ("somebody went back", 556),
        ("somebody deployed it", 556),
    ];
    let mut reasons = Vec::new();
    for (case, last) in cases {
        let mut world = world(&app).await?;
        let _queue = queue::fake();
        let mut before = world.site.releases().first_or_fail().await?;
        support::built_by_run(&mut before, 552).await?;
        let mut other = Release::factory().for_(Release::site, &world.site).create().await?;
        match case {
            "an older run was started again" => {
                update!(other {
                    github_run_id: 554_u64,
                    github_artifact_id: 9002_u64
                })
                .await?;
                let mut again = support::deployed(&world.site, &other, DeploymentStatus::Succeeded).await?;
                update!(again {
                    github_run_id: 554_u64,
                    github_run_attempt: 2_u64
                })
                .await?;
            }
            "somebody went back" => {
                let site = &mut world.site;
                update!(site {
                    builds_since: laravel::now()
                })
                .await?;
            }
            _ => {
                update!(other {
                    sha: SHA,
                    build_id: 9001_u64,
                    github_run_id: 555_u64,
                    github_artifact_id: 9001_u64
                })
                .await?;
                support::deployed(&world.site, &other, DeploymentStatus::Failed).await?;
            }
        }
        let mut lost = Release::factory().for_(Release::site, &world.site).create().await?;
        support::built_by_run(&mut lost, last).await?;
        support::loses_its_worker(&world.site, &lost).await?;

        world.tried(&app).await;
        assert_eq!(world.started().await?, 0, "{case}");
        let entry = AuditLog::query()
            .filter(AuditLog::action.eq("deploy") & AuditLog::team_id.eq(world.team.id))
            .filter(AuditLog::result.is_in(["waiting", "skipped"]))
            .first_or_fail()
            .await?;
        reasons.push((case, entry.result.clone(), entry.meta.unwrap()["reason"].clone()));
    }
    let skipped = "Somebody chose another release or branch after this build.";
    assert_eq!(
        reasons,
        cases.map(|(case, _)| (case, "skipped".to_owned(), json!(skipped)))
    );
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
    world.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
    app.job(DeployWorkflowRun {
        site_id: world.site.id,
        sha: SHA.into(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: None,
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

/// The workflow file can still be in the repository, and GitHub Actions then builds each push too.
#[laravel::test]
async fn a_site_that_its_server_builds_gets_no_build_from_github(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut world = world(&app).await?;
    let mut site = world.site.clone();
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.5",
        binary_name: PHP_PROGRAM,
        builds_on: BuildsOn::Server
    })
    .await?;
    world.look(&app).await;
    assert_eq!(world.asked(), 0);

    build_settings::save(
        &world.owner,
        &site,
        Changes {
            builds_on: Some(BuildsOn::Github),
            ..Default::default()
        },
    )
    .await?;
    world.site = Site::find_or_fail(site.id).await?;
    // Made while the server still built.
    world.has(&[run(555, SHA, "push", 5)], &[(9001, 555, 5)]);
    world.look(&app).await;
    queue.assert_not_pushed::<DeployWorkflowRun>();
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
    world.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
    world.look(&app).await;
    assert_eq!(world.asked(), 7);
    let mut sites: Vec<_> = queue
        .pushed::<DeployWorkflowRun>()
        .iter()
        .map(|job| job.site_id)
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
    world.has(&[], &[]);
    let names: Vec<_> = (0..5).map(|n| format!("acme/app-{n}")).collect();
    let mut all: Vec<_> = (0..).zip(&names).map(|(n, name)| (n, name.as_str())).collect();
    all.push((4242, &world.site.repository));
    world.sees(&all);
    world.http.always("/actions/runs?", 503, r#"{"message":"Unavailable"}"#);
    world.look(&app).await;
    assert_eq!(world.asked(), 2 + 3);

    // The next check begins behind the three that failed.
    let asked = world.asked();
    world.look(&app).await;
    let first = world.http.requests()[asked + 2].url.clone();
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

#[laravel::test]
async fn a_missed_build_is_found_after_the_move(app: Application) -> laravel::Result<()> {
    use app::models::{MoveState, Server, SiteMove};

    let world = world(&app).await?;
    let queue = queue::fake();
    world.has(&[run(555, SHA, "push", 15)], &[(9001, 555, 20)]);
    let to = Server::factory().recycle(&world.team).create().await?;
    let row = laravel::model::create!(SiteMove {
        team_id: world.team.id,
        site_id: world.site.id,
        from_server_id: world.site.server_id,
        to_server_id: to.id,
        user_id: world.owner.id,
        state: MoveState::Open,
        started_at: laravel::now(),
    })
    .await?;
    world.look(&app).await;
    world.look(&app).await;
    queue.assert_not_pushed::<DeployWorkflowRun>();
    assert_eq!(world.asked(), 0);
    app::actions::site_move::finish(&row).await?;
    world.look(&app).await;
    queue.assert_pushed_times::<DeployWorkflowRun>(1);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == world.site.id && job.run_id == 555);
    Ok(())
}
