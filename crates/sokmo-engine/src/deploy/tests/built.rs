//! A release that this server built, and the commands that somebody added to a deploy.

use super::php::{lab, stopped, succeeded};
use super::*;

const BUILD: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

impl Lab {
    /// What a build leaves for the deploy.
    fn built(&self, n: usize) -> Release {
        let packed = self.php_release(n, |_| {});
        let path = packed.artifact_url.unwrap().trim_start_matches("file://").to_owned();
        std::fs::copy(&path, self.root.join("built")).unwrap();
        Release {
            sha: sha(n),
            artifact_url: None,
            build_id: Some(3),
            artifact_sha256: Some(file_sha256(&path)),
        }
    }

    fn built_plan(&self, release: Release, options: DeployOptions) -> DeployPlan {
        let options = DeployOptions {
            built_here: Some(BUILD.into()),
            ..options
        };
        self.plan_as("sokmo", Runtime::Php, release, options)
    }
}

#[tokio::test]
async fn a_build_of_the_server_goes_live_like_any_release_and_its_file_goes() {
    let lab = lab("built");
    let plan = lab.built_plan(lab.built(1), fast());
    assert!(plan.command(keys::DOWNLOAD).unwrap().stdin.is_none());
    let (outcome, events) = lab.run_php(&plan, 200).await;
    assert!(succeeded(&outcome), "{outcome:?} {events:?}");
    assert_eq!(lab.current(), format!("releases/{}-3", sha(1)));
    assert!(!lab.root.join("built").exists());
    let asked = lab.asked();
    assert_eq!(
        asked[..2],
        [format!("build take {BUILD}"), format!("build drop {BUILD}")]
    );

    // Asked again, the release is there already, although the file is gone.
    let (outcome, _) = lab.run_php(&plan, 200).await;
    assert!(succeeded(&outcome), "{outcome:?}");
}

#[tokio::test]
async fn a_second_build_of_the_same_commit_goes_live_with_its_own_files() {
    let lab = lab("built-twice");
    assert!(succeeded(
        &lab.run_php(&lab.built_plan(lab.built(1), fast()), 200).await.0
    ));
    let packed = lab.php_release(1, |app| {
        std::fs::write(app.join("public/second.txt"), "second").unwrap()
    });
    let path = packed.artifact_url.unwrap().trim_start_matches("file://").to_owned();
    std::fs::copy(&path, lab.root.join("built")).unwrap();
    let second = Release {
        sha: sha(1),
        artifact_url: None,
        build_id: Some(4),
        artifact_sha256: Some(file_sha256(&path)),
    };
    let (outcome, _) = lab.run_php(&lab.built_plan(second, fast()), 200).await;
    assert!(succeeded(&outcome), "{outcome:?}");
    assert_eq!(lab.current(), format!("releases/{}-4", sha(1)));
    assert!(lab.root.join("site/current/public/second.txt").exists());
}

#[tokio::test]
async fn a_build_that_is_gone_is_called_gone_and_not_damaged() {
    let lab = lab("built-gone");
    let release = lab.built(1);
    std::fs::write(lab.root.join("built"), "").unwrap();
    let (outcome, _) = lab.run_php(&lab.built_plan(release, fast()), 200).await;
    let reason = stopped(&outcome, keys::DOWNLOAD);
    assert!(reason.contains("The build is no longer on the server"), "{reason}");
    assert!(lab.releases().is_empty());
}

#[tokio::test]
async fn a_build_that_breaks_off_on_its_way_never_becomes_a_release() {
    let lab = lab("built-cut");
    let release = lab.built(1);
    let whole = std::fs::read(lab.root.join("built")).unwrap();
    std::fs::write(lab.root.join("built"), &whole[..whole.len() / 2]).unwrap();
    let (outcome, _) = lab.run_php(&lab.built_plan(release, fast()), 200).await;
    let reason = stopped(&outcome, keys::DOWNLOAD);
    assert!(reason.contains("SHA-256"), "{reason}");
    assert!(lab.releases().is_empty());
}

#[tokio::test]
async fn a_command_before_going_live_runs_after_the_migrations_and_can_stop_the_switch() {
    let lab = lab("before-live");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    let _ = lab.asked();
    let options = || DeployOptions {
        before_live: Some("php artisan cache:warm 'a b'".into()),
        try_release: true,
        ..fast()
    };
    let plan = lab.built_plan(lab.built(2), options());
    let command = plan.command(keys::BEFORE_LIVE).unwrap();
    assert!(!format!("{}{}", command.script, command.display).contains("cache:warm"));
    let keys: Vec<_> = plan.steps().iter().map(|step| step.key).collect();
    assert_eq!(
        keys[2..6],
        [keys::MIGRATE, keys::BEFORE_LIVE, keys::TRY_RELEASE, keys::SWITCH]
    );
    assert!(succeeded(&lab.run_php(&plan, 200).await.0));
    let log = lab.log();
    assert!(log.contains("own: php artisan cache:warm 'a b'"), "{log}");

    std::fs::write(lab.root.join("migrates"), "   INFO  Running migrations.  \n").unwrap();
    lab.flag("fail-own");
    let (outcome, _) = lab.run_php(&lab.built_plan(lab.built(3), options()), 200).await;
    let reason = stopped(&outcome, keys::BEFORE_LIVE);
    assert!(reason.contains("own says no"), "{reason}");
    assert!(
        reason.ends_with("Its migrations have already run and were not reversed"),
        "{reason}"
    );
    assert_eq!(lab.current(), format!("releases/{}-3", sha(2)));
}

#[tokio::test]
async fn a_command_after_going_live_never_takes_the_release_back() {
    let lab = lab("after-live");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    let options = || DeployOptions {
        after_live: Some("php artisan app:tell".into()),
        ..fast()
    };
    lab.flag("fail-own");
    let (outcome, events) = lab.run_php(&lab.built_plan(lab.built(2), options()), 200).await;
    assert!(succeeded(&outcome), "{outcome:?}");
    assert_eq!(lab.current(), format!("releases/{}-3", sha(2)));
    let ended = finished(&events);
    assert_eq!(
        ended[ended.len() - 3..],
        [
            (keys::HEALTH_CHECK, StepStatus::Ok),
            (keys::AFTER_LIVE, StepStatus::Failed),
            (keys::ROLLBACK, StepStatus::Skipped)
        ]
    );

    // A release that is not healthy never gets there.
    std::fs::write(lab.root.join("log"), "").unwrap();
    let (outcome, events) = lab.run_php(&lab.built_plan(lab.built(3), options()), 500).await;
    assert!(matches!(outcome, DeployOutcome::RolledBack { .. }), "{outcome:?}");
    assert!(finished(&events).contains(&(keys::AFTER_LIVE, StepStatus::Skipped)));
    assert!(!lab.log().contains("own:"));
}

#[test]
fn only_a_whole_build_of_a_php_site_can_be_taken() {
    let plan = |runtime, release: Release, build: &str| {
        let options = DeployOptions {
            built_here: Some(build.into()),
            ..DeployOptions::default()
        };
        DeployPlan::new(&server("sokmo"), site(runtime), release, options)
    };
    let release = |sha256: Option<String>| Release {
        artifact_url: None,
        artifact_sha256: sha256,
        build_id: Some(3),
        ..release(NEW)
    };
    let sum = || Some("ab".repeat(32));
    assert!(plan(Runtime::Php, release(sum()), BUILD).is_ok());
    assert!(plan(Runtime::Php, release(None), BUILD).is_err());
    assert!(plan(Runtime::Php, release(sum()), "1; id").is_err());
    assert!(plan(Runtime::Rust, release(sum()), BUILD).is_err());
    // Without its own number it would find the release of an earlier build of the same commit.
    let unnumbered = Release {
        build_id: None,
        ..release(sum())
    };
    assert!(plan(Runtime::Php, unnumbered, BUILD).is_err());
    let own = |own: &str| {
        let options = DeployOptions {
            before_live: Some(own.into()),
            ..DeployOptions::default()
        };
        DeployPlan::new(&server("sokmo"), site(Runtime::Php), super::release(NEW), options)
    };
    assert!(own("php artisan inspire").is_ok() && own(" \n").is_err() && own("a\0b").is_err());
}
