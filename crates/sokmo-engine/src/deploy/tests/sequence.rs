use super::*;

#[tokio::test(start_paused = true)]
async fn moving_a_step_moves_its_command() {
    let mut plan = plan(Runtime::Rust);
    // Simulate changing the order of two preparations, on a fake server only.
    plan.preparations.swap(0, 1);
    let runner = fake_server();
    let mut started = Vec::new();
    run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |event| {
        if let StepEvent::Started { key, .. } = event {
            started.push(key);
        }
    })
    .await;
    let first = started.first().unwrap();
    assert_eq!(*first, keys::LINK_SHARED);
    assert_eq!(runner.history().first(), plan.command(first));
}

fn server_with_release(previous: &str) -> FakeRunner {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok()
            .stdout(format!("sokmo:previous={previous}"))
            .stdout("sokmo:switched")
            .stdout("sokmo:switched_at=12345"),
    );
    runner.on_key(
        "deploy.try_release",
        FakeResponse::ok().stdout(r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}"#),
    );
    runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    runner
}

fn check_run(steps: &[PlannedStep], events: &[StepEvent], runner: &FakeRunner) {
    let mut reports = events
        .iter()
        .filter(|event| matches!(event, StepEvent::Started { .. } | StepEvent::Finished { .. }));
    let history = runner.history();
    let mut commands = history.iter().filter(|c| {
        !matches!(
            c.key.as_str(),
            "site.answer" | "site.diagnose" | "deploy.reload" | "deploy.prune"
        )
    });
    for (number, step) in (1..).zip(steps) {
        assert_eq!(step.position, number);
        let mut report = reports.next().unwrap();
        if let StepEvent::Started {
            position,
            key,
            label,
            command,
        } = report
        {
            assert_eq!(
                (*position, *key, *label, command),
                (number, step.key, step.label, &step.command)
            );
            if step.key != keys::HEALTH_CHECK {
                let ran = commands.next().unwrap();
                assert_eq!(ran.key, format!("deploy.{}", step.key));
                if step.key != keys::ROLLBACK {
                    assert_eq!(&ran.display, command);
                }
            }
            report = reports.next().unwrap();
        } else {
            assert!(matches!(
                report,
                StepEvent::Finished {
                    status: StepStatus::Skipped,
                    ..
                }
            ));
        }
        assert!(
            matches!(report, StepEvent::Finished {position, key, ..} if *position == number && *key == step.key),
            "{report:?}"
        );
    }
    assert_eq!(reports.next(), None);
    assert_eq!(commands.next(), None);
}

#[tokio::test(start_paused = true)]
async fn deploys_run_the_planned_steps() {
    for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
        let php_options: &[bool] = if runtime == Runtime::Php {
            &[false, true]
        } else {
            &[false]
        };
        for &built_here in php_options {
            let release = if built_here {
                Release {
                    artifact_url: None,
                    build_id: Some(3),
                    artifact_sha256: Some("ab".repeat(32)),
                    ..release(NEW)
                }
            } else {
                release(NEW)
            };
            for &before in php_options {
                for &after in php_options {
                    let options = DeployOptions {
                        built_here: built_here.then(|| "019b4d3c-7a00-7c3e-9b1a-0123456789ab".into()),
                        before_live: before.then(|| "php artisan app:prepare".into()),
                        after_live: after.then(|| "php artisan app:tell".into()),
                        health_passes: 1,
                        health_timeout: Duration::from_secs(1),
                        ..Default::default()
                    };
                    check_deploys(runtime, &release, options).await;
                }
            }
        }
    }
}

async fn check_deploys(runtime: Runtime, release: &Release, mut options: DeployOptions) {
    for try_release in [false, true] {
        for ask_app in [false, true] {
            options.try_release = try_release;
            options.ask_app = ask_app;
            let plan = DeployPlan::new(&server("sokmo"), site(runtime), release.clone(), options.clone()).unwrap();
            check_stopped_before_migration(&plan).await;
            for previous in ["", OLD] {
                for migrated in [false, true] {
                    for healthy in [false, true] {
                        check_deploy(&plan, previous, migrated, healthy).await;
                    }
                }
            }
        }
    }
}

async fn check_stopped_before_migration(plan: &DeployPlan) {
    let runner = FakeRunner::new();
    runner.on_key("deploy.link_shared", FakeResponse::exit(1));
    let health = FakeHealthChecker::always(200);
    let mut events = Vec::new();
    let outcome = run_deploy(plan, &runner, &health, &mut |event| events.push(event)).await;
    assert!(matches!(
        outcome,
        DeployOutcome::Failed {
            step: keys::LINK_SHARED,
            ..
        }
    ));
    assert_eq!(runner.keys(), ["deploy.download", "deploy.link_shared"]);
    assert!(health.requests().is_empty());
    check_run(plan.steps(), &events, &runner);
}

async fn check_deploy(plan: &DeployPlan, previous: &str, migrated: bool, healthy: bool) {
    let runner = server_with_release(previous);
    let output = if migrated {
        "Running migrations."
    } else {
        "Nothing to migrate."
    };
    runner.on_key("deploy.migrate", FakeResponse::ok().stdout(output));
    let health = FakeHealthChecker::new([
        FakeHealth::Status(if healthy { 200 } else { 503 }),
        FakeHealth::Status(200),
    ]);
    let mut events = Vec::new();
    let outcome = run_deploy(plan, &runner, &health, &mut |event| events.push(event)).await;
    check_run(plan.steps(), &events, &runner);
    let rollback = !healthy && !previous.is_empty();
    assert_eq!(health.requests().len(), if rollback { 2 } else { 1 });
    assert_eq!(
        runner.keys().iter().any(|key| key == "site.answer"),
        plan.options.ask_app
    );
    assert_eq!(matches!(outcome, DeployOutcome::Succeeded { .. }), healthy);
    if !healthy {
        let reason = match &outcome {
            DeployOutcome::Failed { reason, .. } | DeployOutcome::RolledBack { reason, .. } => reason,
            _ => panic!("{outcome:?}"),
        };
        assert_eq!(reason.contains(NOT_REVERSED), migrated);
    }
    assert_eq!(
        matches!(
            outcome,
            DeployOutcome::RolledBack {
                restored_healthy: true,
                ..
            }
        ),
        rollback
    );
    let mut expected = vec![keys::DOWNLOAD, keys::LINK_SHARED, keys::MIGRATE];
    if plan.options.before_live.is_some() {
        expected.push(keys::BEFORE_LIVE);
    }
    if plan.options.try_release && plan.site().runtime == Runtime::Php {
        expected.push(keys::TRY_RELEASE);
    }
    expected.extend([
        keys::SWITCH,
        keys::RESTART,
        keys::SCHEDULE_INTERRUPT,
        keys::HEALTH_CHECK,
    ]);
    if plan.options.after_live.is_some() {
        expected.push(keys::AFTER_LIVE);
    }
    expected.push(keys::ROLLBACK);
    let statuses = expected.into_iter().map(|key| {
        let status = match key {
            keys::HEALTH_CHECK if !healthy => StepStatus::Failed,
            keys::AFTER_LIVE if !healthy => StepStatus::Skipped,
            keys::ROLLBACK if !rollback => StepStatus::Skipped,
            _ => StepStatus::Ok,
        };
        (key, status)
    });
    assert_eq!(finished(&events), statuses.collect::<Vec<_>>());
    for command in runner.history() {
        if let Some(key) = command.key.strip_prefix("deploy.")
            && let Some(planned) = plan.command(key)
        {
            assert_eq!(planned, &command);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn manual_rollbacks_run_the_planned_steps() {
    for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
        for try_release in [false, true] {
            for ask_app in [false, true] {
                for status in [200, 503] {
                    let options = DeployOptions {
                        try_release,
                        ask_app,
                        health_passes: 1,
                        health_timeout: Duration::from_secs(1),
                        ..Default::default()
                    };
                    let plan = RollbackPlan::new(&server("sokmo"), site(runtime), OLD, options).unwrap();
                    let runner = server_with_release(NEW);
                    let health = FakeHealthChecker::always(status);
                    let mut events = Vec::new();
                    let outcome = run_rollback(&plan, &runner, &health, &mut |event| events.push(event)).await;
                    assert_eq!(matches!(outcome, RollbackOutcome::Succeeded { .. }), status == 200);
                    check_run(plan.steps(), &events, &runner);
                    let mut expected = Vec::new();
                    if try_release && runtime == Runtime::Php {
                        expected.push(keys::TRY_RELEASE);
                    }
                    expected.extend([
                        keys::SWITCH,
                        keys::RESTART,
                        keys::SCHEDULE_INTERRUPT,
                        keys::HEALTH_CHECK,
                    ]);
                    assert_eq!(plan.steps().iter().map(|step| step.key).collect::<Vec<_>>(), expected);
                    assert_eq!(health.requests().len(), 1);
                }
            }
        }
    }
}
