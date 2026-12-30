use super::*;

#[tokio::test(start_paused = true)]
async fn a_redirect_on_the_first_deploy_names_the_page_and_its_answer() {
    let mut site = site(Runtime::Php);
    site.health_path = "/".into();
    let plan = DeployPlan::new(&server("sokmo"), site, release(NEW), asking(false)).unwrap();
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok().stdout("sokmo:previous=").stdout("sokmo:switched"),
    );
    runner.on_key("site.answer", FakeResponse::ok().stdout("302"));
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    let DeployOutcome::Failed { cause, .. } = outcome else {
        panic!("expected a failed check: {outcome:?}");
    };
    assert_eq!(cause.findings()[0].message, "/ answered 302");
}

async fn public_failure(ask_app: bool, answer: FakeHealth) -> Finding {
    let runner = fake_server();
    runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let mut plan = agent_plan();
    plan.options.ask_app = ask_app;
    plan.options.health_passes = 1;
    plan.options.health_interval = plan.options.health_timeout;
    let health = FakeHealthChecker::new([answer, FakeHealth::Status(200)]);
    let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
    let DeployOutcome::RolledBack {
        cause,
        restored_healthy: true,
        ..
    } = outcome
    else {
        panic!("expected a healthy rollback: {outcome:?}");
    };
    assert_eq!(runner.keys().iter().any(|key| key == "site.answer"), ask_app);
    assert!(matches!(cause, Cause::Public(_)), "{cause:?}");
    let [finding] = cause.findings() else {
        panic!("expected one finding: {cause:?}");
    };
    finding.clone()
}

#[tokio::test(start_paused = true)]
async fn a_public_address_that_answered_200_once_did_not_keep_answering() {
    let runner = fake_server();
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), NEW, fast()).unwrap();
    let health = FakeHealthChecker::new([FakeHealth::Status(200), FakeHealth::Error("timed out".into())]);
    let outcome = run_rollback(&plan, &runner, &health, &mut |_| {}).await;
    let RollbackOutcome::Failed { reason, cause, .. } = outcome else {
        panic!("expected a failed check: {outcome:?}");
    };
    assert!(reason.contains("3 times in a row"), "{reason}");
    assert!(reason.contains("last: timed out"), "{reason}");
    let [finding] = cause.findings() else {
        panic!("expected one finding: {cause:?}");
    };
    assert_eq!(
        finding.message,
        "The public address answered 200, but not often enough in a row"
    );
    assert!(finding.action.contains("proxy"), "{finding:?}");
}

/// The way back is asked at the public address too. Its silence must not take the place of what went wrong first.
#[tokio::test(start_paused = true)]
async fn a_public_address_that_is_silent_on_the_way_back_keeps_the_first_failure() {
    let runner = fake_server();
    runner.on_key("deploy.restart", FakeResponse::exit(1).stderr("the unit is broken"));
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let health = FakeHealthChecker::new([FakeHealth::Error("timed out".into())]);
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |_| {}).await;
    let DeployOutcome::RolledBack {
        step: "restart",
        reason,
        restored_healthy: false,
        cause,
        ..
    } = outcome
    else {
        panic!("expected a way back that nobody can reach: {outcome:?}");
    };
    assert!(reason.contains("Original failure: "), "{reason}");
    assert!(cause.findings().is_empty(), "a finding hides the reason: {cause:?}");
}

#[tokio::test(start_paused = true)]
async fn a_refused_public_check_keeps_the_reason_without_claiming_the_site_was_silent() {
    let runner = fake_server();
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), NEW, fast()).unwrap();
    for refusal in [
        "Sokmo does not connect to this address",
        "dns error: the domain points to an address that Sokmo does not connect to",
    ] {
        let health = FakeHealthChecker::new([FakeHealth::Error(refusal.into())]);
        let outcome = run_rollback(&plan, &runner, &health, &mut |_| {}).await;
        let RollbackOutcome::Failed { reason, cause, .. } = outcome else {
            panic!("expected a failed check: {outcome:?}");
        };
        assert!(reason.contains(refusal), "{reason}");
        assert_eq!(cause, Cause::Public(None));
        assert!(cause.findings().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_agent_only_saw_the_proxy_answer_502() {
    let finding = public_failure(false, FakeHealth::Status(502)).await;
    assert_eq!(finding.message, "The public address answered 502");
    assert!(finding.action.contains("proxy"), "{finding:?}");
    assert!(!finding.action.contains("app"), "{finding:?}");
}

#[tokio::test(start_paused = true)]
async fn no_public_answer_points_to_dns_the_certificate_and_the_proxy() {
    for ask_app in [true, false] {
        let finding = public_failure(ask_app, FakeHealth::Error("no record".into())).await;
        assert_eq!(finding.message, "The public address did not answer");
        for check in ["DNS record", "certificate", "proxy"] {
            assert!(finding.action.contains(check), "{finding:?}");
        }
        assert_eq!(finding.action.contains("app"), ask_app, "{finding:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_public_204_explains_why_the_deploy_needs_200() {
    for ask_app in [true, false] {
        let finding = public_failure(ask_app, FakeHealth::Status(204)).await;
        assert_eq!(finding.message, "The public address answered 204");
        assert!(finding.action.contains("A deploy needs a 200"), "{finding:?}");
        assert_eq!(finding.action.contains("app"), ask_app, "{finding:?}");
    }
}
