//! A Laravel PHP site that its own server builds: from the push to the release that the deploy takes.

use std::sync::Arc;

use app::actions::recovery;
use app::actions::server_builds;
use app::jobs::{BuildSite, RunDeployment};
use app::models::{
    AuditLog, BuildCommands, BuildState, BuildsOn, Deployment, DeploymentStatus, DeploymentStep, Membership, NextPush,
    Release, Runtime, Server, ServerMetric, SetupStatus, Site, SiteBuild, StepStatus, Team, TeamRole, User,
};
use app::services::github::GitHub;
use app::services::jobs::Next;
use app::services::remote::Remote;
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::job::{JobRequest, JobWork};
use sokmo_engine::{FakeResponse, FakeRunner};
use sokmo_github::FakeHttpClient;
use sokmo_github::webhook::sign;

use crate::support::lost_answers::{app_that_loses_answers, ready};
use crate::support::{self, FakeRemote};

pub const FIRST: &str = "1111111111111111111111111111111111111111";
pub const SECOND: &str = "2222222222222222222222222222222222222222";
const THIRD: &str = "3333333333333333333333333333333333333333";
const LINK: &str = "https://codeload.example/acme/shop/legacy.tar.gz/x?token=very-secret";
pub const TOKEN: &str = r#"{"token":"ghs_test","expires_at":"2026-12-25T12:00:00Z"}"#;

/// A PHP site that serves, on a server whose agent can build.
pub async fn shop(team: &Team) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.5",
        binary_name: app::models::PHP_PROGRAM,
        setup_status: SetupStatus::Ok,
        builds_on: BuildsOn::Server,
        // Long before the pushes of the tests.
        builds_since: laravel::time::Timestamp::from_second(-3600)?,
    })
    .await?;
    on_agent(site.server_id, "0.17.0").await?;
    Ok(site)
}

pub async fn on_agent(server_id: u64, version: &str) -> laravel::Result<Server> {
    let mut server = Server::find_or_fail(server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: version,
    })
    .await?;
    Ok(server)
}

pub async fn team() -> laravel::Result<(User, Team)> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    Ok((user, team))
}

pub fn push(site: &Site, branch: &str, sha: &str, at: i64) -> String {
    json!({
        "ref": format!("refs/heads/{branch}"), "before": FIRST, "after": sha, "created": false, "deleted": false,
        "forced": false,
        "commits": [], "compare": "https://github.com/x/y/compare/1", "pusher": { "name": "ada" },
        "head_commit": {
            "id": sha, "message": format!("Change {}\n\nMore words", &sha[..1]), "timestamp": "2026-12-25T10:00:00Z",
            "url": "https://github.com/x/y/commit/1", "author": { "name": "Ada" }
        },
        "repository": { "id": 1296269, "name": "y", "full_name": site.repository.to_uppercase(), "pushed_at": at },
        "installation": { "id": 77 },
    })
    .to_string()
}

pub async fn deliver(app: &Application, delivery: &str, body: &str) -> TestResponse {
    app.post("/webhooks/github")
        .header("content-type", "application/json")
        .header("x-github-event", "push")
        .header("x-github-delivery", delivery)
        .header(
            "x-hub-signature-256",
            sign(support::WEBHOOK_SECRET.as_bytes(), body.as_bytes()),
        )
        .body(body.to_owned())
        .await
}

pub fn github(app: &Application) -> (GitHub, Arc<FakeHttpClient>) {
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(Arc::clone(&http)));
    (GitHub::fake(Arc::clone(&http)), http)
}

pub fn head(http: &FakeHttpClient, sha: &str) {
    http.respond(201, TOKEN);
    http.respond(
        200,
        json!({ "name": "main", "commit": { "sha": sha, "commit": { "message": "Newest" } } }).to_string(),
    );
}

/// GitHub answers that the branch is not there.
pub fn no_branch(http: &FakeHttpClient) {
    http.respond(201, TOKEN);
    http.respond(404, r#"{"message":"Branch not found"}"#);
}

pub fn code(http: &FakeHttpClient) {
    http.respond(201, TOKEN);
    http.redirect(302, LINK);
}

pub fn answer(state: &str, step: &str, more: Value) -> FakeResponse {
    let mut status = json!({
        "answer": "job", "id": "x", "kind": "build", "state": state, "step": step, "started_at": 1, "updated_at": 9,
        "finished_at": (state != "running").then_some(9), "bytes": 0, "problem": null
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        status[key] = value.clone();
    }
    FakeResponse::ok().stdout(status.to_string())
}

pub fn lines(next: u64, lines: &[(&str, &str)]) -> FakeResponse {
    let lines: Vec<_> = lines
        .iter()
        .map(|(step, text)| json!({ "step": step, "text": text }))
        .collect();
    FakeResponse::ok().stdout(json!({ "next": next, "more": false, "lines": lines }).to_string())
}

/// A server that takes a build.
pub fn server_that_builds() -> FakeRemote {
    let remote = FakeRemote::new();
    now(&remote.runner, []);
    remote
}

/// What the server answers from now on. The first rule of the fake wins, so these come before the usual ones.
pub fn now<const N: usize>(runner: &FakeRunner, answers: [(&str, FakeResponse); N]) {
    runner.forget_answers();
    for (key, response) in answers {
        runner.on_key(key, response);
    }
    runner
        .on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
        )
        .on_key("build.start", answer("running", "starting", json!({})))
        .on_key("build.status", answer("running", "getting_code", json!({})))
        .on_key("build.log", lines(0, &[]))
        .on_key("build.stop", answer("stopped", "getting_code", json!({})));
}

pub fn count(remote: &FakeRemote, key: &str) -> usize {
    remote.runner.keys().iter().filter(|ran| *ran == key).count()
}

pub async fn build_of(site: &Site) -> laravel::Result<SiteBuild> {
    SiteBuild::query()
        .filter(SiteBuild::site_id.eq(site.id))
        .order_by(SiteBuild::id.desc())
        .first_or_fail()
        .await
}

pub async fn deploy_of(build: &SiteBuild) -> laravel::Result<Deployment> {
    Deployment::find_or_fail(build.deployment_id).await
}

pub async fn sha_of(build: &SiteBuild) -> laravel::Result<String> {
    Ok(Release::find_or_fail(deploy_of(build).await?.release_id).await?.sha)
}

pub async fn queued(site: &Site, sha: &str) -> laravel::Result<SiteBuild> {
    let mut site = Site::find_or_fail(site.id).await?;
    let commit = NextPush {
        sha: sha.to_owned(),
        message: "A change".to_owned(),
        unsure_since: None,
    };
    update!(site {
        next_push: Some(Json(commit))
    })
    .await?;
    server_builds::begin(site.id).await?;
    build_of(&site).await
}

async fn fails(
    remote: &FakeRemote,
    github: &GitHub,
    build: &SiteBuild,
    step: &str,
    problem: Value,
) -> laravel::Result<()> {
    now(&remote.runner, [("build.status", answer("failed", step, problem))]);
    assert_eq!(server_builds::advance(remote, github, build.id).await?, Next::Over);
    Ok(())
}

async fn page(app: &Application, user: &User, deployment: &Deployment) -> Value {
    props(app, user, &format!("/deployments/{}", deployment.public_id)).await
}

pub async fn props(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    json!(response.assert_ok().assert_inertia().page().props)
}

#[laravel::test]
async fn a_push_makes_one_deploy_however_often_it_is_told(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let mut other = shop(&team).await?;
    update!(other {
        repository: site.repository.as_str(),
        builds_on: BuildsOn::Github,
    })
    .await?;

    let body = push(&site, &site.branch, FIRST, 100);
    deliver(&app, "p-1", &body).await.assert_status(202);
    deliver(&app, "p-1", &body).await.assert_ok();
    // GitHub, or a person, sends the same push with another number.
    deliver(&app, "p-2", &body).await.assert_ok();
    deliver(&app, "p-3", &push(&site, "feature", SECOND, 101))
        .await
        .assert_ok();
    let gone = push(&site, &site.branch, SECOND, 102).replace("\"deleted\":false", "\"deleted\":true");
    deliver(&app, "p-4", &gone).await.assert_ok();

    assert_eq!(SiteBuild::query().count().await?, 1);
    let build = build_of(&site).await?;
    assert_eq!(
        (sha_of(&build).await?.as_str(), build.state),
        (FIRST, BuildState::Waiting)
    );
    let deployment = deploy_of(&build).await?;
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
    let first: Vec<_> = steps[..5]
        .iter()
        .map(|step| (step.position, step.key.as_str()))
        .collect();
    assert_eq!(
        first,
        [
            (-3, "build_code"),
            (-2, "build_packages"),
            (-1, "build_prepare"),
            (0, "build_pack"),
            (1, "download")
        ]
    );
    queue.assert_pushed_times::<BuildSite>(1);
    queue.assert_not_pushed::<RunDeployment>();
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    Ok(())
}

#[laravel::test]
async fn the_newest_push_wins_and_the_build_that_runs_goes_on(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();

    deliver(&app, "p-1", &push(&site, &site.branch, FIRST, 100))
        .await
        .assert_status(202);
    let build = build_of(&site).await?;
    let before = deploy_of(&build).await?.release_id;
    deliver(&app, "p-2", &push(&site, &site.branch, SECOND, 101))
        .await
        .assert_status(202);
    assert_eq!(sha_of(&build).await?, SECOND);
    assert_eq!(SiteBuild::query().count().await?, 1);
    assert!(Release::find(before).await?.is_none());
    // A message that was held up does not bring an older commit back.
    deliver(&app, "p-0", &push(&site, &site.branch, FIRST, 99))
        .await
        .assert_ok();
    assert_eq!(sha_of(&build).await?, SECOND);

    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let third = "3".repeat(40);
    deliver(&app, "p-3", &push(&site, &site.branch, &third, 102))
        .await
        .assert_status(202);
    assert_eq!(sha_of(&build).await?, SECOND);
    assert_eq!(Site::find_or_fail(site.id).await?.next_push.unwrap().sha, third);

    // When it ends, the push that waited begins.
    fails(
        &remote,
        &hub,
        &build,
        "preparing_app",
        json!({ "problem": "build_command_failed" }),
    )
    .await?;
    let next = build_of(&site).await?;
    assert_ne!(next.id, build.id);
    assert_eq!(sha_of(&next).await?, third);
    Ok(())
}

#[laravel::test]
async fn a_build_ends_in_the_deploy_of_today_and_shows_no_secret(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        composer_auth: Some(r#"{"github-oauth":{"github.com":"package-token-1"}}"#.to_owned()),
        environment: "API_KEY=value-of-nobody\nVITE_API_URL=value-of-nobody",
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    assert_eq!(build.memory_mib, 600);

    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let start = remote
        .runner
        .history()
        .into_iter()
        .find(|ran| ran.key == "build.start")
        .unwrap();
    assert!(!start.script.contains("very-secret") && !start.display.contains("very-secret"));
    let request: JobRequest = serde_json::from_slice(start.stdin.as_deref().unwrap()).unwrap();
    let sent = String::from_utf8_lossy(start.stdin.as_deref().unwrap());
    assert!(!sent.contains("ghs_test"));
    // A build gets nothing of the site's environment.
    assert!(!sent.contains("value-of-nobody") && !start.script.contains("value-of-nobody"));
    let JobWork::Build(work) = &request.work else {
        panic!("not a build")
    };
    assert_eq!((work.code.as_str(), work.site), (LINK, site.id));
    assert_eq!(request.limits.memory_mib, 600);

    let status = answer(
        "running",
        "installing_packages",
        json!({
            "build": { "steps": [{ "step": "getting_code", "ms": 1200 }], "peak_mib": 210 },
            "composer": { "now": "2.9.3", "before": null }
        }),
    );
    let printed = lines(
        40,
        &[
            ("getting_code", "Got the code"),
            ("installing_packages", "using package-token-1 now"),
        ],
    );
    now(&remote.runner, [("build.status", status), ("build.log", printed)]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    // The same lines again: the place where it read to is known.
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let steps = deploy_of(&build)
        .await?
        .steps()
        .order_by(DeploymentStep::position)
        .get()
        .await?;
    assert_eq!((steps[0].status, steps[0].duration_ms), (StepStatus::Ok, Some(1200)));
    assert_eq!(steps[0].output, "Got the code\n");
    assert_eq!(steps[1].status, StepStatus::Running);
    assert!(steps[1].output.starts_with("using ") && !steps[1].output.contains("package-token-1"));
    assert_eq!(steps[1].output.lines().count(), 1);
    app.assert_database_has(
        "server_composers",
        json!({ "server_id": site.server_id, "version": "2.9.3" }),
    )
    .await;

    let done = [
        "getting_code",
        "installing_packages",
        "preparing_app",
        "packing_release",
    ];
    let done: Vec<_> = done.iter().map(|step| json!({ "step": step, "ms": 1200 })).collect();
    let status = answer(
        "succeeded",
        "packing_release",
        json!({
            "build": { "steps": done, "peak_mib": 340, "release": { "sha256": "ab".repeat(32), "bytes": 5_000_000 } }
        }),
    );
    now(
        &remote.runner,
        [("build.status", status), ("build.log", lines(40, &[]))],
    );
    queue.assert_not_pushed::<RunDeployment>();
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    queue.assert_pushed_where::<RunDeployment>(|job| job.deployment.id == build.deployment_id);
    let build = build_of(&site).await?;
    assert_eq!((build.state, build.peak_mib), (BuildState::Built, Some(340)));
    assert_eq!(
        server_builds::packed(build.deployment_id).await?,
        build.job_id.map(|job| job.to_string())
    );
    let deployment = deploy_of(&build).await?;
    assert_eq!(deployment.status, DeploymentStatus::Queued);
    let release = Release::find_or_fail(deployment.release_id).await?;
    assert_eq!(
        release.path,
        format!("{}/releases/{FIRST}-{}", site.base_dir(), release.build_id.unwrap())
    );

    // The next build tells the server what this one needed.
    let props = page(&app, &user, &deployment).await;
    assert_eq!(props["build"]["state"], "built");
    assert_eq!(props["build"]["can_stop"], false);
    assert!(!props.to_string().contains("very-secret"));
    let rows = laravel::db::query!("SELECT count(*) FROM site_builds WHERE site_builds::text LIKE '%very-secret%'");
    let (told,): (i64,) = rows.select_one_as().await?.unwrap();
    assert_eq!(told, 0);
    Ok(())
}

/// The deploy takes the release of the build from the server, and its own commands run around the switch.
#[laravel::test]
async fn the_release_of_a_build_goes_live_and_own_commands_decide(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        build_commands: Some(BuildCommands {
            before_live: Some("php artisan one".into()),
            after_live: Some("php artisan two".into()),
            ..Default::default()
        })
    })
    .await?;
    let old = site.current_release_id.unwrap();
    let old_folder = Release::find_or_fail(old).await?.folder();
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let runner = remote.runner();
    let mut same = FakeRemote::new();
    same.runner = runner.clone();
    same.install(&app);

    for (sha, broken, migrations, status) in [
        (
            FIRST,
            "deploy.before_live",
            "INFO  Nothing to migrate.",
            DeploymentStatus::Failed,
        ),
        (
            SECOND,
            "deploy.before_live",
            "INFO  Running migrations.",
            DeploymentStatus::Failed,
        ),
        (THIRD, "deploy.after_live", "", DeploymentStatus::Succeeded),
    ] {
        now(&runner, []);
        let build = queued(&site, sha).await?;
        code(&http);
        server_builds::advance(&remote, &hub, build.id).await?;
        let steps = [
            "getting_code",
            "installing_packages",
            "preparing_app",
            "packing_release",
        ];
        let steps = steps.map(|step| json!({ "step": step, "ms": 900 }));
        let made = json!({ "build": {
            "steps": steps, "peak_mib": 300, "release": { "sha256": "ab".repeat(32), "bytes": 5_000_000 }
        } });
        now(
            &runner,
            [("build.status", answer("succeeded", "packing_release", made))],
        );
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);

        let trial = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}"#;
        now(
            &runner,
            [
                (broken, FakeResponse::exit(1)),
                ("deploy.migrate", FakeResponse::ok().stdout(migrations)),
                ("deploy.try_release", FakeResponse::ok().stdout(trial)),
                ("site.answer", FakeResponse::ok().stdout("200")),
            ],
        );
        support::switch_from(&runner, &old_folder);
        let asked = (http.requests().len(), runner.history().len());
        app.job(RunDeployment {
            deployment: deploy_of(&build).await?,
        })
        .await
        .assert_succeeded();
        let ran = runner.history().split_off(asked.1);
        // The job may not end while a step of it still has time.
        let longest: u64 = ran.iter().map(|command| command.timeout.as_secs()).sum();
        let times: Vec<_> = ran.iter().map(|command| (&command.key, command.timeout)).collect();
        assert!(
            longest <= RunDeployment::TIMEOUT_MINUTES.cast_unsigned() * 60,
            "{longest} {times:?}"
        );
        let ran: Vec<_> = ran
            .iter()
            .map(|command| (command.key.as_str(), &command.script))
            .collect();
        let deployment = deploy_of(&build).await?;
        assert_eq!(deployment.status, status, "{ran:?}");
        // GitHub is not asked for an artifact: the file is on the server.
        assert_eq!(http.requests().len(), asked.0);
        let download = ran.iter().find(|(key, _)| *key == "deploy.download").unwrap().1;
        assert!(
            download.contains(&format!("build take {}", build_of(&site).await?.job_id.unwrap())),
            "{download}"
        );
        let switched = ran.iter().any(|(key, _)| *key == "deploy.switch");
        let live = Site::find_or_fail(site.id).await?.current_release_id;
        let page = page(&app, &user, &deployment).await;
        if status == DeploymentStatus::Failed {
            assert_eq!((switched, live), (false, Some(old)));
            // Only a migration that ran is told.
            let told = page["cause"]["migrated"] == json!(true);
            assert_eq!(told, migrations.contains("Running"), "{}", page["cause"]);
        } else {
            assert_eq!((switched, live), (true, Some(deployment.release_id)));
            let warning = page["warnings"][0].as_str().unwrap_or_default();
            assert!(warning.contains("The release went live."), "{}", page["warnings"]);
        }
        // The steps of the build are as they were, before the first step of the deploy.
        let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
        let of_build: Vec<_> = steps.iter().filter(|step| step.position <= 0).collect();
        assert_eq!(of_build.len(), 4);
        assert!(of_build.iter().all(|step| step.status == StepStatus::Ok));
    }
    queue.assert_pushed_times::<RunDeployment>(3);
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_not_answer_never_gets_the_build_twice(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    now(
        &remote.runner,
        [
            ("build.start", FakeResponse::exit(255)),
            ("build.status", FakeResponse::exit(255)),
        ],
    );
    let build = queued(&site, FIRST).await?;

    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Silent);
    let job = build_of(&site).await?.job_id;
    assert!(job.is_some());
    for _ in 0..2 {
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Silent);
    }
    assert_eq!(count(&remote, "build.start"), 1);
    assert!(build_of(&site).await?.silent_since.is_some());

    now(
        &remote.runner,
        [("build.status", answer("running", "preparing_app", json!({})))],
    );
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let now = build_of(&site).await?;
    assert_eq!(
        (now.job_id, now.silent_since.is_none(), now.state),
        (job, true, BuildState::Running)
    );
    assert_eq!(count(&remote, "build.start"), 1);
    Ok(())
}

#[laravel::test]
async fn an_answer_of_a_newer_agent_does_not_end_a_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let newer = support::backups::from_the_future;
    now(
        &remote.runner,
        [
            ("build.start", newer()),
            ("build.status", FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#)),
        ],
    );
    let build = queued(&site, FIRST).await?;
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);

    now(&remote.runner, [("build.status", newer()), ("build.stop", newer())]);
    for hours in [0, 3, 3] {
        app.travel(hours.hours());
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Silent);
        assert_eq!(build_of(&site).await?.state, BuildState::Running);
    }
    let deployment = deploy_of(&build).await?;
    let said = async || -> laravel::Result<usize> {
        let steps = DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.eq(deployment.id))
            .get()
            .await?;
        Ok(steps
            .iter()
            .map(|step| step.output.matches("is newer than this Sokmo").count())
            .sum())
    };
    assert_eq!(said().await?, 1);
    let refused = server_builds::stop(&remote, &user, &deployment).await?.unwrap_err();
    assert!(refused.contains("Update Sokmo"), "{refused}");
    assert_eq!(build_of(&site).await?.state, BuildState::Running);

    // A server that is away after that has two hours again.
    now(&remote.runner, [("build.status", FakeResponse::exit(255))]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Silent);
    now(&remote.runner, []);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    Ok(())
}

#[laravel::test]
async fn a_server_builds_one_site_at_a_time_and_names_only_what_the_reader_may_see(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, mine) = team().await?;
    let first = shop(&mine).await?;
    let mut second = shop(&mine).await?;
    let (stranger, theirs) = team().await?;
    let mut third = shop(&theirs).await?;
    update!(second {
        server_id: first.server_id
    })
    .await?;
    update!(third {
        server_id: first.server_id
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let running = queued(&first, FIRST).await?;
    let next = queued(&second, FIRST).await?;
    let last = queued(&third, FIRST).await?;

    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, running.id).await?, Next::Ask);
    for build in [&next, &last] {
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Later);
    }
    assert_eq!(count(&remote, "build.start"), 1);
    let seen = page(&app, &user, &deploy_of(&next).await?).await["build"].clone();
    assert_eq!(seen["state"], "waiting");
    assert_eq!(
        seen["waits_for"],
        json!({ "site_id": first.public_id, "name": first.name })
    );
    let seen = page(&app, &stranger, &deploy_of(&last).await?).await["build"].clone();
    assert_eq!(seen["waits_for"], json!({ "site_id": null, "name": "another site" }));

    fails(
        &remote,
        &hub,
        &running,
        "getting_code",
        json!({ "problem": "code_failed" }),
    )
    .await?;
    code(&http);
    now(&remote.runner, []);
    assert_eq!(server_builds::advance(&remote, &hub, last.id).await?, Next::Later);
    assert_eq!(SiteBuild::find_or_fail(last.id).await?.state, BuildState::Waiting);
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Ask);
    assert_eq!(SiteBuild::find_or_fail(next.id).await?.state, BuildState::Running);
    Ok(())
}

#[laravel::test]
async fn a_failed_build_says_why_and_what_to_press(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    create!(ServerMetric {
        server_id: site.server_id,
        mem_total_bytes: Some(1024 * 1024 * 1024),
        mem_available_bytes: Some(700 * 1024 * 1024),
        swap_total_bytes: Some(1024 * 1024 * 1024),
        captured_at: laravel::now(),
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    for (problem, step, code_name, offer) in [
        (
            json!({ "problem": "memory_limit" }),
            "installing_packages",
            "memory",
            json!({ "kind": "memory", "memory_mib": 1200, "from_disk_mib": 500 }),
        ),
        (
            json!({ "problem": "missing_extensions", "missing": ["gmp"] }),
            "installing_packages",
            "extension",
            json!({ "kind": "extension", "id": "gmp", "name": "gmp" }),
        ),
        (
            json!({ "problem": "package_sign_in" }),
            "installing_packages",
            "token",
            json!({ "kind": "token" }),
        ),
        (
            json!({ "problem": "needs_node" }),
            "getting_code",
            "node",
            json!({ "kind": "again" }),
        ),
        (
            json!({ "problem": "lock_mismatch" }),
            "installing_packages",
            "lock",
            Value::Null,
        ),
        (
            json!({ "problem": "disk_space" }),
            "starting",
            "disk",
            json!({ "kind": "again" }),
        ),
        (
            json!({ "problem": "disk_files" }),
            "starting",
            "disk",
            json!({ "kind": "again" }),
        ),
        (
            json!({ "problem": "code_failed" }),
            "getting_code",
            "network",
            json!({ "kind": "again" }),
        ),
        (
            json!({ "problem": "packages_unreachable" }),
            "installing_packages",
            "network",
            json!({ "kind": "again" }),
        ),
        (
            json!({ "problem": "composer_source" }),
            "installing_packages",
            "network",
            json!({ "kind": "again" }),
        ),
    ] {
        let source = match problem["problem"].as_str() {
            // The agent says the same when its own helper was killed.
            Some("code_failed") => "could not be downloaded or unpacked",
            Some("packages_unreachable") => "a source of packages",
            Some("composer_source") => "getcomposer.org",
            _ => "",
        };
        let build = queued(&site, FIRST).await?;
        code(&http);
        now(&remote.runner, [("build.status", answer("running", step, json!({})))]);
        server_builds::advance(&remote, &hub, build.id).await?;
        fails(&remote, &hub, &build, step, problem).await?;
        let deployment = deploy_of(&build).await?;
        assert_eq!(
            (deployment.status, deployment.build_stopped),
            (DeploymentStatus::Failed, false)
        );
        let props = page(&app, &user, &deployment).await;
        assert_eq!(props["build"]["problem"]["code"], code_name, "{}", props["build"]);
        assert_eq!(props["build"]["offer"], offer, "{code_name}");
        let text = props["build"]["problem"]["text"].as_str().unwrap();
        assert!(props["cause"].to_string().contains(text), "{}", props["cause"]);
        assert!(text.contains(source), "{text}");
        if code_name == "extension" {
            assert_eq!(text, "The new release needs ext-gmp, and this site does not have it.");
        }
        let steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
        assert_eq!(steps.iter().filter(|step| step.status == StepStatus::Failed).count(), 1);
        assert_eq!(steps.last().unwrap().status, StepStatus::Skipped);
    }
    Ok(())
}

#[laravel::test]
async fn a_failed_build_runs_again_with_what_it_lacked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    let url = format!("/deployments/{}/build", deploy_of(&build).await?.public_id);
    let again = async |who: &User, body: Value| app.post(&url).acting_as(who).json(body).await;
    // It goes on.
    again(&user, json!({})).await.assert_invalid(&["build"]);
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    fails(
        &remote,
        &hub,
        &build,
        "installing_packages",
        json!({ "problem": "memory_limit" }),
    )
    .await?;

    let mut deployer = User::factory().create().await?;
    let role = TeamRole::Deployer;
    deployer.teams().attach((&team, joined!(Membership { role }))).await?;
    update!(deployer {
        current_team_id: team.id
    })
    .await?;
    again(&deployer, json!({ "memory_mib": 900 })).await.assert_forbidden();
    for never in [255, 4097] {
        again(&user, json!({ "memory_mib": never }))
            .await
            .assert_invalid(&["build"]);
    }
    again(&user, json!({ "extension": "gmp" }))
        .await
        .assert_invalid(&["build"]);
    assert_eq!(SiteBuild::query().count().await?, 1);

    again(&user, json!({ "memory_mib": 900 })).await.assert_redirect();
    let second = build_of(&site).await?;
    assert_eq!((second.memory_mib, sha_of(&second).await?.as_str()), (900, FIRST));
    assert_eq!(Site::find_or_fail(site.id).await?.build_memory_mib, Some(900));
    // Each build of a commit has a folder of its own.
    let folders = Release::query()
        .filter(Release::sha.eq(FIRST))
        .pluck(Release::path)
        .await?;
    assert_eq!(folders.len(), 2);
    assert_ne!(folders[0], folders[1]);
    // The site has work now.
    again(&deployer, json!({})).await.assert_invalid(&["build"]);
    Ok(())
}

/// The button names what the server has, also when that is less than a person can choose in the settings.
#[laravel::test]
async fn the_memory_on_the_button_is_never_refused(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    create!(ServerMetric {
        server_id: site.server_id,
        mem_total_bytes: Some(384 * 1024 * 1024),
        swap_total_bytes: Some(0),
        captured_at: laravel::now(),
    })
    .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    assert_eq!(build.memory_mib, 256);
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let problem = json!({ "problem": "memory_limit" });
    fails(&remote, &hub, &build, "installing_packages", problem).await?;
    let deployment = deploy_of(&build).await?;
    let offer = page(&app, &user, &deployment).await["build"]["offer"].clone();
    assert_eq!(
        (&offer["kind"], &offer["memory_mib"]),
        (&json!("memory"), &json!(384)),
        "{offer}"
    );
    app.post(format!("/deployments/{}/build", deployment.public_id))
        .acting_as(&user)
        .json(json!({ "memory_mib": offer["memory_mib"] }))
        .await
        .assert_redirect();
    let next = build_of(&site).await?;
    assert_eq!((next.id != build.id, next.memory_mib), (true, 384));
    Ok(())
}

#[laravel::test]
async fn a_person_stops_a_build_and_nobody_gets_an_alert(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let runner = remote.runner();
    // One that waits needs no server.
    let waiting = queued(&site, FIRST).await?;
    remote.install(&app);
    let stop = async |build: &SiteBuild| -> laravel::Result<TestResponse> {
        let url = format!("/deployments/{}/build", deploy_of(build).await?.public_id);
        Ok(app.delete(url).acting_as(&user).json(json!({})).await)
    };
    stop(&waiting).await?.assert_redirect();
    assert!(runner.keys().is_empty());

    let running = queued(&site, SECOND).await?;
    let remote = server_that_builds();
    code(&http);
    server_builds::advance(&remote, &hub, running.id).await?;
    // The first look: a step runs now.
    let printed = lines(9, &[("getting_code", "90 files"), ("getting_code", "386 KB")]);
    now(&remote.runner, [("build.log", printed)]);
    server_builds::advance(&remote, &hub, running.id).await?;
    // It cannot be reached: the build goes on, and the page says so.
    now(&runner, [("build.stop", FakeResponse::exit(255))]);
    stop(&running).await?.assert_invalid(&["build"]);
    assert_eq!(build_of(&site).await?.state, BuildState::Running);
    now(&runner, []);
    app.travel_to(laravel::now().plus(2.seconds()));
    stop(&running).await?.assert_redirect();
    stop(&running).await?.assert_invalid(&["build"]);

    for build in [&waiting, &running] {
        let build = SiteBuild::find_or_fail(build.id).await?;
        assert_eq!(
            (build.state, build.stopped_by.as_deref()),
            (BuildState::Stopped, Some(user.name.as_str()))
        );
        let deployment = deploy_of(&build).await?;
        assert!(deployment.build_stopped && deployment.told_at.is_some());
        let steps = deployment.steps().get().await?;
        assert!(steps.iter().all(|step| step.status == StepStatus::Skipped));
        // Only the step that it was at says who stopped it, and how long it had worked.
        let at: Vec<_> = steps.iter().filter(|step| step.output.contains("Stopped by")).collect();
        assert!(
            at.iter()
                .all(|step| step.started_at.is_some() && step.duration_ms >= Some(2000))
        );
        assert_eq!(at.len(), usize::from(build.id == running.id));
    }
    // What the build printed until then stays readable, line by line.
    let page = props(
        &app,
        &user,
        &format!("/deployments/{}", deploy_of(&running).await?.public_id),
    )
    .await;
    let log = page["log"].as_array().cloned().unwrap_or_default();
    let lines: Vec<_> = log
        .iter()
        .filter(|line| line["step_key"] == "build_code")
        .map(|line| {
            (
                line["msg"].as_str().unwrap_or_default(),
                line["kind"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    let by = format!("Stopped by {}. The live release was not touched.", user.name);
    assert_eq!(
        lines,
        [
            ("90 files", "info"),
            ("386 KB", "info"),
            (by.as_str(), "info"),
            ("Get the code stopped", "warn")
        ]
    );
    let rows = props(&app, &user, "/deployments").await;
    assert_eq!(rows["deployments"][0]["build_stopped"], true, "{}", rows["deployments"]);
    assert_eq!(
        Site::find_or_fail(site.id).await?.current_release_id,
        site.current_release_id
    );
    let stopped = AuditLog::query().filter(AuditLog::action.eq("site.build") & AuditLog::result.eq("stopped"));
    assert_eq!(stopped.count().await?, 2);
    Ok(())
}

/// Whoever is first: a build that is stopped here never goes on there.
#[laravel::test]
async fn a_stop_and_a_start_at_the_same_time_agree(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let mut sent = 0;
    for _ in 0..12 {
        let remote = server_that_builds();
        let build = queued(&site, FIRST).await?;
        let deployment = deploy_of(&build).await?;
        code(&http);
        let (stopped, _) = tokio::join!(
            Box::pin(server_builds::stop(&remote, &user, &deployment)),
            Box::pin(server_builds::advance(&remote, &hub, build.id)),
        );
        assert_eq!(stopped?, Ok(()));
        let build = SiteBuild::find_or_fail(build.id).await?;
        assert_eq!(build.state, BuildState::Stopped);
        let started = count(&remote, "build.start");
        assert!(count(&remote, "build.stop") >= started, "{:?}", remote.runner.keys());
        sent += started;
    }
    println!("{sent} of 12 were sent before the stop");
    Ok(())
}

/// With real transactions: the stop has read a build that waits, and a worker takes it at that moment.
#[laravel::test(app = app_that_loses_answers)]
async fn a_stop_also_ends_the_job_that_came_meanwhile(app: Application) -> laravel::Result<()> {
    ready(&app).await;
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    let deployment = deploy_of(&build).await?;
    let job = laravel::str::uuid7();
    let taken = tokio::sync::Notify::new();
    let claim = laravel::db::transaction(async |_| {
        Site::query().lock_for_update().find_or_fail(site.id).await?;
        taken.notify_one();
        // Until the stop waits for the site, so it has read the build.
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
        update!(SiteBuild::query().filter(SiteBuild::id.eq(build.id)) {
            state: BuildState::Running,
            job_id: Some(job),
            sent_at: Some(laravel::now().timestamp()),
        })
        .await?;
        Ok(())
    });
    let stop = async {
        taken.notified().await;
        server_builds::stop(&remote, &user, &deployment).await
    };
    let both = async { tokio::join!(claim, Box::pin(stop)) };
    let (claimed, stopped) = tokio::time::timeout(std::time::Duration::from_secs(20), both)
        .await
        .expect("both end");
    claimed?;
    assert_eq!(stopped?, Ok(()));
    assert_eq!(count(&remote, "build.stop"), 1, "{:?}", remote.runner.keys());
    let build = SiteBuild::find_or_fail(build.id).await?;
    assert_eq!((build.state, build.job_id), (BuildState::Stopped, Some(job)));
    Ok(())
}

#[laravel::test]
async fn deploy_now_builds_the_newest_commit_that_the_person_saw(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let live = Release::find_or_fail(site.current_release_id.unwrap()).await?;
    let (_, http) = github(&app);
    let url = format!("/sites/{}/deploy", site.public_id);
    head(&http, FIRST);
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!((&plan["sha"], &plan["builds_on"]), (&json!(FIRST), &json!("server")));
    assert_eq!(
        (&plan["release_id"], &plan["artifact_id"], &plan["redeploy"]),
        (&Value::Null, &Value::Null, &json!(false))
    );

    let wanted = json!({ "sha": FIRST, "live_sha": live.sha, "branch": site.branch });
    head(&http, SECOND);
    app.post(&url)
        .acting_as(&user)
        .json(wanted.clone())
        .await
        .assert_invalid(&["deploy"]);
    assert_eq!(SiteBuild::query().count().await?, 0);
    head(&http, FIRST);
    app.post(&url).acting_as(&user).json(wanted).await.assert_redirect();
    assert_eq!(sha_of(&build_of(&site).await?).await?, FIRST);
    queue.assert_pushed_times::<BuildSite>(1);
    queue.assert_not_pushed::<RunDeployment>();

    http.respond(201, TOKEN);
    http.respond(404, r#"{"message":"Branch not found"}"#);
    let plan = app.get(&url).acting_as(&user).await.json();
    assert_eq!(
        plan["error"],
        format!("{} has no branch {}.", site.repository, site.branch)
    );
    Ok(())
}

#[laravel::test]
async fn a_server_where_the_name_of_builds_is_taken_says_whose_it_is(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let name = Server::find_or_fail(site.server_id).await?.name;
    for (agent, says) in [
        (
            "Error: This server has a user sokmo-build that Sokmo did not make. Rename or remove it, then build again.",
            format!("{name} has a user sokmo-build that Sokmo did not make."),
        ),
        (
            "Error: A site on this server has the name sokmo-build for its user or its database, so nothing can be \
             built here.",
            format!(
                "A site on {name} has the name sokmo-build for its user or its database, so nothing can be built \
                 there. Build with GitHub Actions instead."
            ),
        ),
    ] {
        let remote = server_that_builds();
        now(
            &remote.runner,
            [
                ("build.start", FakeResponse::exit(1).stderr(agent)),
                ("build.status", FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#)),
            ],
        );
        let build = queued(&site, FIRST).await?;
        code(&http);
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
        let props = page(&app, &user, &deploy_of(&build).await?).await;
        let text = props["build"]["problem"]["text"].as_str().unwrap();
        assert!(text.starts_with(&says), "{text}");
    }
    Ok(())
}

#[laravel::test]
async fn an_old_agent_builds_nothing_and_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.12.0").await?;
    let (hub, _) = github(&app);
    let remote = FakeRemote::new();
    remote.runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.12.0 protocol 1 configured"),
    );
    let build = queued(&site, FIRST).await?;
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(count(&remote, "build.start"), 0);
    let props = page(&app, &user, &deploy_of(&build).await?).await;
    let text = props["build"]["problem"]["text"].as_str().unwrap();
    assert!(text.contains("needs sokmo-agent 0.17.0"), "{text}");
    Ok(())
}

#[laravel::test]
async fn an_agent_with_a_newer_protocol_builds_nothing_and_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, _) = github(&app);
    let remote = FakeRemote::new();
    support::speaks(&remote.runner, 2);
    let build = queued(&site, FIRST).await?;
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    assert_eq!(remote.runner.keys(), ["agent.version"]);
    let props = page(&app, &user, &deploy_of(&build).await?).await;
    let text = props["build"]["problem"]["text"].as_str().unwrap();
    assert!(text.contains("is newer than this Sokmo. Update Sokmo"), "{text}");
    Ok(())
}

/// The agent was updated while it built. The build goes on there, and nobody asks about it until Sokmo is updated.
#[laravel::test]
async fn a_build_outlives_the_time_with_a_newer_protocol(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    code(&http);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    let job = build_of(&site).await?.job_id;

    support::speaks(&remote.runner, 2);
    let mut server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;
    app::actions::agent_updates::keep_current(&connection, &mut server).await?;
    let before = remote.runner.keys().len();
    for _ in 0..3 {
        app.travel(1.day());
        assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Silent);
    }
    assert_eq!(remote.runner.keys().len(), before, "{:?}", remote.runner.keys());

    now(&remote.runner, []);
    app::actions::agent_updates::keep_current(&connection, &mut server).await?;
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(build_of(&site).await?.job_id, job);
    Ok(())
}

#[laravel::test]
async fn a_long_build_is_not_a_lost_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let mut deployment = deploy_of(&build).await?;
    let long_ago = laravel::now().minus(laravel::time::ToSpan::hours(3)).timestamp();
    update!(deployment {
        started_at: Some(long_ago)
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 0);
    let mut build = build_of(&site).await?;
    update!(build {
        state: BuildState::Built,
        finished_at: Some(long_ago)
    })
    .await?;
    assert_eq!(recovery::recover_lost_runs().await?.deployments, 1);
    Ok(())
}

#[laravel::test]
async fn a_change_of_the_place_leaves_other_pushes_alone(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github,
        build_commands: Some(BuildCommands {
            after_live: Some("php artisan about".into()),
            ..Default::default()
        }),
        next_push: Some(Json(NextPush {
            sha: FIRST.into(),
            message: "x".into(),
            unsure_since: None,
        })),
    })
    .await?;
    server_builds::begin(site.id).await?;
    assert_eq!(SiteBuild::query().count().await?, 0);
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    Ok(())
}
