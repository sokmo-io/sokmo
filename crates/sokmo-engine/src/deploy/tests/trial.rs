//! A PHP release is tried beside the live one before the switch.

use super::php::{lab, stopped, succeeded};
use super::*;

const PASSED: &str = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}"#;
const BROKEN: &str = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","status":500,"passed":false}]}"#;
const SILENT: &str = r#"{"trial":"asked","since":5,"pages":[{"path":"/up","passed":false}]}"#;
const NO_MEMORY: &str = r#"{"trial":"no_memory","free":60,"needed":90}"#;
const OUT_OF_MEMORY: &str = r#"{"trial":"out_of_memory"}"#;
const NOT_STARTED: &str = r#"{"trial":"not_started"}"#;

fn trying() -> DeployOptions {
    DeployOptions {
        try_release: true,
        ..fast()
    }
}

impl Lab {
    fn trial_says(&self, answer: &str) {
        std::fs::write(self.root.join("trial"), answer).unwrap();
    }

    async fn try_php(&self, n: usize, status: u16) -> (DeployOutcome, Vec<StepEvent>) {
        let release = self.php_release(n, |_| {});
        let plan = self.plan_as("sokmo", Runtime::Php, release, trying());
        self.run_php(&plan, status).await
    }

    async fn roll_back(&self, n: usize) -> (RollbackOutcome, Vec<StepEvent>) {
        let mut events = Vec::new();
        let plan = RollbackPlan::new(&server("sokmo"), self.site(Runtime::Php), &sha(n), trying()).unwrap();
        let health = FakeHealthChecker::always(200);
        let outcome = run_rollback(&plan, &self.runner(), &health, &mut |e| events.push(e)).await;
        (outcome, events)
    }

    fn marked(&self, n: usize) -> bool {
        self.root
            .join(format!("site/releases/{}/.sokmo-not-live", sha(n)))
            .exists()
    }
}

/// How each step ended, with what was said about it.
fn ended(events: &[StepEvent]) -> Vec<(&'static str, StepStatus, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            StepEvent::Finished {
                key, status, message, ..
            } => Some((*key, *status, message.clone().unwrap_or_default())),
            _ => None,
        })
        .collect()
}

fn keys_of(steps: &[PlannedStep]) -> Vec<(u8, &'static str)> {
    steps.iter().map(|step| (step.position, step.key)).collect()
}

#[test]
fn only_php_with_an_agent_that_can_gets_the_step() {
    let plan = |runtime, options| DeployPlan::new(&server("sokmo"), site(runtime), release(NEW), options).unwrap();
    let today = keys_of(plan(Runtime::Php, fast()).steps());
    assert_eq!(today.len(), 8);
    for runtime in [Runtime::Rust, Runtime::Go] {
        assert_eq!(keys_of(plan(runtime, trying()).steps()), today, "{runtime:?}");
    }
    let tried = plan(Runtime::Php, trying());
    assert_eq!(
        keys_of(tried.steps()),
        [
            (1, "download"),
            (2, "link_shared"),
            (3, "migrate"),
            (4, "try_release"),
            (5, "switch"),
            (6, "restart"),
            (7, "schedule_interrupt"),
            (8, "health_check"),
            (9, "rollback"),
        ]
    );
    // The panel shows the command of each step.
    for step in &tried.steps()[..7] {
        assert_eq!(tried.command(step.key).unwrap().display, step.command);
    }
    let back = |options| RollbackPlan::new(&server("sokmo"), site(Runtime::Php), NEW, options).unwrap();
    assert_eq!(back(fast()).steps().len(), 4);
    assert_eq!(
        keys_of(back(trying()).steps()),
        [
            (1, "try_release"),
            (2, "switch"),
            (3, "restart"),
            (4, "schedule_interrupt"),
            (5, "health_check"),
        ]
    );
}

#[tokio::test]
async fn a_release_answers_beside_the_live_one_before_the_switch() {
    let lab = lab("trial-good");
    lab.trial_says(PASSED);
    let (outcome, events) = lab.try_php(1, 200).await;
    assert!(succeeded(&outcome), "{outcome:?} {events:#?}");
    let new = sha(1);
    assert_eq!(
        lab.asked(),
        [
            &format!("{new} check"),
            &format!("{new} migrate"),
            &format!("{new} optimize"),
            &format!("{new} link"),
            &format!("site try 1 {new} /up"),
            "restart workers",
            "start web",
            "current interrupt",
            "reload web",
        ]
    );
    let ended = ended(&events);
    assert_eq!(ended[3], ("try_release", StepStatus::Ok, String::new()));
    assert_eq!(ended.len(), 9);
    assert!(!lab.marked(1));
}

/// Whether PHP reloads is then the agent's decision.
#[tokio::test]
async fn a_tried_release_ends_with_a_refresh_and_everything_else_with_a_reload() {
    let ends = |try_release, keeps_php, name: &'static str| async move {
        let lab = lab(name);
        lab.trial_says(PASSED);
        let options = || DeployOptions {
            try_release,
            keeps_php,
            ..fast()
        };
        for n in [1, 2] {
            let plan = lab.plan_as("sokmo", Runtime::Php, lab.php_release(n, |_| {}), options());
            assert!(succeeded(&lab.run_php(&plan, 200).await.0));
        }
        let deploy = lab.asked().pop().unwrap();
        // Its files changed, so nobody has to think.
        let back = RollbackPlan::new(&server("sokmo"), lab.site(Runtime::Php), &sha(1), options()).unwrap();
        let health = FakeHealthChecker::always(200);
        let outcome = run_rollback(&back, &lab.runner(), &health, &mut |_| {}).await;
        assert!(matches!(outcome, RollbackOutcome::Succeeded { .. }), "{outcome:?}");
        let asked = lab.asked();
        assert!(
            asked.contains(&"reload web".into()) && !asked.contains(&"refresh web".into()),
            "{asked:?}"
        );
        deploy
    };
    assert_eq!(ends(true, true, "keeps").await, "refresh web");
    assert_eq!(ends(true, false, "keeps-old-agent").await, "reload web");
    // Nobody tried it, so the agent gave it to nobody.
    assert_eq!(ends(false, true, "keeps-no-trial").await, "reload web");
}

#[tokio::test]
async fn a_release_that_does_not_answer_never_goes_live() {
    for (answer, says) in [(BROKEN, "/up answered 500"), (SILENT, "/up did not answer in time")] {
        let lab = lab("trial-broken");
        assert!(succeeded(&lab.try_php(1, 200).await.0));
        lab.asked();
        lab.trial_says(answer);
        // The live site would answer well.
        let (outcome, events) = lab.try_php(2, 200).await;
        let reason = stopped(&outcome, "try_release");
        assert!(reason.starts_with(says), "{reason}");
        assert!(reason.contains("Visitors did not see this"), "{reason}");
        assert!(!reason.contains("migrations"), "there was none: {reason}");

        assert_eq!(lab.current(), format!("releases/{}", sha(1)));
        let asked = lab.asked();
        assert_eq!(
            asked[4..],
            [
                format!("site try 1 {} /up", sha(2)),
                "site diagnose 1 --since 5 --trial".into()
            ],
            "no unit was touched"
        );
        assert!(lab.marked(2) && !lab.marked(1));
        let ended = ended(&events);
        assert_eq!((ended[3].0, ended[3].1), ("try_release", StepStatus::Failed));
        assert!(ended[4..].iter().all(|(_, status, _)| *status == StepStatus::Skipped));
        assert_eq!(
            (ended.len(), &*ended[8].2),
            (9, "Nothing was switched, so there is nothing to take back.")
        );

        // The next deploy, right after it, and a second try of the same release.
        lab.trial_says(PASSED);
        assert!(succeeded(&lab.try_php(3, 200).await.0));
        assert!(succeeded(&lab.try_php(2, 200).await.0));
        assert!(!lab.marked(2));
    }
}

#[tokio::test]
async fn a_failed_trial_says_that_the_database_already_changed() {
    let lab = lab("trial-migrated");
    assert!(succeeded(&lab.try_php(1, 200).await.0));
    lab.trial_says(BROKEN);
    std::fs::write(lab.root.join("migrates"), "   INFO  Running migrations.  \n").unwrap();
    let reason = stopped(&lab.try_php(2, 200).await.0, "try_release");
    assert!(
        reason.ends_with("Visitors did not see this. Its migrations have already run and were not reversed"),
        "{reason}"
    );
    std::fs::write(lab.root.join("migrates"), "   INFO  Nothing to migrate.  \n").unwrap();
    let reason = stopped(&lab.try_php(3, 200).await.0, "try_release");
    assert!(!reason.contains("migrations"), "{reason}");
}

/// The trial that says so was left out, or there is none, and then the old release is live again.
#[tokio::test]
async fn a_release_that_fails_after_the_switch_says_that_the_database_changed() {
    for tries in [true, false] {
        let lab = lab("migrated-live");
        assert!(succeeded(&lab.try_php(1, 200).await.0));
        lab.trial_says(OUT_OF_MEMORY);
        for (n, output, says) in [(2, "Running migrations.", true), (3, "Nothing to migrate.", false)] {
            std::fs::write(lab.root.join("migrates"), format!("   INFO  {output}  \n")).unwrap();
            let (outcome, events) = if tries {
                lab.try_php(n, 500).await
            } else {
                lab.deploy_php(n, 500).await
            };
            let DeployOutcome::RolledBack { reason, .. } = &outcome else {
                panic!("{outcome:?}");
            };
            let warning = "Its migrations have already run and were not reversed";
            assert_eq!(reason.contains(warning), says, "{reason}");
            let ended = ended(&events);
            let (_, _, line) = ended.iter().find(|(key, ..)| *key == "health_check").unwrap();
            assert_eq!(line.contains(warning), says, "{line}");
        }
    }
}

#[tokio::test]
async fn a_failed_first_deploy_says_nothing_about_a_live_release() {
    let lab = lab("trial-first");
    lab.trial_says(BROKEN);
    std::fs::write(lab.root.join("migrates"), "   INFO  Running migrations.  \n").unwrap();
    let reason = stopped(&lab.try_php(1, 200).await.0, "try_release");
    assert!(reason.contains("Its migrations have already run"), "{reason}");
    assert!(!reason.contains("live release"), "{reason}");
}

/// A mark lets a later deploy delete the release.
#[tokio::test]
async fn only_a_bad_answer_marks_a_release_that_was_good() {
    let lab = lab("trial-lost");
    for n in 1..=2 {
        assert!(succeeded(&lab.try_php(n, 200).await.0));
    }
    lab.flag("fail-try");
    stopped(&lab.try_php(1, 200).await.0, "try_release");
    assert!(!lab.marked(1), "the connection or the agent broke");
    std::fs::remove_file(lab.root.join("fail-try")).unwrap();
    lab.trial_says("half an ans");
    stopped(&lab.try_php(1, 200).await.0, "try_release");
    assert!(!lab.marked(1), "nobody could read the answer");

    // A failed one and the next download, which takes marked releases away.
    lab.trial_says(BROKEN);
    stopped(&lab.try_php(3, 200).await.0, "try_release");
    assert!(lab.marked(3));
    lab.trial_says(PASSED);
    assert!(succeeded(&lab.try_php(4, 200).await.0));
    assert!(lab.root.join(format!("site/releases/{}", sha(1))).exists());

    lab.trial_says(BROKEN);
    stopped(&lab.try_php(1, 200).await.0, "try_release");
    assert!(lab.marked(1), "now it did answer badly");
}

#[tokio::test]
async fn a_server_that_cannot_run_a_trial_deploys_as_before() {
    for (answer, says) in [
        (
            NO_MEMORY,
            "the server has 60 MB of free memory, and a trial needs 90 MB",
        ),
        (NOT_STARTED, "a second PHP did not start on the server"),
        // The trial is the first to end then, and a good release would be refused for a full server.
        (OUT_OF_MEMORY, "The server ran out of memory during the trial"),
        (
            r#"{"trial":"something_new","pages":[]}"#,
            "the agent on the server is newer than this Sokmo",
        ),
    ] {
        let lab = lab("trial-left-out");
        assert!(succeeded(&lab.try_php(1, 200).await.0));
        lab.trial_says(answer);
        let (outcome, events) = lab.try_php(2, 200).await;
        assert!(succeeded(&outcome), "{outcome:?}");
        let (key, status, line) = ended(&events).swap_remove(3);
        assert_eq!((key, status), ("try_release", StepStatus::Skipped));
        assert!(line.contains(says), "{line}");
        assert!(
            line.ends_with("Sokmo checks the release right after the switch."),
            "{line}"
        );

        // Then the check after the switch still takes a broken one back.
        let (outcome, _) = lab.try_php(3, 500).await;
        assert!(
            matches!(&outcome, DeployOutcome::RolledBack { step: "health_check", restored, .. } if *restored == sha(2)),
            "{outcome:?}"
        );
    }
}

#[tokio::test]
async fn a_trial_without_a_clear_answer_never_switches() {
    let lab = lab("trial-unclear");
    assert!(succeeded(&lab.try_php(1, 200).await.0));
    lab.flag("fail-try");
    let reason = stopped(&lab.try_php(2, 200).await.0, "try_release");
    assert!(reason.contains("the trial broke"), "{reason}");
    std::fs::remove_file(lab.root.join("fail-try")).unwrap();
    for answer in ["", "{}", r#"{"trial":"asked"}"#] {
        lab.trial_says(answer);
        let reason = stopped(&lab.try_php(2, 200).await.0, "try_release");
        assert!(reason.contains("no answer about the trial"), "{answer}: {reason}");
    }
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

#[tokio::test]
async fn a_server_problem_is_not_blamed_on_the_release() {
    let lab = lab("trial-server");
    assert!(succeeded(&lab.try_php(1, 200).await.0));
    assert!(succeeded(&lab.try_php(2, 200).await.0));
    lab.trial_says(BROKEN);
    let stopped_database = HEALTHY.replace(r#""postgres": {"active":true"#, r#""postgres": {"active":false"#);
    std::fs::write(lab.root.join("diagnosis"), stopped_database).unwrap();
    // It was live before, so it has no mark yet.
    let (outcome, _) = lab.try_php(1, 200).await;
    let DeployOutcome::ServerProblem {
        step: "try_release",
        reason,
        live: LiveRelease::Unchanged,
        ..
    } = &outcome
    else {
        panic!("{outcome:?}");
    };
    assert!(reason.contains("PostgreSQL is not running"), "{reason}");
    assert!(!lab.marked(1), "a good release stays one");
}

#[tokio::test]
async fn a_failed_trial_of_the_live_release_leaves_it_as_it_is() {
    let lab = lab("trial-live");
    assert!(succeeded(&lab.try_php(1, 200).await.0));
    lab.trial_says(BROKEN);
    let reason = stopped(&lab.try_php(1, 200).await.0, "try_release");
    // `optimize` already wrote into the folder that serves.
    assert!(reason.contains("its cached settings may have changed"), "{reason}");
    assert!(!reason.contains("Visitors did not see"), "{reason}");
    assert!(!lab.marked(1));
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

#[tokio::test]
async fn a_kept_release_is_tried_before_somebody_goes_back_to_it() {
    let lab = lab("trial-back");
    for n in 1..=2 {
        assert!(succeeded(&lab.try_php(n, 200).await.0));
    }
    lab.asked();
    lab.trial_says(BROKEN);
    let (outcome, events) = lab.roll_back(1).await;
    let RollbackOutcome::Failed {
        step: "try_release",
        reason,
        switched: false,
        interrupted: false,
        restored_healthy: None,
        ..
    } = &outcome
    else {
        panic!("{outcome:?}");
    };
    assert!(reason.contains("/up answered 500"), "{reason}");
    assert_eq!(lab.current(), format!("releases/{}", sha(2)));
    assert!(
        !lab.marked(1),
        "it was a good release, and a mark lets a deploy delete it"
    );
    assert_eq!(
        lab.asked(),
        [
            format!("{} check", sha(1)),
            format!("{} optimize", sha(1)),
            format!("site try 1 {} /up", sha(1)),
            "site diagnose 1 --since 5 --trial".into(),
        ]
    );
    let ended = ended(&events);
    assert_eq!(ended.len(), 5);
    assert!(ended[1..].iter().all(|(_, status, _)| *status == StepStatus::Skipped));

    lab.trial_says(PASSED);
    let (outcome, _) = lab.roll_back(1).await;
    assert!(matches!(outcome, RollbackOutcome::Succeeded { .. }), "{outcome:?}");
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    let asked = lab.asked();
    assert_eq!(asked.iter().filter(|line| line.ends_with(" optimize")).count(), 1);

    // A release that is no longer complete is not even tried.
    std::fs::remove_file(lab.root.join(format!("site/releases/{}/.env", sha(2)))).unwrap();
    let (outcome, _) = lab.roll_back(2).await;
    assert!(
        matches!(&outcome, RollbackOutcome::Failed { step: "try_release", switched: false, reason, .. }
            if reason.contains("is not complete")),
        "{outcome:?}"
    );
    assert!(lab.asked().is_empty());
}
