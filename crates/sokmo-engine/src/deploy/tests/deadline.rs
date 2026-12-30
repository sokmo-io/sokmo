use super::*;

struct Slow(FakeRunner);

#[async_trait::async_trait]
impl Runner for Slow {
    async fn run(&self, command: &RemoteCommand) -> Result<crate::RunningCommand, crate::RunnerError> {
        let seconds = match command.key.as_str() {
            "deploy.download" => 70,
            "deploy.link_shared" => 5,
            "deploy.migrate" => 120,
            "deploy.try_release" => 60,
            _ => 0,
        };
        if seconds > 0 {
            tokio::time::advance(Duration::from_secs(seconds)).await;
        }
        self.0.run(command).await
    }
}

fn slow_server() -> Slow {
    let runner = fake_server();
    runner.on_key("deploy.migrate", FakeResponse::ok().stdout("Running migrations."));
    runner.on_key(
        "deploy.try_release",
        FakeResponse::ok().stdout(r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}"#),
    );
    runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    Slow(runner)
}

const SITES: [Runtime; 3] = [Runtime::Rust, Runtime::Go, Runtime::Php];

#[tokio::test(start_paused = true)]
async fn too_late_to_switch_leaves_the_old_release_and_its_protection_alone() {
    for runtime in SITES {
        let plan = plan_for(runtime, 1);
        let runner = slow_server();
        let mut events = Vec::new();
        let mut changed = false;
        let end = Instant::now() + Duration::from_secs(196);
        let outcome = plan
            .run_until(
                &runner,
                &FakeHealthChecker::always(200),
                &mut |event| events.push(event),
                end,
                async |_| {
                    changed = true;
                    true
                },
            )
            .await;
        assert!(!runner.0.keys().iter().any(|key| key == "deploy.switch"), "{outcome:?}");
        assert!(!changed);
        let DeployOutcome::Failed {
            step: keys::SWITCH,
            live: LiveRelease::Unchanged,
            reason,
            ..
        } = outcome
        else {
            panic!("{outcome:?}")
        };
        assert!(reason.contains(NOT_REVERSED), "{reason}");
        assert!(
            reason.contains("2 minutes") && reason.contains("1 minute 10 seconds"),
            "{reason}"
        );
        assert!(
            reason.find("migration").unwrap() < reason.find("download").unwrap(),
            "{reason}"
        );
        let tail = finished(&events);
        let mut tail = tail.iter().skip_while(|(key, _)| *key != keys::SWITCH);
        assert_eq!(tail.next(), Some(&(keys::SWITCH, StepStatus::Failed)));
        assert!(tail.all(|(_, status)| *status == StepStatus::Skipped));
    }
}

fn plan_for(runtime: Runtime, count: u8) -> DeployPlan {
    let mut target = site(runtime);
    target.workers.count = count;
    let options = DeployOptions {
        ask_app: true,
        health_passes: 1,
        ..Default::default()
    };
    DeployPlan::new(&server("sokmo"), target, release(NEW), options).unwrap()
}

#[tokio::test(start_paused = true)]
async fn too_late_after_a_kept_release_was_tried_never_switches() {
    let plan = RollbackPlan::new(
        &server("sokmo"),
        site(Runtime::Php),
        OLD,
        DeployOptions {
            try_release: true,
            ..Default::default()
        },
    )
    .unwrap();
    let runner = slow_server();
    let end = Instant::now() + Duration::from_secs(61);
    let outcome = plan
        .run_until(&runner, &FakeHealthChecker::always(200), &mut |_| {}, end, async |_| {
            true
        })
        .await;
    assert_eq!(runner.0.keys(), ["deploy.try_release"]);
    let RollbackOutcome::Failed {
        step: keys::SWITCH,
        switched: false,
        interrupted: false,
        reason,
        ..
    } = outcome
    else {
        panic!("{outcome:?}")
    };
    assert!(
        reason.contains("1 minute") && !reason.contains("migrations"),
        "{reason}"
    );
}

#[tokio::test(start_paused = true)]
async fn the_last_safe_instant_allows_a_switch_and_a_healthy_return() {
    for runtime in SITES {
        for workers in [1, crate::target::MAX_WORKERS] {
            let plan = plan_for(runtime, workers);
            let runner = slow_server();
            let check = FakeHealthChecker::new(
                std::iter::repeat_n(FakeHealth::Status(500), 15).chain([FakeHealth::Status(200)]),
            );
            let reserve = plan.switch_reserve();
            let deadline = Instant::now() + Duration::from_secs(195) + reserve;
            let outcome = plan
                .run_until(&runner, &check, &mut |_| {}, deadline, async |latest| {
                    assert_eq!(latest, Instant::now());
                    true
                })
                .await;
            assert!(matches!(
                outcome,
                DeployOutcome::RolledBack { restored, restored_healthy: true, .. } if restored == OLD
            ));
            assert!(runner.0.keys().iter().any(|k| k == "deploy.rollback"));
            assert!(Instant::now() <= deadline);
            let short = slow_server();
            let end = Instant::now() + Duration::from_secs(195) + reserve - Duration::from_nanos(1);
            let outcome = plan.run_until(&short, &check, &mut |_| {}, end, async |_| true).await;
            assert!(matches!(
                outcome,
                DeployOutcome::Failed {
                    live: LiveRelease::Unchanged,
                    ..
                }
            ));
            assert!(!short.0.keys().iter().any(|k| k == "deploy.switch"));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_manual_rollback_needs_only_its_own_time() {
    for runtime in SITES {
        for trial in [false, true] {
            let plan = RollbackPlan::new(
                &server("sokmo"),
                site(runtime),
                OLD,
                DeployOptions {
                    ask_app: true,
                    try_release: trial,
                    ..Default::default()
                },
            )
            .unwrap();
            let runner = slow_server();
            let trial_time = if plan.scripts.tries {
                Duration::from_secs(60)
            } else {
                Duration::ZERO
            };
            let end = Instant::now() + plan.switch_reserve() + trial_time;
            let outcome = plan
                .run_until(&runner, &FakeHealthChecker::always(200), &mut |_| {}, end, async |_| {
                    true
                })
                .await;
            assert!(matches!(outcome, RollbackOutcome::Succeeded { .. }));
            let commands = runner.0.history();
            let actual: Duration = commands
                .iter()
                .filter(|c| !matches!(c.key.as_str(), "deploy.try_release" | "site.answer"))
                .map(RemoteCommand::ssh_time)
                .sum();
            let owner = if plan.scripts.tries {
                Duration::ZERO
            } else {
                crate::agent::version().ssh_time()
            };
            assert_eq!(plan.switch_reserve(), actual + owner + plan.options.health_timeout * 2);
        }
    }
}

#[test]
fn reserve_covers_the_actual_commands_and_both_checks_even_with_longer_limits() {
    for runtime in SITES {
        for ask_app in [false, true] {
            let options = DeployOptions {
                ask_app,
                health_timeout: Duration::from_secs(61),
                command_timeout: Duration::from_secs(353),
                after_live: (runtime == Runtime::Php).then(|| "true".into()),
                ..Default::default()
            };
            let plan = DeployPlan::new(&server("sokmo"), site(runtime), release(NEW), options).unwrap();
            let commands: Duration = [keys::SWITCH, keys::RESTART, keys::SCHEDULE_INTERRUPT]
                .iter()
                .map(|key| plan.command(key).unwrap().ssh_time())
                .sum();
            let before_check = if runtime == Runtime::Php {
                plan.reload_command().unwrap().ssh_time()
            } else {
                crate::agent::version().ssh_time()
            };
            let polls = if ask_app { 2 } else { 1 };
            let domain = if ask_app {
                super::super::health::DOMAIN_TIMEOUT
            } else {
                Duration::ZERO
            };
            let diagnosis = crate::agent::site_diagnose(1, 1, false).ssh_time();
            let checks =
                (plan.options.health_timeout + plan.options.health_timeout / 2) * polls + (domain + diagnosis) * 2;
            let needed = commands + before_check + checks + plan.rollback_command(OLD).unwrap().ssh_time();
            assert_eq!(plan.switch_reserve(), needed);
        }
    }
}

struct SilentDomain;

#[async_trait::async_trait]
impl HealthChecker for SilentDomain {
    async fn check(&self, _: &str) -> Result<HealthResponse, HealthError> {
        Ok(HealthResponse {
            status: 503,
            elapsed: Duration::ZERO,
        })
    }
    async fn domain_problem(&self) -> Option<DomainProblem> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_silent_domain_lookup_cannot_use_up_the_time_to_go_back() {
    let runner = slow_server();
    let plan = plan_for(Runtime::Php, 1);
    let end = Instant::now() + Duration::from_secs(195) + plan.switch_reserve();
    let mut ignore = |_: StepEvent| {};
    let attempt = plan.run_until(&runner, &SilentDomain, &mut ignore, end, async |_| true);
    let outcome = tokio::time::timeout_at(end, attempt)
        .await
        .expect("a domain lookup blocked rollback");
    assert!(matches!(
        outcome,
        DeployOutcome::RolledBack {
            restored_healthy: false,
            ..
        }
    ));
    assert!(runner.0.keys().iter().any(|key| key == "deploy.rollback"));
}

#[tokio::test(start_paused = true)]
async fn time_waiting_for_the_protection_lock_counts_too() {
    let plan = plan_for(Runtime::Go, 1);
    let runner = fake_server();
    let end = Instant::now() + plan.switch_reserve() + Duration::from_secs(1);
    let result = plan
        .run_until(&runner, &FakeHealthChecker::always(200), &mut |_| {}, end, async |_| {
            tokio::time::advance(Duration::from_secs(2)).await;
            true
        })
        .await;
    let DeployOutcome::Failed {
        reason,
        live: LiveRelease::Unchanged,
        ..
    } = result
    else {
        panic!("{result:?}")
    };
    assert!(!reason.contains(NOT_REVERSED));
    assert!(!runner.keys().iter().any(|key| key == "deploy.switch"));
}
