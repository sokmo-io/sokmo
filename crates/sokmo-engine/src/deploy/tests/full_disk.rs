//! A full disk is named only when the step or the server shows it.
use super::*;

const FULL: &str = "The disk of the server is full. Free some space, then deploy again.";
const NO_FILES: &str =
    "The disk of the server has no room for more files. Delete files that you no longer need, then deploy again.";
const PART: &str = "A part of the artifact download failed. Try the deploy again.";
const NO_SPACE: &str = "tar: public/app.js: Cannot write: No space left on device";

/// The answer of the server when its disk has this much left.
fn left(bytes: u64, files: Option<u64>) -> FakeResponse {
    let mut report: serde_json::Value = serde_json::from_str(HEALTHY).unwrap();
    report["disks"][0]["available_bytes"] = bytes.into();
    if let Some(files) = files {
        report["disks"][0]["free_files"] = files.into();
    }
    FakeResponse::ok().stdout(report.to_string())
}

fn room() -> FakeResponse {
    left(20_000_000_000, Some(1_000_000))
}

fn options() -> DeployOptions {
    DeployOptions {
        before_live: Some("php artisan app:check".into()),
        ..fast()
    }
}

async fn fails_at(step: &str, says: &[&str], look: FakeResponse) -> (DeployOutcome, Vec<StepEvent>, FakeRunner) {
    let runner = fake_server();
    let mut failed = FakeResponse::exit(1);
    for line in says {
        failed = failed.stderr(*line);
    }
    runner.on_key(format!("deploy.{step}").as_str(), failed);
    runner.on_key("site.diagnose", look);
    let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options()).unwrap();
    let mut events = Vec::new();
    let health = FakeHealthChecker::always(200);
    let outcome = run_deploy(&plan, &runner, &health, &mut |event| events.push(event)).await;
    assert!(!runner.keys().iter().any(|key| key == "deploy.switch"));
    (outcome, events, runner)
}

fn named(outcome: &DeployOutcome, at: &str) -> String {
    let DeployOutcome::ServerProblem {
        step,
        reason,
        findings,
        live: LiveRelease::Unchanged,
    } = outcome
    else {
        panic!("{outcome:?}")
    };
    assert_eq!((*step, findings.len()), (at, 1));
    let said = format!("{}. {}", findings[0].message, findings[0].action);
    assert!(reason.starts_with(&said), "{reason}");
    reason.clone()
}

#[tokio::test(start_paused = true)]
async fn a_full_disk_is_the_reason_of_each_step_before_the_switch() {
    for step in ["download", "link_shared", "migrate", "before_live"] {
        for (says, look, expected) in [
            // What the step says and what the server says agree.
            (NO_SPACE, left(300_000_000, None), FULL),
            (NO_SPACE, left(0, Some(500)), FULL),
            (NO_SPACE, left(20_000_000_000, Some(0)), NO_FILES),
        ] {
            let (outcome, events, _) = fails_at(step, &[says, "Exiting with failure status"], look).await;
            assert_eq!(named(&outcome, step), expected);
            let ends = events.iter().filter_map(|event| match event {
                StepEvent::Finished { key, message, .. } if *key == step => message.as_deref(),
                _ => None,
            });
            assert_eq!(ends.collect::<Vec<_>>(), [expected]);
        }
    }
}

/// The unfinished release is removed before anybody can look, so the server has room again.
#[tokio::test(start_paused = true)]
async fn a_download_that_did_not_fit_needs_no_look() {
    for look in [
        room(),
        FakeResponse::exit(255),
        FakeResponse::exit(1).stderr("Unknown operation"),
    ] {
        let (outcome, ..) = fails_at("download", &[NO_SPACE, PART], look).await;
        assert_eq!(named(&outcome, "download"), FULL);
    }
}

#[tokio::test(start_paused = true)]
async fn any_other_failure_keeps_its_reason() {
    let store = "The artifact store returned HTTP 503. Try the deploy again.";
    for (step, says, look) in [
        ("download", store, room()),
        // Little space is no proof: the store said what was wrong.
        ("download", store, left(300_000_000, Some(500))),
        ("download", store, left(0, Some(0))),
        ("before_live", "public/disk full.txt is missing.", left(0, None)),
        ("download", PART, room()),
        // The server is gone, or its agent gives no whole answer.
        ("download", PART, FakeResponse::exit(255).stderr("Connection closed")),
        ("download", PART, FakeResponse::ok().stdout("{")),
        ("link_shared", "shared/.env is missing.", left(300_000_000, None)),
        // The full disk is the one of a database on another server.
        ("migrate", "SQLSTATE[53100]: Disk full: No space left on device", room()),
        ("migrate", "Disk full: No space left on device", FakeResponse::exit(255)),
    ] {
        let (outcome, ..) = fails_at(step, &[says], look).await;
        let reason = php::stopped(&outcome, step);
        assert!(
            reason.ends_with(&format!("failed with exit status 1: {says}")),
            "{reason}"
        );
        assert!(matches!(
            outcome,
            DeployOutcome::Failed {
                cause: Cause::Unknown,
                ..
            }
        ));
    }
}

/// The connection broke, so another question would only take time.
#[tokio::test(start_paused = true)]
async fn a_server_that_is_gone_is_not_asked() {
    let runner = fake_server();
    runner.on_key("deploy.download", FakeResponse::exit(255).stderr("Connection closed"));
    let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(php::stopped(&outcome, "download").ends_with("Connection closed"));
    assert!(!runner.keys().iter().any(|key| key == "site.diagnose"));
}

#[tokio::test(start_paused = true)]
async fn a_trial_that_could_not_begin_names_the_disk_beside_its_reason() {
    let runner = fake_server();
    runner.on_key("deploy.try_release", FakeResponse::exit(1).stderr(NO_SPACE));
    runner.on_key("site.diagnose", left(0, None));
    let options = DeployOptions {
        try_release: true,
        ..fast()
    };
    let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options).unwrap();
    let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    let DeployOutcome::ServerProblem {
        reason,
        findings,
        live: LiveRelease::Unchanged,
        ..
    } = outcome
    else {
        panic!("{outcome:?}")
    };
    assert!(reason.contains(NO_SPACE), "{reason}");
    assert_eq!(format!("{}. {}", findings[0].message, findings[0].action), FULL);
}

/// The answer of a server with room for the site, and none on the disk of its database.
fn full_data() -> FakeResponse {
    let mut report: serde_json::Value = serde_json::from_str(HEALTHY).unwrap();
    report["disks"][0]["available_bytes"] = 20_000_000_000_u64.into();
    let data = serde_json::json!({"mount": "/data", "available_bytes": 0, "used_percent": 100, "free_files": 0});
    report["disks"].as_array_mut().unwrap().push(data);
    FakeResponse::ok().stdout(report.to_string())
}

#[tokio::test(start_paused = true)]
async fn the_disk_of_the_database_counts_only_for_the_database() {
    let database = "SQLSTATE[53100]: Disk full: could not extend file: No space left on device";
    let (outcome, ..) = fails_at("migrate", &[database], full_data()).await;
    assert_eq!(named(&outcome, "migrate"), FULL);
    // The site has room for more files, so only what the download said counts.
    let (outcome, ..) = fails_at("download", &[NO_SPACE], full_data()).await;
    assert_eq!(named(&outcome, "download"), FULL);
    let (outcome, ..) = fails_at("download", &["The artifact store returned HTTP 503."], full_data()).await;
    assert!(php::stopped(&outcome, "download").ends_with("HTTP 503."));
}

#[tokio::test(start_paused = true)]
async fn a_full_disk_of_a_database_elsewhere_is_never_the_one_of_this_server() {
    let database = "SQLSTATE[53100]: Disk full: could not extend file: No space left on device";
    for step in ["migrate", "before_live"] {
        for bytes in [0, 300_000_000] {
            let runner = fake_server();
            runner.on_key(
                format!("deploy.{step}").as_str(),
                FakeResponse::exit(1).stderr(database),
            );
            runner.on_key("site.diagnose", left(bytes, Some(0)));
            let options = DeployOptions {
                postgres_here: false,
                ..options()
            };
            let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options).unwrap();
            let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
            let reason = php::stopped(&outcome, step);
            assert!(reason.contains(database), "{reason}");
        }
    }
}

/// `optimize` and `storage:link` write on this server, wherever the database is.
#[tokio::test(start_paused = true)]
async fn a_full_disk_after_the_migrations_says_that_they_ran() {
    for (code, command) in [(82, "php artisan optimize"), (83, "php artisan storage:link")] {
        let runner = fake_server();
        runner.on_key("deploy.migrate", FakeResponse::exit(code).stderr(NO_SPACE));
        runner.on_key("site.diagnose", left(300_000_000, None));
        let options = DeployOptions {
            postgres_here: false,
            ..options()
        };
        let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options).unwrap();
        let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
        let DeployOutcome::ServerProblem { reason, findings, .. } = outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(
            reason,
            format!("{command} failed. php artisan migrate ended well before it. {FULL}")
        );
        assert_eq!(findings.len(), 1);
    }
}

/// Going back needs hardly any place, and the app itself is broken.
#[tokio::test(start_paused = true)]
async fn few_places_for_files_keep_no_broken_release() {
    for files in [90, 0] {
        let runner = fake_server();
        runner.on_key("site.diagnose", left(20_000_000_000, Some(files)));
        let health = FakeHealthChecker::new([FakeHealth::Status(500), FakeHealth::Status(200)]);
        let mut plan = agent_plan();
        plan.options.health_passes = 1;
        plan.options.health_interval = plan.options.health_timeout;
        let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
        assert!(
            matches!(
                outcome,
                DeployOutcome::RolledBack {
                    restored_healthy: true,
                    ..
                }
            ),
            "{outcome:?}"
        );
    }
}

/// The words count wherever the command said them, and no longer when another command follows.
#[tokio::test(start_paused = true)]
async fn the_words_of_the_last_command_count_also_above_a_long_trace() {
    let mut trace = vec![NO_SPACE];
    trace.extend(["#1 /app/Trace.php"; 25]);
    let (outcome, ..) = fails_at("before_live", &trace, left(300_000_000, None)).await;
    assert_eq!(named(&outcome, "before_live"), FULL);

    let runner = fake_server();
    runner.on_key(
        "deploy.migrate",
        FakeResponse::exit(82)
            .stdout(NO_SPACE)
            .stdout(crate::step::NEXT_COMMAND)
            .stdout("Bad route"),
    );
    runner.on_key("site.diagnose", left(300_000_000, None));
    let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options()).unwrap();
    let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(php::stopped(&outcome, "migrate").ends_with("Bad route"));
}

struct Silent(FakeRunner);

#[async_trait::async_trait]
impl Runner for Silent {
    async fn run(&self, command: &RemoteCommand) -> Result<crate::RunningCommand, crate::RunnerError> {
        if command.key == "site.diagnose" {
            std::future::pending::<()>().await;
        }
        self.0.run(command).await
    }
}

/// The look takes 15 seconds, and never longer than the job has.
#[tokio::test(start_paused = true)]
async fn a_look_without_an_answer_ends_with_the_job() {
    for (left, takes) in [(None, 15), (Some(60), 15), (Some(4), 4), (Some(0), 0)] {
        let runner = fake_server();
        runner.on_key("deploy.before_live", FakeResponse::exit(1).stderr(NO_SPACE));
        let runner = Silent(runner);
        let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options()).unwrap();
        let health = FakeHealthChecker::always(200);
        let before = Instant::now();
        let outcome = match left {
            Some(left) => {
                let end = before + Duration::from_secs(left);
                plan.run_until(&runner, &health, &mut |_| {}, end, async |_| true).await
            }
            None => run_deploy(&plan, &runner, &health, &mut |_| {}).await,
        };
        assert!(php::stopped(&outcome, "before_live").ends_with(NO_SPACE));
        assert_eq!(before.elapsed().as_secs(), takes, "{left:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn migrations_that_ran_are_still_told() {
    let runner = fake_server();
    runner.on_key("deploy.migrate", FakeResponse::ok().stdout("Running migrations."));
    runner.on_key("deploy.before_live", FakeResponse::exit(1).stderr(NO_SPACE));
    runner.on_key("site.diagnose", left(0, None));
    let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options()).unwrap();
    let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert_eq!(named(&outcome, "before_live"), format!("{FULL} {NOT_REVERSED}"));
}

#[tokio::test(start_paused = true)]
async fn a_deploy_that_works_never_looks() {
    let runner = fake_server();
    let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(php::succeeded(&outcome));
    assert!(!runner.keys().iter().any(|key| key == "site.diagnose"));
}

/// The real download with a curl that cannot write. `head` stands for the disk.
#[tokio::test]
async fn a_disk_that_fills_up_during_the_download_is_named() {
    for (head, full) in [
        (
            "echo \"head: error writing 'standard output': No space left on device\" >&2; exit 1",
            true,
        ),
        ("exit 0", false),
    ] {
        let lab = Lab::new("full-disk");
        let old = lab.artifact(OLD, Runtime::Rust, true);
        let plan = lab.plan(Runtime::Rust, old, fast());
        let health = FakeHealthChecker::always(200);
        assert!(php::succeeded(
            &run_deploy(&plan, &lab.runner(), &health, &mut |_| {}).await
        ));

        write_exec(&lab.root.join("bin/head"), &format!("#!/bin/sh\n{head}\n"));
        for status in ["206", "000"] {
            write_exec(
                &lab.root.join("bin/curl"),
                &format!("#!/bin/sh\necho 'curl: (23) Failure writing output' >&2\necho '{status} 1 1'\nexit 23\n"),
            );
            let plan = lab.plan(Runtime::Rust, release(NEW), fast());
            let outcome = run_deploy(&plan, &lab.runner(), &health, &mut |_| {}).await;
            if full {
                assert_eq!(named(&outcome, "download"), FULL);
            } else {
                assert!(php::stopped(&outcome, "download").ends_with(PART));
            }
            assert_eq!(lab.current(), format!("releases/{OLD}"));
            assert_eq!(lab.releases(), [OLD]);
            assert!(hidden_entries(&lab.root.join("site/releases")).is_empty());
        }
    }
}
